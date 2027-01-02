#![forbid(unsafe_code)]

//! Plain Rust application API for producing Kobo UI commands.
//!
//! Applications own their state and call [`AppRunner::start`] and
//! [`AppRunner::action`] from their platform event loop.

#[cfg(test)]
mod banner_pagination_tests;
#[cfg(test)]
mod callback_scale_tests;
pub mod collections;
#[cfg(test)]
mod controls_fit_tests;
#[cfg(test)]
mod install_progress_tests;
#[cfg(test)]
mod kept_input_tests;
#[cfg(test)]
mod key_tests;
#[cfg(test)]
mod load_result_tests;
#[cfg(test)]
mod segmented_tests;
#[cfg(test)]
mod selected_grid_tests;
mod sockets;
mod suspend;

pub use sockets::{SocketId, SocketMessage, SocketNews, MAX_SOCKET_ANSWER, MAX_SOCKET_MESSAGE};

/// A request written out in full, its answer, and what the owner typed for a
/// site. The task that carries one is a `Post` of [`REQUEST_TYPE`] whose
/// [`EXCHANGE_HEADER`] says `framed`.
pub use kobo_net::{exchanged::REQUEST_TYPE, Asking, Exchanged, SignIn, Verb};
/// What the runtime does beyond what every one does, for tests that stand in
/// for one.
pub use kobo_policy::offers::{Offers, SITE_PREFIX};
use kobo_protocol::channel;
pub use kobo_protocol::is_web_url;
pub use kobo_protocol::printed;
pub use kobo_protocol::EXCHANGE_HEADER;
pub use kobo_protocol::LARGE_ANSWER_HEADER;
use kobo_protocol::MAX_TASK_BYTES_U32;
/// The protocol that introduced text sweeps.
pub use kobo_protocol::SWEEP_VERSION;
pub use kobo_protocol::{
    is_valid_key, AppInfo, AppLinkState, AudioChapter, AudioDetail, AudioEntry, AudioPlaybackState,
    AudioSource, BatteryDetail, BluetoothDevice, BluetoothDeviceKind, Credential, DenyReason,
    DeviceError, DeviceIdentity, DeviceRequest, DeviceResult, DictionaryEntry, Frame, Header,
    LibraryEntry, Lifecycle, LogLevel, Message, RemoteInstallOutcome, SecretHeader, ShellError,
    ShellEvent, ShellRequest, StoreError, StoreRequest, StoreResult, StreamError, Task, TaskError,
    TaskId, TaskOutcome, UpdateChannel, UpdateMethod, WifiNetwork, CACHE_PREFIX, MAX_CACHE_KEYS,
    MAX_FONT_BYTES, MAX_HEADERS, MAX_HEADER_NAME, MAX_HEADER_VALUE, MAX_INLINE_PICTURE_BYTES,
    MAX_LIBRARY_DOCUMENT_BYTES, MAX_LIBRARY_OPENABLE_BYTES, MAX_LIBRARY_RANGE_BYTES,
    MAX_LOOKUP_WORD_BYTES, MAX_PICTURE_BYTES, MAX_PICTURE_CHUNK_BYTES, MAX_RADIO_DEVICES,
    MAX_RADIO_NAME, MAX_SHELF_CHUNK, MAX_SHELL_CHUNK, MAX_STORE_KEYS, MAX_STORE_VALUE,
    MAX_TASK_BYTES, MAX_TASK_URL_LEN, MAX_URL_LEN,
};
/// A key pressed on a connected keyboard, as [`KoboApp::on_key`] hears it.
pub use kobo_protocol::{Key, KeyModifiers, KeyPress, HOLD_VERSION, KEYBOARD_VERSION};
/// The runtime's notices, as the launcher shows them.
pub use kobo_protocol::{Notice, NoticeList, NoticeTarget, MAX_NOTICES, NOTICES_VERSION};
pub use kobo_protocol::{SecretTarget, TextOutcome, TEXT_ENTRY_VERSION};
/// What Books and Audiobooks leave for Home; see [`kobo_ui::on_home`].
pub use kobo_ui::on_home::{self, HomeDisplay};
/// The three marks a word game prints on a tile and on its key.
pub use kobo_ui::CellTone;
pub use kobo_ui::QuoteRole;
/// The steps a page of prose can be set at, for a screen that gives its
/// words a size of their own with `Screen::with_text_scale`.
pub use kobo_ui::TextScale;
pub use kobo_ui::{
    document_preview, draw_sleeping, stamp_format_badge, terminal_grid, terminal_grid_for,
    typographic_cover, Accent, ActionId, BandAlign, BandSlot, BannerLevel, BarAction, BarStyle,
    BottomAction, Caret, Cell, Chip, ChosenPicture, Chrome, ControlState, DiagnosticSeverity,
    DisplayMetrics, Emphasis, Fold, FontHandle, Freeform, Glyph, InlineFormula, LandscapeTurn,
    LayoutIssue, LayoutIssueKind, LogoPlace, NavBar, Node, NodeId, Orientation, Overlay,
    OverlayKind, ParagraphAlignment, ParagraphPresentation, Percent, PictureFormat, PictureHandle,
    PictureLink, ProseArea, RichTextSpan, Row, RowLead, RowState, Screen, ScreenAccent, SlotWidth,
    Space, Surface, TableRow, TerminalColour, TerminalLook, TerminalRun, TerminalStyle, TextHit,
    TextPresentation, TextSelection, TextSweep, Tile, TilePicture, TileShape, TileState, TopBar,
    TransferFailure, CLARA_BW_METRICS, MAX_BAND_SLOTS, MAX_CELLS, MAX_CHIPS, MAX_CHOICE_OPTIONS,
    MAX_COLUMNS, MAX_INLINE_FORMULAE, MAX_PICTURE_LINKS, MAX_QUOTE_DEPTH, MAX_ROWS, MAX_TABS,
    MAX_TERMINAL_COLUMNS, MAX_TERMINAL_ROWS, TILE_BADGE_LIMIT,
};
/// A sleeping picture the runtime draws afresh at each sleep, and the moment
/// one is drawn for: what Settings names in the owner's choice and draws
/// small to show it.
pub use kobo_ui::{
    draw_stories, AppPage, AppWallpaper, DeskData, DeskPlace, DeskWeather, NewsEdition,
    OfferedWallpaper, SleepMoment, SleepScene, Story, StoryArea, StoryCell, StoryLook,
};
/// A page an application draws whole; see [`kobo_ui::Drawing`].
pub use kobo_ui::{
    grounds, logo, Art, BookCell, Controls, Drawing, Ground, Inks, Jacket, Letters, Listened,
    NowPlaying, Part, Room, Stand, ACROSS, SEEK_STEPS,
};
/// The runtime-drawn controls of protocol 16, and the limits that fix their
/// footprints.
pub use kobo_ui::{
    options_pages, options_per_page, FieldKind, OptionRow, RowEdge, MAX_CODE_BYTES, MAX_OPTIONS,
    MAX_OPTIONS_PER_PAGE, MAX_SELECTION_ACTIONS, MAX_STEPS,
};
/// Protocol 17's type and spacing, and the way to measure part of a screen
/// built round a board as that screen will be laid out.
pub use kobo_ui::{with_room_given_up, Typography};
pub use kobo_ui::{PencilBoard, PencilEdge, PencilMark, PencilMarkKind};
use std::collections::VecDeque;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;
use std::time::Duration;

/// The capability and power model shared with the runtime.
pub use kobo_policy as permissions;

pub use kobo_policy::{Capability, Declared, Grant, Grants, PowerPolicy};

pub use kobo_policy::clock;
pub mod audio;
pub mod board;
mod builder;
pub mod credentials;
pub mod entropy;
pub mod exports;
pub mod failure;
pub mod feedback;
pub mod game;
pub mod imports;
mod inbox;
/// Common application and builder types.
pub mod keyboard;
mod page_memo;
pub mod places;
pub use places::Place;
pub mod provider;
pub mod samples;
pub mod snapshot;
pub mod terminal;
pub mod validation;
pub mod verse;
pub mod when;

pub use audio::{AudioMetadata, AudioPlayer};
pub use inbox::owner_is_waiting;

pub mod prelude {
    pub use crate::{
        action_id, ActionId, AppIcon, AppLinkState, AppMetadata, AppRunner, AppShelf, AppShell,
        AppStore, AudioMetadata, AudioPlaybackState, AudioPlayer, AudioSource, BluetoothDevice,
        BluetoothDeviceKind, Capability, Client, ClientEvent, Command, Context, ControlState,
        DenyReason, Device, DeviceError, DeviceIdentity, DeviceRequest, DeviceResult, DialogAction,
        Failure, Grant, Grants, Heartbeat, KoboApp, Lifecycle, Navigator, Node, NodeId,
        PowerPolicy, RemoteInstallOutcome, Screen, ScreenBuilder, ShelfDownload, ShelfProgress,
        ShelfUpload, ShellError, ShellEvent, ShellRequest, StandardState, StoreError, StoreRequest,
        StoreResult, WifiNetwork,
    };
}

/// A small, typed back stack for application-owned destinations.
///
/// The root can never be popped, so an action handler can call [`Self::back`]
/// without manufacturing an impossible "no current screen" case.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Navigator<Route> {
    root: Route,
    stack: Vec<Route>,
}

impl<Route> Navigator<Route> {
    #[must_use]
    pub fn new(root: Route) -> Self {
        Self {
            root,
            stack: Vec::new(),
        }
    }

    #[must_use]
    pub fn current(&self) -> &Route {
        self.stack.last().unwrap_or(&self.root)
    }

    #[must_use]
    pub fn can_go_back(&self) -> bool {
        !self.stack.is_empty()
    }

    #[must_use]
    pub fn depth(&self) -> usize {
        self.stack.len() + 1
    }

    pub fn push(&mut self, route: Route) {
        self.stack.push(route);
    }

    /// Replaces the current destination without adding a back-stack entry.
    pub fn replace(&mut self, route: Route) {
        if let Some(current) = self.stack.last_mut() {
            *current = route;
        } else {
            self.root = route;
        }
    }

    /// Returns to the previous destination, or leaves the root unchanged.
    #[must_use]
    pub fn back(&mut self) -> bool {
        if self.can_go_back() {
            self.stack.pop();
            true
        } else {
            false
        }
    }

    pub fn reset(&mut self, root: Route) {
        self.stack.clear();
        self.root = root;
    }
}

/// An application icon that remains legible when an image is unavailable.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppIcon {
    Glyph(Glyph),
    Picture {
        picture: TilePicture,
        fallback: Glyph,
    },
}

impl AppIcon {
    #[must_use]
    pub const fn glyph(glyph: Glyph) -> Self {
        Self::Glyph(glyph)
    }

    #[must_use]
    pub const fn picture(picture: TilePicture, fallback: Glyph) -> Self {
        Self::Picture { picture, fallback }
    }

    fn tile(self, action: ActionId, label: impl Into<String>) -> Tile {
        match self {
            Self::Glyph(glyph) => Tile::new(action, label, glyph),
            Self::Picture { picture, fallback } => {
                Tile::new(action, label, fallback).with_picture(picture)
            }
        }
    }
}

/// Compile-time application identity and launcher presentation.
///
/// Keeping this borrowed makes a manifest usable as a `const`, while
/// [`Self::tile`] turns it directly into the SDK's launcher primitive.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AppMetadata {
    pub id: &'static str,
    pub display_name: &'static str,
    pub summary: &'static str,
    pub icon: AppIcon,
}

impl AppMetadata {
    #[must_use]
    pub const fn new(
        id: &'static str,
        display_name: &'static str,
        summary: &'static str,
        icon: AppIcon,
    ) -> Self {
        Self {
            id,
            display_name,
            summary,
            icon,
        }
    }

    #[must_use]
    pub fn tile(self, action: ActionId) -> Tile {
        self.icon.tile(action, self.display_name)
    }
}

/// Standard whole-screen conditions with consistent titles and urgency.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StandardState {
    Empty,
    Offline,
    PermissionDenied,
    Error,
}

impl StandardState {
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Empty => "Nothing here yet",
            Self::Offline => "You're offline",
            Self::PermissionDenied => "Permission needed",
            Self::Error => "Something went wrong",
        }
    }

    /// The mark drawn above the title.
    ///
    /// A state screen has four words on it and a thousand pixels of nothing
    /// under them; the mark is what makes it read as a considered page rather
    /// than a page that failed to load.
    const fn glyph(self) -> Glyph {
        match self {
            // A folder, the place things would be, rather than a bare ring,
            // which on a page this empty read as a placeholder nobody filled.
            Self::Empty => Glyph::Folder,
            // The world, not the Wi-Fi mark: the mark is drawn with every bar
            // lit, which says connected on the one screen that means the
            // opposite, and it is already in the status band beside it.
            Self::Offline => Glyph::Globe,
            // A key, not a person. The commonest way to reach this state is an
            // API key the reader has not installed, and a head and shoulders
            // sends whoever is looking at it hunting for an account setting
            // that does not exist.
            Self::PermissionDenied => Glyph::Key,
            Self::Error => Glyph::Close,
        }
    }
}

/// The application the reader is sent to when a failure is a missing network.
const NETWORK_SETTINGS_APP: &str = "settings";

/// The reserved action that takes a reader from a failure to the Wi-Fi screen.
///
/// Handled by [`AppRunner`] before the application sees it, so an application
/// gets the route by naming the action and never writes a line about it. The
/// name is prefixed because it is the SDK's, not the application's, and an
/// application that happens to call something "wifi" must not collide with it.
///
/// This exists because the advice for [`TaskError::Offline`] ends "Join Wi-Fi
/// and try again" and there was no way to do the first half of that. Every
/// networked application in the tree told the reader to join a network and
/// then offered a single control that retried the thing that had just failed.
/// Getting to Wi-Fi meant leaving for the Kobo reader, coming back through the
/// launcher and into Settings, which is four screens to answer a sentence the
/// application itself put on the panel.
pub const JOIN_WIFI: &str = "kobo.join-wifi";

/// What to put in front of a reader when a task failed.
///
/// One mapping, here, rather than a `match` on [`TaskError`] copied into every
/// application. Five applications wrote five different sentences for the same
/// failure, and adding a variant to `TaskError` broke all of them at once,
/// which is how this came to exist.
///
/// The wording assumes the SDK has already done what it can. By the time an
/// application sees a failure, [`Context::spawn_retrying`] has taken its
/// second attempt, so the advice can be plain rather than hedged.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Failure {
    /// The whole-screen state, for when there is nothing on the page already.
    pub state: StandardState,
    /// One sentence saying what happened and what would change it. Short
    /// enough to sit in a banner over content that is already on screen.
    pub advice: &'static str,
    /// Whether offering a Retry control is honest.
    ///
    /// A refused permission and a body over the ceiling will do the same thing
    /// next time, and a control that cannot help is worse than no control.
    pub retryable: bool,
}

impl Failure {
    /// Reads a task failure the way a reader would.
    #[must_use]
    pub const fn of(error: TaskError) -> Self {
        match error {
            TaskError::Offline => Self {
                state: StandardState::Offline,
                advice: "This reader is not on a network. Join Wi-Fi and try again.",
                retryable: true,
            },
            TaskError::Unreachable => Self {
                state: StandardState::Error,
                advice: "The service did not answer. Try again.",
                retryable: true,
            },
            TaskError::TimedOut => Self {
                state: StandardState::Error,
                advice: "The request took too long. Try again.",
                retryable: true,
            },
            TaskError::Denied => Self {
                state: StandardState::PermissionDenied,
                advice: "This action isn't available.",
                retryable: false,
            },
            // The host's refusal rather than this device's, so the advice
            // points at the service. Retrying is pointless until whoever
            // holds the reader has an account there, and saying "try again"
            // would send them round the same loop.
            TaskError::Unauthorized => Self {
                state: StandardState::PermissionDenied,
                advice:
                    "The service did not accept your account details. Check them and try again.",
                retryable: false,
            },
            // Names the supported way to fix it rather than a path. The path
            // wrapped mid-directory on the panel, and pointing at a file tells
            // whoever is holding the reader to go and edit one by hand when
            // there is a command that does it over Wi-Fi.
            TaskError::NoCredential => Self {
                state: StandardState::PermissionDenied,
                advice: "Add account details to connect this service.",
                retryable: false,
            },
            TaskError::TooLarge => Self {
                state: StandardState::Error,
                advice: "This item is too large to open.",
                retryable: false,
            },
            TaskError::NotFound => Self {
                state: StandardState::Error,
                advice: "This item could not be found. Refresh the list.",
                retryable: false,
            },
            TaskError::RateLimited(_) => Self {
                state: StandardState::Error,
                advice: "The service asked this reader to slow down.",
                retryable: true,
            },
        }
    }

    /// The heading for a whole-screen version of this failure.
    #[must_use]
    pub const fn title(self) -> &'static str {
        self.state.title()
    }

    /// Returns consumer-facing advice without exposing credential identifiers.
    #[must_use]
    pub fn naming(self, _secret: &str) -> String {
        self.advice.to_owned()
    }
}

impl Failure {
    /// Reads a shelf write failure the way a reader would.
    ///
    /// The companion to [`Failure::of`], for the other error type an
    /// application can be handed. [`StoreError`]'s own `Display` is a
    /// diagnostic fragment, so an application that puts it on screen shows a
    /// sentence starting in lower case that names none of the things the
    /// person could do about it.
    ///
    /// None of these is retryable. A full card and a rejected key are both the
    /// same the second time, and the two that are not the application's fault
    /// still need a human to clear space.
    #[must_use]
    pub const fn storing(error: StoreError) -> Self {
        match error {
            StoreError::NoRoom | StoreError::TooFull => Self {
                state: StandardState::Error,
                advice: "There is not enough room left on this reader. \
                         Delete something and try again.",
                retryable: false,
            },
            StoreError::Unwritable => Self {
                state: StandardState::Error,
                advice: "The file could not be saved. If trying again does not help, restart the reader.",
                retryable: false,
            },
            StoreError::Missing => Self {
                state: StandardState::Empty,
                advice: "That file is no longer on this reader.",
                retryable: false,
            },
            // Reachable only from a name the application itself built, so it
            // is a bug in the application rather than anything the reader did.
            StoreError::BadKey => Self {
                state: StandardState::Error,
                advice: "This app could not open or save that file. Check for an app update.",
                retryable: false,
            },
        }
    }
}

/// One action in a standard confirmation screen.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DialogAction {
    pub name: String,
    pub label: String,
    pub state: ControlState,
}

impl DialogAction {
    #[must_use]
    pub fn new(name: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            state: ControlState::Enabled,
        }
    }

    #[must_use]
    pub const fn disabled(mut self, disabled: bool) -> Self {
        self.state = if disabled {
            ControlState::Disabled
        } else {
            ControlState::Enabled
        };
        self
    }
}

/// Builds a retained screen with deterministic identifiers.
///
/// Node identifiers are allocated in declaration order. Action identifiers are
/// derived from their string names, so applications can dispatch actions with
/// [`action_id`] without retaining a builder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScreenBuilder {
    id: u32,
    next_node: u32,
    top_bar: Option<TopBar>,
    nodes: Vec<Node>,
    nav_bar: Option<NavBar>,
    bottom_action: Option<BottomAction>,
    page_turns: Option<kobo_ui::PageTurns>,
    /// A page position or reading menu asked for before the turns, kept
    /// until they arrive, so the order of the calls does not matter.
    turn_extras: (Option<(u16, u16)>, Option<ActionId>),
    hold: Option<ActionId>,
    sweep: bool,
    sweep_tint: Option<Accent>,
    pinch: Option<kobo_ui::PinchActions>,
    owns_back: bool,
    text_scale: Option<kobo_ui::TextScale>,
    overlay: Option<Box<Overlay>>,
    reading: bool,
    reading_font: Option<FontHandle>,
    /// Left to the application unless the screen decides; see
    /// [`ScreenBuilder::accent`] and [`ScreenBuilder::without_accent`].
    accent: ScreenAccent,
    actions: Vec<(String, ActionId)>,
    /// Runs that belong to a node rather than to its text: a coloured heading
    /// or quote. Written only by the calls that add those nodes, in the same
    /// pass, so a node cannot be added without its runs having had the chance
    /// to be recorded.
    runs: BTreeMap<NodeId, Vec<RichTextSpan>>,
    warnings: Vec<LayoutIssue>,
}

/// Deterministically maps an action name to a non-zero wire action ID.
#[must_use]
pub fn action_id(name: &str) -> ActionId {
    ActionId(stable_id(name))
}

fn stable_id(value: &str) -> u32 {
    ActionId::from_name(value).0
}

/// Words from somewhere else, as an ordinary screen can draw them.
///
/// A book's title, a feed's headline, a name typed on another device: the
/// application did not choose their letters, so [`Context::set_screen`]
/// refusing one the face cannot draw only stops the application. Each such
/// character comes back as a box the interface face can draw, the way a
/// reading page draws it.
#[must_use]
pub fn drawable(text: &str) -> std::borrow::Cow<'_, str> {
    kobo_ui::drawable_in(text, kobo_ui::Face::Text)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Command {
    SetScreen(Screen),
    /// Requests a logical viewport direction for this app session.
    SetOrientation(Orientation),
    /// Asks for, or stops asking for, the keys of a connected keyboard.
    ListenForKeys(bool),
    /// Asks to be told, or stops asking to be told, how the reader is held.
    WatchOrientation(bool),
    /// Says which way a sideways page lies.
    TurnSideways(LandscapeTurn),
    SuspendReady {
        generation: u64,
        ready: bool,
    },
    Log {
        level: LogLevel,
        message: String,
    },
    Device(DeviceRequest),
    Spawn {
        task: TaskId,
        work: Task,
    },
    Cancel(TaskId),
    /// Read or write the application's own small state.
    Store(StoreRequest),
    /// Drive a terminal the runtime owns.
    Shell(ShellRequest),
    Exit,
    /// Hand the panel to another application by name.
    Launch(String),
    /// Give the runtime a picture to hold.
    PutPicture {
        handle: PictureHandle,
        width: u32,
        height: u32,
        format: PictureFormat,
        pixels: Vec<u8>,
    },
    /// Release a picture the runtime is holding.
    DropPicture(PictureHandle),
    /// Give the runtime a publisher font to hold for reading screens.
    PutFont {
        handle: FontHandle,
        name: String,
        bytes: Vec<u8>,
    },
    /// Release a publisher font and its glyph cache.
    DropFont(FontHandle),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Context {
    commands: Vec<Command>,
    home_display: Option<HomeDisplay>,
    /// A standalone context uses the current SDK.
    protocol_version: Option<u8>,
    next_task: u32,
    in_flight: usize,
    /// Timers under way, where they take no place from other work.
    timers: BTreeSet<TaskId>,
    offers: Offers,
    metrics: DisplayMetrics,
    /// Whether the reader's panel shows colour, as the runtime said when this
    /// application connected. False under a runner that never connected, so
    /// an application's own tests see a greyscale reader unless they ask.
    colour_panel: bool,
    /// Whether the runtime said that sound cannot be played here. Kept as
    /// the refusal so that a context nobody told anything is a reader with
    /// sound, which is what an older runtime leaves an application to assume.
    without_audio: bool,
    /// Work the runner should try once more if it comes back retryable.
    ///
    /// Collected here and drained by the runner, because a context is built
    /// fresh for every callback and anything kept in it would be forgotten
    /// before the answer arrived.
    retrying: Vec<(TaskId, Task)>,
    /// The connections that can be spoken over.
    sockets: sockets::Waiting,
    /// Those that cannot any more, and have not ended yet.
    sockets_ending: usize,
    orders: Vec<sockets::Order>,
}

impl Context {
    /// Requests landscape or portrait for this app session.
    ///
    /// Portrait is the default and is restored automatically when the runtime
    /// returns to the reader. Apps should lay out with
    /// [`DisplayMetrics::oriented`] for the direction they request.
    pub fn set_orientation(&mut self, orientation: Orientation) {
        self.commands.push(Command::SetOrientation(orientation));
    }

    /// A context that measures for the panel held `orientation`, and does
    /// nothing else.
    ///
    /// Everything that paginates measures against this context's panel, which
    /// is the panel as the runtime first described it: upright. An
    /// application that asked for [`Orientation::Landscape`] draws on a panel
    /// that is wider than it is tall, so its lists and its pages have to be
    /// measured that way too, every one of them and not only its prose, which
    /// is all [`Self::paginate_oriented`] covers.
    ///
    /// Only for measuring. What is asked of the context this returns goes
    /// nowhere: a screen set on it is never drawn and a request made of it is
    /// never sent.
    #[must_use]
    pub fn measuring(&self, orientation: Orientation) -> Self {
        Self {
            metrics: self.metrics.oriented(orientation),
            ..Self::default()
        }
    }

    /// Asks the runtime for the keys of a keyboard connected to the reader,
    /// or stops asking.
    ///
    /// Not listening is the default. While an application listens and is in
    /// front, every key pressed arrives at [`KoboApp::on_key`]; nothing
    /// arrives while it is behind another application or while the runtime's
    /// own text field is open, which the keys type into instead. There is no
    /// answer, because a keyboard can be connected or put away at any moment
    /// and the first key is the only report of it worth having.
    ///
    /// Ask once, in `on_start`. A runtime from before keyboards ends the
    /// session of an application that asks, so a Store application that calls
    /// this names the first release with keyboards as its minimum.
    pub fn listen_for_keys(&mut self, listening: bool) {
        self.commands.push(Command::ListenForKeys(listening));
    }

    /// Asks the runtime to say how the reader is held, upright or on its
    /// side, or stops asking.
    ///
    /// For an application that turns its page with the reader. The answer
    /// arrives at [`KoboApp::on_held`], once straight away and again each
    /// time the reader is turned. The first answer is `None` on a reader
    /// that has not yet said which way up it is, and a reader with no sensor
    /// never does, so an application keeps a switch of its own on offer
    /// until an answer with an orientation in it arrives.
    ///
    /// Being told is all this does. The panel turns when the application
    /// asks with [`Self::set_orientation`], so an application decides for
    /// itself whether to follow. The same caution about older runtimes
    /// applies as for [`Self::listen_for_keys`].
    pub fn watch_orientation(&mut self, watching: bool) {
        self.commands.push(Command::WatchOrientation(watching));
    }

    /// Says which way the page lies when it is sideways: a quarter turn
    /// clockwise, which is where it lies until this is asked, or the other
    /// way.
    ///
    /// For a reader that cannot tell which way it is held, whose owner's
    /// stand or case holds it on one side rather than the other. A reader
    /// that does report how it is held turns the page by that the next time
    /// it is turned. Send it before [`Self::set_orientation`] so the page is
    /// drawn once, the right way. A runtime from before it ends the session
    /// of an application that sends it, so a Store application that calls
    /// this names the first release carrying it as its minimum.
    pub fn turn_sideways(&mut self, turn: LandscapeTurn) {
        self.commands.push(Command::TurnSideways(turn));
    }

    /// The panel this application is drawing to.
    ///
    /// An application never positions anything, so this is not for layout. It
    /// is for the few decisions only the application can make, above all where
    /// to break a long document into pages, which depends on how much text the
    /// panel physically holds.
    #[must_use]
    pub const fn metrics(&self) -> DisplayMetrics {
        self.metrics
    }

    /// Whether this session can ask the runtime to render part of a PDF page.
    /// Earlier protocols can request a full page and crop it locally.
    #[must_use]
    pub fn supports_pdf_regions(&self) -> bool {
        self.protocol_version.unwrap_or(kobo_protocol::VERSION) >= kobo_protocol::PDF_REGION_VERSION
    }

    /// Whether the reader's panel shows colour.
    ///
    /// For the one decision an application makes about colour: whether to
    /// read a picture in colour and send it that way, which costs three times
    /// the bytes and buys nothing on a greyscale reader. Everything else that
    /// is coloured on a colour panel, the accent and the controls, is the
    /// runtime's doing and needs no asking.
    #[must_use]
    pub const fn panel_shows_colour(&self) -> bool {
        self.colour_panel
    }

    /// Whether sound can be played on this reader.
    ///
    /// Many have no Bluetooth, and there an application that only plays sound
    /// is not worth offering. True under a runtime too old to say.
    #[must_use]
    pub const fn plays_audio(&self) -> bool {
        !self.without_audio
    }

    /// [`Self::put_picture`] or [`Self::put_colour_picture`], whichever the
    /// panel can show.
    ///
    /// The grey plane is always needed, because it is what a greyscale
    /// reader draws and what the runtime plans refreshes from; the colour
    /// plane is sent only when it exists and the panel has a filter to show
    /// it through. One call, so an application that reads with
    /// `kobo_image::decode_colour` on a colour reader and `decode` elsewhere
    /// has nothing else to decide.
    pub fn put_picture_shown(
        &mut self,
        handle: PictureHandle,
        width: u32,
        height: u32,
        grey: Vec<u8>,
        colour: Option<Vec<u8>>,
    ) -> Option<TilePicture> {
        match colour {
            Some(rgb) if self.colour_panel => self.put_colour_picture(handle, width, height, rgb),
            _ => self.put_picture(handle, width, height, grey),
        }
    }

    /// The same panel, measured at a different text size.
    ///
    /// For an application that sets [`ScreenBuilder::text_scale`]: paginate
    /// with this, at the same scale the screen asks for, or the page that was
    /// measured is not the page that gets drawn and its last paragraph is lost
    /// with nothing on the panel to say so.
    #[must_use]
    pub const fn metrics_at(&self, scale: kobo_ui::TextScale) -> DisplayMetrics {
        let mut metrics = self.metrics;
        metrics.text_scale = scale;
        metrics
    }

    /// Breaks prose into pages that fit this panel.
    ///
    /// Each page is a list of paragraphs to emit as separate text nodes, in
    /// order. Measuring is done with the runtime's own wrapping and line
    /// height, so a page that fits here is a page that will be drawn whole:
    /// layout stops at the bottom of the content area and silently drops the
    /// rest, which for a book means losing its last paragraph with nothing on
    /// the panel to say so.
    ///
    /// `nav_bar` says whether the reading screen pins its page controls to the
    /// bottom, which it should: controls at the end of the flow are the first
    /// thing a long page pushes off the panel.
    #[must_use]
    pub fn paginate(&self, text: &str, nav_bar: bool) -> Vec<Vec<String>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            kobo_ui::paginate(text, self.paged_area(nav_bar))
        })
    }

    /// Paginate interface prose for an app-requested orientation. Pair this
    /// with `set_orientation` and measure the rest of the view with
    /// `metrics().oriented(orientation)`; the physical handshake is unchanged.
    #[must_use]
    pub fn paginate_oriented(
        &self,
        text: &str,
        nav_bar: bool,
        orientation: Orientation,
    ) -> Vec<Vec<String>> {
        let measuring = Self {
            metrics: self.metrics.oriented(orientation),
            ..Self::default()
        };
        measuring.paginate(text, nav_bar)
    }

    /// Breaks a book into pages, measured in the reading face.
    ///
    /// The companion to [`ScreenBuilder::reading`], and the only correct way to
    /// paginate for it: a serif sets the same words wider and on more generous
    /// lines, so a page measured in the interface face runs past the bottom of
    /// the one it is drawn on and loses its last lines with nothing on the
    /// panel to say so.
    #[must_use]
    pub fn paginate_reading(&self, text: &str, nav_bar: bool) -> Vec<Vec<String>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            kobo_ui::with_reading_scale(self.metrics.text_scale, || {
                kobo_ui::paginate(text, self.paged_area_in(nav_bar, kobo_ui::Face::Reading))
            })
        })
    }

    /// Breaks prose into pages for a screen that is nothing but the page
    /// and what stands at its foot: set in the reading face, its top bar
    /// hidden until the reader asks for it, and sharing the panel with
    /// whatever `foot` draws under the words, such as a row of keys.
    ///
    /// For a page that is being written rather than read. Such a page has
    /// the whole panel, so it is taller than [`Self::paginate_reading`]
    /// allows for, and then gives up exactly the room its foot takes, which
    /// only the layout engine can say. `foot` is that part of the screen
    /// built on its own; a fill in it is ignored, since the fill is the page.
    /// Pass `None` for a page with nothing under it.
    ///
    /// Each paragraph carries a number of the application's choosing, handed
    /// back on every piece it ends up in, so a paragraph split across two
    /// pages can be traced to where it came from.
    ///
    /// `scale` is the size the words are set at, when the page has a size of
    /// its own; `None` is the reader's. Only the words move: the foot is
    /// interface and keeps the reader's size, as the bars of a book do.
    ///
    /// Pair with a screen built `with_reading(true)`,
    /// `with_auto_hidden_top_bar(true)` and `with_text_scale(scale)`, and
    /// draw each piece with [`ScreenBuilder::rich_text`], as a book's prose
    /// is drawn. For a reader held sideways, ask [`Self::measuring`] for the
    /// page.
    #[must_use]
    pub fn paginate_page(
        &self,
        paragraphs: &[(u32, &str)],
        foot: Option<&Screen>,
        scale: Option<kobo_ui::TextScale>,
    ) -> Vec<Vec<(u32, String)>> {
        let metrics = self.metrics;
        let tagged = paragraphs
            .iter()
            .map(|(tag, text)| (*tag, 0, QuoteRole::Body, *text))
            .collect::<Vec<_>>();
        kobo_ui::with_text_scale(metrics.text_scale, || {
            kobo_ui::with_reading_scale(scale.unwrap_or(metrics.text_scale), || {
                let mut area = metrics.prose_area_in(false, false, kobo_ui::Face::Reading);
                if let Some(foot) = foot {
                    // Measured as part of the page it will be drawn on: a
                    // reading screen with no bar, whatever the screen it
                    // was built as says.
                    let mut foot = foot
                        .clone()
                        .with_reading(true)
                        .with_auto_hidden_top_bar(true);
                    foot.top_bar = None;
                    foot.nodes.retain(|node| !matches!(node, Node::Flex { .. }));
                    // With no chrome, because none is drawn on such a page,
                    // and separated from the last paragraph by the gap
                    // between any two nodes.
                    let taken = foot
                        .layout_with(&metrics, &Chrome::default())
                        .content_used()
                        .saturating_add(area.gap);
                    area.height = area.height.saturating_sub(taken).max(1);
                }
                kobo_ui::paginate_tagged(&tagged, &metrics, area)
                    .into_iter()
                    .map(|page| {
                        page.into_iter()
                            .map(|(tag, _, _, text)| (tag, text))
                            .collect()
                    })
                    .collect()
            })
        })
    }

    /// The same, at a text size other than the reader's own.
    ///
    /// Pair with [`ScreenBuilder::text_scale`] set to the same value.
    #[must_use]
    pub fn paginate_at(
        &self,
        text: &str,
        nav_bar: bool,
        scale: kobo_ui::TextScale,
    ) -> Vec<Vec<String>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            // Measured with the prose actually at that size. Setting it on the
            // metrics alone moves the margins and leaves the words the size they
            // were, which is how a page comes out measured for one size and drawn
            // at another. Only the prose moves: the bars above and below are
            // interface and keep the reader's own size, which is what makes the
            // page area the same whatever size the book is set at.
            kobo_ui::with_reading_scale(scale, || {
                let metrics = self.metrics_at(scale);
                let mut area = metrics.prose_area_in(true, nav_bar, kobo_ui::Face::Reading);
                area.height = area
                    .height
                    .saturating_sub(metrics.status_band_height())
                    .saturating_sub(metrics.page_position_band())
                    .max(1);
                kobo_ui::paginate(text, area)
            })
        })
    }

    /// Breaks threaded prose into pages that fit this panel, keeping the
    /// depth of every paragraph.
    ///
    /// Indentation has to be measured, not applied afterwards: an indented
    /// paragraph is narrower, so it wraps to more lines and eats more of the
    /// page. Feed the result straight to [`ScreenBuilder::quote`].
    #[must_use]
    pub fn paginate_quoted(
        &self,
        paragraphs: &[(u8, QuoteRole, &str)],
        nav_bar: bool,
    ) -> Vec<Vec<(u8, QuoteRole, String)>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            kobo_ui::paginate_quoted(paragraphs, &self.metrics, self.paged_area(nav_bar))
        })
    }

    /// The same, carrying a number of the application's choosing through the
    /// break so that a paragraph on a page can be traced back to what it came
    /// from. See [`kobo_ui::paginate_tagged`].
    #[must_use]
    pub fn paginate_tagged(
        &self,
        paragraphs: &[(u32, u8, QuoteRole, &str)],
        nav_bar: bool,
    ) -> Vec<Vec<(u32, u8, QuoteRole, String)>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            kobo_ui::paginate_tagged(paragraphs, &self.metrics, self.paged_area(nav_bar))
        })
    }

    /// The same, for a screen that draws a block of its own above the first
    /// page of the prose and nothing above the rest.
    ///
    /// `placed` is that block, built as a screen and measured here. A detail
    /// screen is usually this shape: facts, a picture or a byline at the head
    /// of something long, and only at the head of it.
    #[must_use]
    pub fn paginate_tagged_under(
        &self,
        paragraphs: &[(u32, u8, QuoteRole, &str)],
        nav_bar: bool,
        placed: &Screen,
    ) -> Vec<Vec<(u32, u8, QuoteRole, String)>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            let used = placed
                .layout_with(&self.metrics, &Chrome::measuring(true))
                .content_used();
            kobo_ui::paginate_tagged_below(
                paragraphs,
                &self.metrics,
                self.paged_area(nav_bar),
                used,
            )
        })
    }

    /// `text` cut to the single line a list row can show, ellipsised if it
    /// did not fit.
    ///
    /// A title that wraps makes its row taller than the one above it, and a
    /// list whose rows all differ in height is one the eye has to re-measure
    /// on every line. Measured against the same width the layout engine gives
    /// a row's words, so what fits here is what fits there.
    #[must_use]
    pub fn one_line_row(&self, text: &str, nav_bar: bool) -> String {
        self.clamped_row(text, 1, nav_bar)
    }

    /// `text` cut to at most `lines` lines of a list row.
    ///
    /// Two is the useful setting for anything written elsewhere (a headline, a
    /// subject line, a filename) because one line ellipsises most of them
    /// mid-sentence. Rows then differ in height, which [`Self::paginate_rows`]
    /// already accounts for.
    #[must_use]
    pub fn clamped_row(&self, text: &str, lines: usize, nav_bar: bool) -> String {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            let area = self.metrics.prose_area(true, nav_bar);
            kobo_ui::clamp_lines(
                text,
                kobo_ui::row_text_width(&self.metrics, area),
                kobo_ui::FontSize::Body,
                lines,
            )
        })
    }

    /// Clamp a title using the wider leading column of cover rows.
    #[must_use]
    pub fn clamped_cover_row(&self, text: &str, lines: usize, nav_bar: bool) -> String {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            let area = self.metrics.prose_area(true, nav_bar);
            kobo_ui::clamp_lines(
                text,
                kobo_ui::cover_row_text_width(&self.metrics, area),
                kobo_ui::FontSize::Body,
                lines,
            )
        })
    }

    /// The same, for a row that carries `trailing` at its trailing edge.
    ///
    /// The value keeps its column and the title gives up its own, so a title
    /// clamped at the full row width spills onto a third line beside a score.
    /// Measured against the width the title will really have.
    #[must_use]
    pub fn clamped_row_beside(
        &self,
        text: &str,
        trailing: &str,
        lines: usize,
        nav_bar: bool,
    ) -> String {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            let area = self.metrics.prose_area(true, nav_bar);
            kobo_ui::clamp_lines(
                text,
                kobo_ui::row_title_width(&self.metrics, area, trailing, false),
                kobo_ui::FontSize::Body,
                lines,
            )
        })
    }

    /// `text` cut to one line of a row that carries an overflow mark.
    ///
    /// The mark keeps a finger's width of the row whatever the title says, so
    /// a title clamped at the full row width runs under the dots.
    #[must_use]
    pub fn one_line_row_with_menu(&self, text: &str, nav_bar: bool) -> String {
        self.clamped_row_with_menu(text, 1, nav_bar)
    }

    /// Clamps a row against the width left by its overflow menu.
    #[must_use]
    pub fn clamped_row_with_menu(&self, text: &str, lines: usize, nav_bar: bool) -> String {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            let area = self.metrics.prose_area(true, nav_bar);
            kobo_ui::clamp_lines(
                text,
                kobo_ui::row_title_width(&self.metrics, area, "", true),
                kobo_ui::FontSize::Body,
                lines,
            )
        })
    }

    /// The content area an application screen actually gets.
    ///
    /// Less the status band, which the runtime draws above everything else and
    /// never tells the application about. `prose_area` describes the panel,
    /// not the screen: it knows about the top bar and the bottom one because
    /// the application asked for those, and nothing about the strip carrying
    /// the clock, the signal and the battery. Every paginator measured against
    /// the panel and came back with a page six millimetres taller than the one
    /// that would be drawn.
    ///
    /// This is the same band [`Chrome::measuring`] puts back for anything that
    /// measures a built screen, which is why the two disagreed.
    fn screen_area(&self, nav_bar: bool) -> ProseArea {
        self.screen_area_in(nav_bar, kobo_ui::Face::Text)
    }

    /// The same, in one face. A serif sets the same words on more generous
    /// lines, so a book measured in the interface face runs past the bottom of
    /// the page it is drawn on.
    fn screen_area_in(&self, nav_bar: bool, face: kobo_ui::Face) -> ProseArea {
        let mut area = self.metrics.prose_area_in(true, nav_bar, face);
        area.height = area
            .height
            .saturating_sub(self.metrics.status_band_height())
            .max(1);
        area
    }

    /// Breaks a list of rows into pages that fit this panel.
    ///
    /// Returns the row indices belonging to each page. Nothing in this UI
    /// scrolls: a panel that takes most of a second to repaint cannot follow a
    /// finger, so a list longer than the screen is turned like a page rather
    /// than dragged. Without this an application has no way to know where the
    /// fold is, and the layout engine simply stops drawing at the bottom.
    #[must_use]
    pub fn paginate_rows(&self, rows: &[(&str, &str)], nav_bar: bool) -> Vec<Vec<usize>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            page_memo::rows(rows, &self.metrics, self.paged_area(nav_bar))
        })
    }

    /// Paginates rows below an attention banner, reserving its measured height.
    /// Use `nav_bar` when a fixed bottom action is also present.
    ///
    /// Measures the words of an info or attention banner. A banner with an
    /// action, or a success or error banner with its mark, is taller: use
    /// [`Self::paginate_rows_below_banner`] for those.
    #[must_use]
    pub fn paginate_rows_below_notice(
        &self,
        rows: &[(&str, &str)],
        nav_bar: bool,
        notice: Option<&str>,
    ) -> Vec<Vec<usize>> {
        self.paginate_rows_below_banner(rows, nav_bar, notice.map(BannerShape::from))
    }

    /// Paginates rows with overflow menus beneath a measured notice.
    ///
    /// As [`Self::paginate_rows_below_notice`]; for a banner with an action
    /// or a mark use [`Self::paginate_rows_with_menu_below_banner`].
    #[must_use]
    pub fn paginate_rows_with_menu_below_notice(
        &self,
        rows: &[(&str, &str)],
        nav_bar: bool,
        notice: Option<&str>,
    ) -> Vec<Vec<usize>> {
        self.paginate_rows_with_menu_below_banner(rows, nav_bar, notice.map(BannerShape::from))
    }

    /// Paginates rows below a banner, reserving all of its height: the words,
    /// the mark a success or an error banner sets ahead of them, and the line
    /// its action takes. Use `nav_bar` when a fixed bottom action is also
    /// present.
    ///
    /// This is what lets a retry sit on the banner that explains the failure
    /// over a list that pages.
    #[must_use]
    pub fn paginate_rows_below_banner(
        &self,
        rows: &[(&str, &str)],
        nav_bar: bool,
        banner: Option<BannerShape<'_>>,
    ) -> Vec<Vec<usize>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            page_memo::rows(rows, &self.metrics, self.area_below(nav_bar, banner))
        })
    }

    /// The same, for rows that carry an overflow mark.
    #[must_use]
    pub fn paginate_rows_with_menu_below_banner(
        &self,
        rows: &[(&str, &str)],
        nav_bar: bool,
        banner: Option<BannerShape<'_>>,
    ) -> Vec<Vec<usize>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            page_memo::rows_with_menu(rows, &self.metrics, self.area_below(nav_bar, banner))
        })
    }

    /// The same, for rows that carry a button, a count, a menu or a value at
    /// their right edge, each described by its own [`RowEdge`].
    ///
    /// A row button and a badge each keep a column the title cannot use, so a
    /// list measured as though they were not there packs a row too many and
    /// draws it under the bar. Rows without anything at the edge pass
    /// `RowEdge::new()`.
    #[must_use]
    pub fn paginate_rows_with_edges_below_banner(
        &self,
        rows: &[(&str, &str, RowEdge<'_>)],
        nav_bar: bool,
        banner: Option<BannerShape<'_>>,
    ) -> Vec<Vec<usize>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            page_memo::rows_with_edges(rows, &self.metrics, self.area_below(nav_bar, banner))
        })
    }

    /// The same, under a built prefix rather than a banner, as
    /// [`Self::paginate_rows_under`] measures it.
    #[must_use]
    pub fn paginate_rows_with_edges_under(
        &self,
        rows: &[(&str, &str, RowEdge<'_>)],
        nav_bar: bool,
        position: Position,
        placed: &Screen,
    ) -> Vec<Vec<usize>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            let used = placed
                .layout_with(&self.metrics, &Chrome::measuring(true))
                .content_used();
            let mut area = self.area_for(nav_bar, position);
            area.height = area
                .height
                .saturating_sub(used.saturating_add(area.gap))
                .max(0);
            page_memo::rows_with_edges(rows, &self.metrics, area)
        })
    }

    /// `text` cut to at most `lines` lines of a row with `edge` at its right
    /// edge, measured at the width the title will really have there.
    #[must_use]
    pub fn clamped_row_with_edge(
        &self,
        text: &str,
        lines: usize,
        nav_bar: bool,
        edge: RowEdge<'_>,
    ) -> String {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            let area = self.metrics.prose_area(true, nav_bar);
            kobo_ui::clamp_lines(
                text,
                kobo_ui::row_title_width_at_edge(&self.metrics, area, edge),
                kobo_ui::FontSize::Body,
                lines,
            )
        })
    }

    /// The page a list gets under `banner`, less the banner and the gap after
    /// it.
    fn area_below(&self, nav_bar: bool, banner: Option<BannerShape<'_>>) -> ProseArea {
        let mut area = self.paged_area(nav_bar);
        if let Some(banner) = banner {
            area.height = area
                .height
                .saturating_sub(banner.height(area.width, &self.metrics))
                .saturating_sub(area.gap)
                .max(1);
        }
        area
    }

    /// The content area a screen that pages actually gets.
    ///
    /// Less the strip the page position takes, which the layout engine
    /// reserves before it places anything. Reserved here whether or not the
    /// caller ends up drawing a position, because everything that paginates
    /// turns pages, and the two mistakes are not equal: reserving a strip that
    /// is not used costs one line of white at the foot of the page, and not
    /// reserving one that is used costs the last row, drawn underneath the
    /// position and clipped by the bar.
    fn paged_area(&self, nav_bar: bool) -> ProseArea {
        self.paged_area_in(nav_bar, kobo_ui::Face::Text)
    }

    /// The same, in one face.
    fn paged_area_in(&self, nav_bar: bool, face: kobo_ui::Face) -> ProseArea {
        let mut area = self.screen_area_in(nav_bar, face);
        area.height = area
            .height
            .saturating_sub(self.metrics.page_position_band())
            .max(1);
        area
    }

    /// The same, for rows that carry a value at their trailing edge.
    ///
    /// Paired with [`ScreenBuilder::rows_with_trailing`]: the value keeps its
    /// column and the title gives up its own, so a list paginated as though
    /// the rows were full width comes back one row too many and the last one
    /// is drawn under the bottom bar.
    #[must_use]
    pub fn paginate_rows_with_trailing(
        &self,
        rows: &[(&str, &str, &str)],
        nav_bar: bool,
    ) -> Vec<Vec<usize>> {
        self.paginate_rows_with_trailing_at(rows, nav_bar, Position::AtTheFoot)
    }

    /// The same, for a ranked list, whose rows lead with digits.
    ///
    /// `highest` is the largest rank on show. Digits are narrower than a
    /// mark, and the layout engine draws the column at what sits in it, so a
    /// ranked list measured against a mark gives every title away and comes
    /// back a row short.
    #[must_use]
    pub fn paginate_ranked_rows_with_trailing(
        &self,
        rows: &[(&str, &str, &str)],
        nav_bar: bool,
        highest: u16,
        position: Position,
    ) -> Vec<Vec<usize>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            page_memo::ranked_rows_with_trailing(
                rows,
                &self.metrics,
                self.area_for(nav_bar, position),
                highest,
            )
        })
    }

    /// The same, for a screen that says which page it is on somewhere else.
    ///
    /// The layout engine reserves the position strip only when there is a
    /// position to draw in it, so a screen that carries the count in its top
    /// bar and paginates as though the strip were there is handed a shorter
    /// page than it will be drawn on, and gives up the last row for a strip
    /// nobody reserved.
    #[must_use]
    pub fn paginate_rows_with_trailing_at(
        &self,
        rows: &[(&str, &str, &str)],
        nav_bar: bool,
        position: Position,
    ) -> Vec<Vec<usize>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            page_memo::rows_with_trailing(rows, &self.metrics, self.area_for(nav_bar, position))
        })
    }

    /// The same, when one section header is drawn immediately above the rows.
    ///
    /// A section is content rather than chrome, so the panel area cannot
    /// reserve it automatically. Measuring the rows against the whole content
    /// area puts the final row underneath the bottom controls on a full page.
    /// This subtracts both the header and the inter-node gap the layout engine
    /// places after it.
    #[must_use]
    pub fn paginate_rows_with_trailing_after_section_at(
        &self,
        rows: &[(&str, &str, &str)],
        nav_bar: bool,
        position: Position,
    ) -> Vec<Vec<usize>> {
        self.paginate_rows_below_section(rows, nav_bar, position, None)
    }

    /// Measure rows after a section and an optional inline banner, reserving
    /// both their actual heights. Use the same banner text when building.
    #[must_use]
    pub fn paginate_rows_below_section(
        &self,
        rows: &[(&str, &str, &str)],
        nav_bar: bool,
        position: Position,
        notice: Option<&str>,
    ) -> Vec<Vec<usize>> {
        self.paginate_rows_below_section_by(rows, nav_bar, position, notice, false)
    }

    /// Measure cover rows below a section and optional banner. Reserve the same
    /// cover column for missing images with `RowLead::Picture` and its fallback.
    #[must_use]
    pub fn paginate_cover_rows_below_section(
        &self,
        rows: &[(&str, &str, &str)],
        nav_bar: bool,
        position: Position,
        notice: Option<&str>,
    ) -> Vec<Vec<usize>> {
        self.paginate_rows_below_section_by(rows, nav_bar, position, notice, true)
    }

    fn paginate_rows_below_section_by(
        &self,
        rows: &[(&str, &str, &str)],
        nav_bar: bool,
        position: Position,
        notice: Option<&str>,
        covers: bool,
    ) -> Vec<Vec<usize>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            let mut area = self.area_for(nav_bar, position);
            if let Some(notice) = notice {
                area.height = area
                    .height
                    .saturating_sub(kobo_ui::banner_height(notice, area.width, &self.metrics))
                    .saturating_sub(area.gap)
                    .max(1);
            }
            area.height = area
                .height
                .saturating_sub(kobo_ui::section_height(&self.metrics))
                .saturating_sub(area.gap)
                .max(1);
            if covers {
                page_memo::cover_rows(rows, &self.metrics, area)
            } else {
                page_memo::rows_with_trailing(rows, &self.metrics, area)
            }
        })
    }

    /// Measure rows below a built prefix containing the same headings, filters,
    /// or notices that will precede the list. The prefix must not include the
    /// list itself or a page-position strip; those are reserved here.
    #[must_use]
    pub fn paginate_rows_under(
        &self,
        rows: &[(&str, &str)],
        nav_bar: bool,
        position: Position,
        placed: &Screen,
    ) -> Vec<Vec<usize>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            let used = placed
                .layout_with(&self.metrics, &Chrome::measuring(true))
                .content_used();
            let mut area = self.area_for(nav_bar, position);
            area.height = area
                .height
                .saturating_sub(used.saturating_add(area.gap))
                .max(0);
            page_memo::rows(rows, &self.metrics, area)
        })
    }

    /// The same, for rows that carry an overflow mark against their right edge.
    ///
    /// Separate from [`Self::paginate_rows_under`] because the mark takes a
    /// column out of the title, and a list measured as though it did not
    /// comes back with rows that wrap when they are drawn: the last row of
    /// every page then falls under the position strip.
    #[must_use]
    pub fn paginate_rows_with_menu_under(
        &self,
        rows: &[(&str, &str)],
        nav_bar: bool,
        position: Position,
        placed: &Screen,
    ) -> Vec<Vec<usize>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            let used = placed
                .layout_with(&self.metrics, &Chrome::measuring(true))
                .content_used();
            let mut area = self.area_for(nav_bar, position);
            area.height = area
                .height
                .saturating_sub(used.saturating_add(area.gap))
                .max(0);
            page_memo::rows_with_menu(rows, &self.metrics, area)
        })
    }

    /// The same, for rows that lead with a rank rather than a mark.
    ///
    /// The lead column is as wide as the highest number it has to hold, so a
    /// list measured as though it led with a mark hands every title the wrong
    /// width and comes back a row short.
    #[must_use]
    pub fn paginate_ranked_rows_under(
        &self,
        rows: &[(&str, &str)],
        nav_bar: bool,
        highest: u16,
        position: Position,
        placed: &Screen,
    ) -> Vec<Vec<usize>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            let used = placed
                .layout_with(&self.metrics, &Chrome::measuring(true))
                .content_used();
            let mut area = self.area_for(nav_bar, position);
            area.height = area
                .height
                .saturating_sub(used.saturating_add(area.gap))
                .max(0);
            let rows: Vec<(&str, &str, &str)> = rows
                .iter()
                .map(|(title, summary)| (*title, *summary, ""))
                .collect();
            page_memo::ranked_rows_with_trailing(&rows, &self.metrics, area, highest)
        })
    }

    /// The page a list gets, given where it says which page that is.
    fn area_for(&self, nav_bar: bool, position: Position) -> kobo_ui::ProseArea {
        match position {
            Position::AtTheFoot => self.paged_area(nav_bar),
            Position::Elsewhere => self.screen_area(nav_bar),
        }
    }

    /// The same, for rows that carry an overflow mark against their right edge.
    #[must_use]
    pub fn paginate_rows_with_menu(&self, rows: &[(&str, &str)], nav_bar: bool) -> Vec<Vec<usize>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            page_memo::rows_with_menu(rows, &self.metrics, self.paged_area(nav_bar))
        })
    }

    /// The same, where some rows open a new section.
    ///
    /// A section header is never left at the foot of a page with its first row
    /// overleaf. Pass `Some(title)` against the row a section begins at, and
    /// re-emit that title before the row when you draw the page.
    #[must_use]
    pub fn paginate_rows_in_sections(
        &self,
        rows: &[(Option<&str>, &str, &str)],
        nav_bar: bool,
    ) -> Vec<Vec<usize>> {
        // Measured as rows whose trailing value is empty, which is how the
        // layout engine measures them itself.
        let rows: Vec<_> = rows
            .iter()
            .map(|&(section, title, summary)| (section, title, summary, ""))
            .collect();
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            page_memo::rows_in_sections_with_trailing(
                &rows,
                &self.metrics,
                self.paged_area(nav_bar),
            )
        })
    }

    /// The same, for a list in labelled groups drawn under and over something
    /// of the application's own.
    ///
    /// `placed` is everything on the screen that is not the list: a row of
    /// filter chips above it, the buttons under it. Measured rather than
    /// guessed, because both of those change size with the reader's text
    /// setting and a list paginated as though they were not there puts its
    /// last row through them.
    #[must_use]
    pub fn paginate_rows_in_sections_under(
        &self,
        rows: &[(Option<&str>, &str, &str)],
        nav_bar: bool,
        position: Position,
        placed: &Screen,
    ) -> Vec<Vec<usize>> {
        let rows: Vec<_> = rows
            .iter()
            .map(|&(section, title, summary)| (section, title, summary, ""))
            .collect();
        self.paginate_rows_in_sections_with_trailing_under(&rows, nav_bar, position, placed)
    }

    /// The same, for sectioned rows drawn with
    /// [`ScreenBuilder::rows_with_trailing`],
    /// measured with the value each one carries at its trailing edge.
    #[must_use]
    pub fn paginate_rows_in_sections_with_trailing_under(
        &self,
        rows: &[(Option<&str>, &str, &str, &str)],
        nav_bar: bool,
        position: Position,
        placed: &Screen,
    ) -> Vec<Vec<usize>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            let used = placed
                .layout_with(&self.metrics, &Chrome::measuring(true))
                .content_used();
            let mut area = self.area_for(nav_bar, position);
            area.height = area
                .height
                .saturating_sub(used.saturating_add(area.gap))
                .max(0);
            page_memo::rows_in_sections_with_trailing(rows, &self.metrics, area)
        })
    }

    /// Breaks a grid of tiles into pages that fit this panel.
    ///
    /// Returns the tile indices belonging to each page. The count of tiles a
    /// panel holds is a measurement, not a constant: a Clara fits two columns
    /// and a Sage three, so an application that picked a number would silently
    /// lose its last entries on every panel but the one it was written on.
    ///
    /// Unlike a list, a grid is measured against the whole area rather than
    /// the area less the page position's strip. A grid clamps itself: cells
    /// are a fixed set on a panel that does not scroll, so when the room is
    /// short the layout shrinks the body rather than drawing past the bottom,
    /// and a row is never lost to a strip that was reserved and not used.
    /// Reserving it here is what cost the launcher a whole row of
    /// applications, because a grid's granularity is a third of the panel
    /// where a list's is one line.
    #[must_use]
    pub fn paginate_tiles(&self, count: usize, shape: TileShape, nav_bar: bool) -> Vec<Vec<usize>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            kobo_ui::paginate_tiles(count, &self.metrics, shape, self.screen_area(nav_bar))
        })
    }

    /// Breaks a grid of tiles into pages that fit *under* what is already there.
    ///
    /// `placed` is the screen built with everything that precedes the grid --
    /// a band, a heading, a row. Its height is measured with the same engine
    /// that will draw it rather than estimated, because a grid that overruns
    /// loses its last tiles without a word, and the alternative in practice is
    /// to surrender a whole row of applications to be safe.
    #[must_use]
    pub fn paginate_tiles_under(
        &self,
        count: usize,
        shape: TileShape,
        nav_bar: bool,
        placed: &Screen,
    ) -> Vec<Vec<usize>> {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            let used = placed
                .layout_with(&self.metrics, &Chrome::measuring(true))
                .content_used();
            let mut area = self.screen_area(nav_bar);
            area.height = area
                .height
                .saturating_sub(used.saturating_add(area.gap))
                .max(1);
            kobo_ui::paginate_tiles(count, &self.metrics, shape, area)
        })
    }

    /// Open a web address: in the installed application that declares it opens
    /// such links, when somebody has just tapped one, and otherwise in the
    /// system browser. Never in this application, so linking to a page it
    /// could show itself opens the page. Builders also accept an HTTP(S) URL
    /// as the action name of a link, row or button. Installed apps need the
    /// network capability and must be in the foreground.
    /// A true return value means the URL was queued, not that it was opened.
    pub fn open_url(&mut self, url: &str) -> bool {
        if !kobo_protocol::is_web_url(url) {
            return false;
        }
        self.launch(url);
        true
    }

    /// Asks the runtime to hand the panel to another application.
    ///
    /// The name is looked up in the catalogue the runtime maintains; an
    /// application cannot name a path, so it cannot start anything that was not
    /// installed. Whether this is permitted at all is a capability, so an
    /// ordinary application asking for it is simply refused.
    ///
    /// This application stops when the other one starts and is started again
    /// when it finishes, so any state that must survive has to be saved first.
    pub fn launch(&mut self, name: impl Into<String>) {
        self.commands.push(Command::Launch(name.into()));
    }

    /// Whether a page drawn whole, with a [`Drawing`], suits this reader as
    /// it is held and set. Such a page is set by the panel and not by the
    /// text size, so an owner who reads at a large one, or holds the reader
    /// sideways, is better served by a screen that is laid out.
    #[must_use]
    pub fn draws_pages(&self) -> bool {
        let metrics = self.metrics();
        metrics.height > metrics.width && metrics.text_scale.percent() <= 110
    }

    /// The part of the panel a page drawn whole has: down to the
    /// bar at the foot if there are `places` in one, and from the top edge
    /// unless a bar `stays` there.
    #[must_use]
    pub fn page_room(&self, stays: bool, places: bool) -> kobo_ui::Room {
        let metrics = self.metrics();
        let mut screen = ScreenBuilder::new("page-room").top_bar("Page");
        if places {
            let place = |name: &'static str| (name, name, Glyph::Book);
            screen = screen.nav_bar_marked(0, [place("one"), place("two")]);
        }
        // Where a picture lands is asked of one that fills the panel, not
        // worked out from the bar: only a full screen gives up the last of
        // the gap under its bar, and a drawn page is always full.
        let whole = |n: i32| u32::try_from(n.max(1)).unwrap_or(1);
        let probe = TilePicture::new(
            PictureHandle(0),
            whole(metrics.width),
            whole(metrics.height),
        );
        let layout = screen
            .full_bleed_picture(probe, 500)
            .build()
            .layout_with(&metrics, &kobo_ui::Chrome::measuring(true));
        let top = layout
            .nodes
            .iter()
            .find(|node| matches!(node.kind, kobo_ui::LayoutKind::Picture(_)))
            .filter(|_| stays)
            .map_or(0, |node| node.rect.y);
        let bottom = if places {
            layout.content.y + layout.content.height
        } else {
            metrics.height
        };
        kobo_ui::Room::on(&metrics, whole(bottom - top))
    }

    /// [`Self::launch`], onto one page of the application rather than
    /// wherever it was left. What its pages are called is the application's
    /// to say: it is told in [`KoboApp::on_open_place`].
    ///
    /// # Panics
    ///
    /// In debug builds only, on a page the runtime would not take: it is
    /// lowercase letters, digits and dashes, 32 of them at most. The runtime
    /// drops the whole launch, so the owner is left on a page that says
    /// something is starting and nothing ever does.
    pub fn launch_at(&mut self, name: &str, place: &str) {
        let target = format!("{name}#{place}");
        debug_assert!(
            kobo_protocol::place_in(target.clone()).1.is_some(),
            "the runtime opens nothing for {target}"
        );
        self.launch(target);
    }

    /// # Panics
    ///
    /// In debug builds only, on a screen the wire would refuse or one carrying
    /// a character the installed face cannot draw. Both are defects that are
    /// silent on the panel and obvious here. A reading screen is exempt from
    /// the second: its words are a book's, not the application's, and words
    /// from elsewhere on an ordinary screen go through [`drawable`].
    pub fn set_screen(&mut self, screen: Screen) {
        // A screen the wire refuses is not a rendering problem, it is a dead
        // connection: the runtime's reader stops at the malformed frame and
        // the application then waits forever for events from a socket nobody
        // is reading. On the panel that looks like every tap being ignored.
        // Checked in debug builds only, so an application's own tests fail on
        // the screen that built it rather than a device session doing nothing.
        #[cfg(debug_assertions)]
        {
            let result = kobo_protocol::encode(&kobo_protocol::Frame {
                version: self.protocol_version.unwrap_or(kobo_protocol::VERSION),
                request_id: 1,
                message: kobo_protocol::Message::SetScreen(screen.clone()),
            });
            debug_assert!(
                result.is_ok(),
                "this screen cannot be sent to the runtime: {:?}",
                result.err()
            );
        }
        // The same idea one layer up: a character the installed face has no
        // glyph for is drawn as an empty box, which reads on the panel as a
        // broken renderer rather than as a missing character. Checked against
        // what will actually be drawn, so an application that marks its own
        // state with a symbol fails its own tests instead of shipping.
        //
        // Not on a reading screen. Its words are a book's, and a letter no
        // installed face carries is drawn as the box every reader draws for
        // one. Stopping here was the application closing on Moby-Dick's
        // Etymology page, over a Hebrew word its author put there.
        #[cfg(debug_assertions)]
        if !screen.reading {
            let layout = screen.layout_for(&self.metrics);
            for node in &layout.nodes {
                for line in &node.text_lines {
                    if let Some(character) = kobo_ui::undrawable_in(line, kobo_ui::Face::Text) {
                        panic!(
                            "this screen carries {character:?}, which the installed face cannot draw: {line:?}"
                        );
                    }
                }
            }
        }
        // A text field drawn open on this screen is asked for ahead of it, so
        // the runtime puts its keyboard up without first painting the screen
        // underneath that the keyboard is about to cover.
        if let Some(request) = keyboard::runtime::take_drawn() {
            self.commands.push(Command::Device(request));
        }
        self.commands.push(Command::SetScreen(screen));
    }

    pub fn log(&mut self, level: LogLevel, message: impl Into<String>) {
        self.commands.push(Command::Log {
            level,
            message: message.into(),
        });
    }

    pub fn exit(&mut self) {
        self.commands.push(Command::Exit);
    }

    /// Hands a decoded picture to the runtime and returns the reference to put
    /// on a screen.
    ///
    /// Send a picture once and refer to it afterwards. Screens are re-sent
    /// whole on every change, so a picture that travelled with the screen would
    /// travel again on every tap.
    ///
    /// Fit the picture to the space it will occupy before calling this. The
    /// renderer will shrink an oversized one, but sending pixels that are
    /// immediately averaged away costs the wire, the runtime's cache and the
    /// battery for nothing.
    ///
    /// Returns `None` when the picture is empty, mis-sized, or larger than the
    /// bounded per-picture budget. Large pictures are chunked transparently by
    /// the socket client and become visible only after the final chunk arrives.
    pub fn put_picture(
        &mut self,
        handle: PictureHandle,
        width: u32,
        height: u32,
        grey: Vec<u8>,
    ) -> Option<TilePicture> {
        self.put_picture_with(handle, width, height, PictureFormat::Grey, grey)
    }

    /// [`Self::put_picture`] for a picture in colour: three bytes per pixel,
    /// red, green, blue, row major.
    ///
    /// Only worth sending when the reader can show it. A colour picture costs
    /// three times the wire and the runtime's cache of a grey one, and on a
    /// greyscale panel the runtime draws its luminance, which is exactly what
    /// [`Self::put_picture`] would have sent for a third of the bytes. Ask
    /// with [`Device::read_identity`] and [`DeviceIdentity::colour_panel`]
    /// first; a runtime from before colour pictures existed refuses the frame
    /// and drops the connection, so an application that has not been told the
    /// panel is colour should not send one.
    ///
    /// The byte bound is the same as for grey, so a colour picture may be at
    /// most a third as many pixels: one full Clara panel fits.
    pub fn put_colour_picture(
        &mut self,
        handle: PictureHandle,
        width: u32,
        height: u32,
        rgb: Vec<u8>,
    ) -> Option<TilePicture> {
        self.put_picture_with(handle, width, height, PictureFormat::Rgb, rgb)
    }

    fn put_picture_with(
        &mut self,
        handle: PictureHandle,
        width: u32,
        height: u32,
        format: PictureFormat,
        pixels: Vec<u8>,
    ) -> Option<TilePicture> {
        let expected = format.byte_len(width, height)?;
        if expected == 0 || expected != pixels.len() || expected > MAX_PICTURE_BYTES {
            return None;
        }
        self.commands.push(Command::PutPicture {
            handle,
            width,
            height,
            format,
            pixels,
        });
        Some(TilePicture::new(handle, width, height))
    }

    /// Releases a picture. Every picture is released anyway when the
    /// application exits, so this is for one that outlives its usefulness.
    pub fn drop_picture(&mut self, handle: PictureHandle) {
        self.commands.push(Command::DropPicture(handle));
    }

    /// Hands a bounded embedded font to both local pagination and the runtime.
    ///
    /// Returns the handle only when the bytes are a supported TrueType or
    /// OpenType face. Unsupported WOFF data and malformed fonts leave the
    /// approved system reading face in place.
    pub fn put_font(
        &mut self,
        handle: FontHandle,
        name: impl Into<String>,
        bytes: Vec<u8>,
    ) -> Option<FontHandle> {
        let name = name.into();
        if bytes.is_empty()
            || bytes.len() > MAX_FONT_BYTES
            || name.len() > kobo_protocol::MAX_STRING_LEN
        {
            return None;
        }
        #[cfg(feature = "text")]
        {
            let font = kobo_text::BookFont::from_bytes(&bytes, &name, self.metrics).ok()?;
            kobo_ui::put_book_typesetter(handle, Box::new(font));
        }
        self.commands.push(Command::PutFont {
            handle,
            name,
            bytes,
        });
        Some(handle)
    }

    /// Releases a publisher font locally and in the runtime.
    pub fn drop_font(&mut self, handle: FontHandle) {
        kobo_ui::drop_book_typesetter(handle);
        self.commands.push(Command::DropFont(handle));
    }

    /// Hands work to the runtime so the event loop keeps running.
    ///
    /// Returns `None` once too many tasks are already in flight, rather than
    /// queueing without limit. An application that cannot start more work
    /// should say so on screen; silently accumulating requests is how a device
    /// ends up holding the radio open with nothing to show for it.
    ///
    /// There is no blocking equivalent anywhere in this API. A blocking fetch
    /// would freeze the screen and the back control along with it.
    /// A task that cannot be put on the wire is refused the same way, because
    /// the alternative is worse: the encoder rejects the frame, the transport
    /// call returns the error, and the whole application ends with a protocol
    /// name printed at a terminal nobody on a reader is looking at. A request
    /// too large to send is the application's problem to show, not the
    /// runtime's problem to die of.
    ///
    /// How many may be in flight is [`Self::tasks_at_once`].
    pub fn spawn(&mut self, work: Task) -> Option<TaskId> {
        let is_free = matches!(work, Task::Sleep { .. }) && self.timers.len() < self.offers.timers;
        if !(is_free || self.in_flight < self.offers.tasks) || !self.can_send(&work) {
            return None;
        }
        let work = within(self.offers.answer, work);
        self.next_task = self.next_task.saturating_add(1);
        let task = TaskId(self.next_task);
        if is_free {
            self.timers.insert(task);
        } else {
            self.in_flight += 1;
        }
        self.commands.push(Command::Spawn { task, work });
        Some(task)
    }

    /// Hands work to the runtime, and quietly tries it once more if the first
    /// attempt fails for a reason a second attempt could survive.
    ///
    /// This exists because of what a Kobo's radio does. It powers down when
    /// idle and wakes on demand, so the first request after the reader has
    /// been sitting on a page for a while routinely fails while the interface
    /// is still coming up, and succeeds a couple of seconds later. An
    /// application that reported that first failure would be telling the
    /// reader they are offline at the exact moment they are not.
    ///
    /// The retry is invisible. The second attempt reports back under the
    /// identifier returned here, so an application matches the answer to the
    /// request it made and never learns there were two. What it does learn is
    /// that a failure which reaches [`KoboApp::on_task`] has already been
    /// given its second chance, so it can say so on screen without hedging.
    ///
    /// Only [`TaskError::worth_retrying`] failures are tried again, and only
    /// once. A refused permission or a body too large is not going to change,
    /// and a reader watching a spinner is owed an answer rather than a loop.
    /// `Task::Update` is always sent once, even through this helper: a lost
    /// reply can follow an applied change. Reconcile state before retrying it.
    /// A `Post` that carries a framed request goes by the method in its frame:
    /// only `GET`, `HEAD` and `OPTIONS` are tried again.
    pub fn spawn_retrying(&mut self, work: Task) -> Option<TaskId> {
        if !kobo_policy::tasks::may_repeat(&work) {
            return self.spawn(work);
        }
        let task = self.spawn(work.clone())?;
        self.retrying.push((task, work));
        Some(task)
    }

    /// Abandons a task. The application still receives exactly one
    /// [`KoboApp::on_task`] for it, reporting [`TaskOutcome::Cancelled`].
    pub fn cancel(&mut self, task: TaskId) {
        self.commands.push(Command::Cancel(task));
    }

    /// Records that a task has reported back, freeing one slot.
    pub(crate) fn settle(&mut self, task: TaskId) {
        if !self.timers.remove(&task) {
            self.in_flight = self.in_flight.saturating_sub(1);
        }
    }

    /// The tasks that have not reported back, without the timers that take no
    /// place.
    #[must_use]
    pub const fn tasks_in_flight(&self) -> usize {
        self.in_flight
    }

    /// How many tasks this application may have in flight:
    /// [`MAX_TASKS_IN_FLIGHT`], or more if it said that it
    /// [`has many files to fetch`](KoboApp::fetches_many_files) and the
    /// runtime that started it does more.
    #[must_use]
    pub const fn tasks_at_once(&self) -> usize {
        self.offers.tasks
    }

    /// The longest answer that a [`Task::Fetch`] of this application can
    /// bring. One that asks for more is held to this.
    ///
    /// No more than two answers past [`MAX_TASK_BYTES`] are on their way at
    /// once, so it is quicker to ask for that much first, with
    /// [`LARGE_ANSWER_HEADER`] to be told when there is more, and for the few
    /// files that need it again.
    #[must_use]
    pub const fn longest_answer(&self) -> u32 {
        self.offers.answer
    }

    /// The longest address that a task of this application can go to, in
    /// bytes: [`MAX_URL_LEN`], or more where the runtime that started it takes
    /// more.
    #[must_use]
    pub const fn longest_address(&self) -> usize {
        self.offers.address
    }

    /// Whether the runtime keeps what an application saves under
    /// [`SITE_PREFIX`] sealed and off the
    /// card. It does so for the web browser and for no other application, and
    /// an older one puts it on the card like everything else.
    #[must_use]
    pub const fn keeps_sites_apart(&self) -> bool {
        self.offers.sites
    }

    /// Whether the runtime takes this task at all, now or once there is a
    /// place for it.
    ///
    /// [`Self::spawn`] says no to one that it does not take just as it does
    /// when every place is taken. An application that keeps what found no
    /// place and tries again would try this one for ever, so it asks first.
    #[must_use]
    pub fn can_send(&self, work: &Task) -> bool {
        let fits = |url: &str| url.len() <= self.offers.address;
        work.is_sendable() && work.url().is_none_or(fits)
    }

    /// Hardware operations, expressed as intent rather than device access.
    ///
    /// Every call queues one request. The runtime answers each one exactly
    /// once through [`KoboApp::on_device_result`], including when it refuses.
    pub fn device(&mut self) -> Device<'_> {
        Device { context: self }
    }

    /// Runtime-owned application catalog and package transactions.
    ///
    /// The runtime authorizes these requests by caller identity. A launcher
    /// may enumerate installed applications and the built-in Store may refresh
    /// and change them; ordinary applications receive an explicit refusal.
    /// Full Cobalt platform updates are deliberately absent and remain under
    /// [`Context::device`] for the Settings application.
    pub fn applications(&mut self) -> Applications<'_> {
        Applications { context: self }
    }

    /// The runtime's notices. Only the launcher may use these, and only once
    /// [`KoboApp::on_notices`] has delivered a list, which is the runtime
    /// saying it keeps them; any other application is refused.
    pub fn notices(&mut self) -> Notices<'_> {
        Notices { context: self }
    }

    /// Runtime-owned credentials that this application is allowed to use.
    ///
    /// A submitted value is written by the runtime and cannot be read back by
    /// the application. The runtime authorizes the calling app and exact
    /// secret name before replacing anything.
    pub fn secrets(&mut self) -> AppSecrets<'_> {
        AppSecrets { context: self }
    }

    /// The application's own small state, which survives being closed.
    ///
    /// Every application has one and none has to ask for it, in the same way a
    /// phone does not ask permission to remember which tab you were on. It is
    /// keyed, never pathed, so there is no syntax that can name somewhere else.
    pub fn store(&mut self) -> AppStore<'_> {
        AppStore { context: self }
    }

    /// Adds a wallpaper of this application's to the ones the owner may
    /// choose in Settings, or brings the one it added up to date.
    ///
    /// Nothing of the application runs while the reader sleeps, so what it
    /// writes is every page ahead of time: one for each of the coming days,
    /// or a few undated ones the reader turns through. Cobalt sets the page
    /// for the day it is and changes it each morning, for months without the
    /// application being opened.
    ///
    /// Call it as the application starts and when the pages change. The
    /// owner decides whether it is shown; the application is never told.
    /// The answer comes as any save's does, for [`AppWallpaper::KEY`].
    ///
    /// ```
    /// use kobo_sdk::{AppPage, AppWallpaper, Context};
    ///
    /// fn offer(context: &mut Context) {
    ///     context.offer_wallpaper(&AppWallpaper {
    ///         title: "Word of the day".into(),
    ///         hint: "A new word each day.".into(),
    ///         pages: vec![AppPage {
    ///             date: Some("2026-12-30".into()),
    ///             heading: "Petrichor".into(),
    ///             lines: vec!["The smell of rain on dry ground.".into()],
    ///             credit: "from the Greek for stone".into(),
    ///         }],
    ///     });
    /// }
    /// ```
    pub fn offer_wallpaper(&mut self, wallpaper: &AppWallpaper) {
        self.store().save(AppWallpaper::KEY, wallpaper.encode());
    }

    /// The application's large data: books, covers, anything measured in
    /// megabytes rather than kilobytes.
    ///
    /// Separate from [`Context::store`] because the two fail differently. A
    /// state file is small enough to move in one message and small enough that
    /// losing it costs a reading position; a book is neither. See
    /// [`ShelfUpload`] and [`ShelfDownload`], which own the piecework.
    pub fn shelf(&mut self) -> AppShelf<'_> {
        AppShelf { context: self }
    }

    /// The terminal this application may run a program on.
    ///
    /// Nothing happens until [`AppShell::open`] is called, and nothing happens
    /// at all unless the application declared the `shell` capability. Like the
    /// network and the panel, the dangerous object stays behind the runtime:
    /// an application says what to type, never what to execute.
    pub fn shell(&mut self) -> AppShell<'_> {
        AppShell { context: self }
    }

    #[must_use]
    pub fn commands(&self) -> &[Command] {
        &self.commands
    }

    #[must_use]
    pub fn take_commands(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.commands)
    }
}

/// App-only catalog and installation operations.
#[derive(Debug)]
pub struct Applications<'a> {
    context: &'a mut Context,
}

/// What the launcher can do to the runtime's notices. Each is answered
/// through [`KoboApp::on_device_result`], and a changed list arrives through
/// [`KoboApp::on_notices`].
#[derive(Debug)]
pub struct Notices<'a> {
    context: &'a mut Context,
}

impl Notices<'_> {
    /// The owner has seen the list: nothing in it is new any more.
    pub fn mark_read(&mut self) {
        self.context
            .commands
            .push(Command::Device(DeviceRequest::MarkNoticesRead));
    }

    /// Forget every notice.
    pub fn clear(&mut self) {
        self.context
            .commands
            .push(Command::Device(DeviceRequest::ClearNotices));
    }

    /// Open what notice `id` names, in the application that reads it. The
    /// runtime hands the panel over, so this is the last thing a screen does.
    pub fn open(&mut self, id: u64) {
        self.context
            .commands
            .push(Command::Device(DeviceRequest::OpenNotice { id }));
    }
}

/// Installation of app-scoped runtime credentials.
#[derive(Debug)]
pub struct AppSecrets<'a> {
    context: &'a mut Context,
}

impl AppSecrets<'_> {
    /// Installs or replaces one credential after the owner entered it.
    ///
    /// Completion or refusal is delivered through
    /// [`KoboApp::on_device_result`].
    pub fn set(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.context
            .commands
            .push(Command::Device(DeviceRequest::SetSecret {
                name: name.into(),
                value: kobo_protocol::SecretValue::new(value.into()),
            }));
    }
    /// Ask which of these credentials are installed, before spending any.
    ///
    /// The answer arrives through [`KoboApp::on_device_result`] as
    /// [`kobo_protocol::DeviceResult::Secrets`], carrying the names that
    /// are present and never a value. The runtime authorizes every name
    /// against the calling application's reviewed list.
    pub fn check(&mut self, names: &[&str]) {
        self.context
            .commands
            .push(Command::Device(DeviceRequest::CheckSecrets {
                names: names.iter().map(|name| (*name).to_owned()).collect(),
            }));
    }

    /// Save an account together with its owner-selected HTTPS server.
    /// The runtime restricts use to its approved application and provider.
    pub fn set_server(
        &mut self,
        name: impl Into<String>,
        server: impl Into<String>,
        value: impl Into<String>,
    ) {
        self.context
            .commands
            .push(Command::Device(DeviceRequest::SetServerSecret {
                name: name.into(),
                server: server.into(),
                value: kobo_protocol::SecretValue::new(value.into()),
            }));
    }
}

impl Applications<'_> {
    /// Enumerates app-store packages currently installed on this reader.
    pub fn installed(&mut self) {
        self.request(DeviceRequest::ListInstalledApps);
    }

    /// Reads the last verified catalog without using the network.
    pub fn cached_catalog(&mut self) {
        self.request(DeviceRequest::ReadAppCatalog);
    }

    /// Fetches and verifies the fixed Cobalt app catalog.
    pub fn refresh_catalog(&mut self) {
        self.request(DeviceRequest::RefreshAppCatalog);
    }

    /// Installs or updates one catalog application.
    ///
    /// Returns `false` without queueing when `id` cannot be a stable
    /// application identity.
    pub fn install(&mut self, id: impl Into<String>) -> bool {
        self.with_id(id, |id| DeviceRequest::InstallApp { id })
    }

    /// Asks how much of the application being installed has arrived.
    pub fn progress(&mut self) {
        self.request(DeviceRequest::ReadAppInstall);
    }

    /// Gives up the download of the application being installed.
    pub fn stop_install(&mut self) {
        self.request(DeviceRequest::StopAppInstall);
    }

    /// Removes one app-store application. Application data is retained so a
    /// reinstall can recover it.
    pub fn uninstall(&mut self, id: impl Into<String>) -> bool {
        self.with_id(id, |id| DeviceRequest::UninstallApp { id })
    }

    fn with_id(
        &mut self,
        id: impl Into<String>,
        request: impl FnOnce(String) -> DeviceRequest,
    ) -> bool {
        let id = id.into();
        if !kobo_protocol::valid_app_id(&id) {
            return false;
        }
        self.request(request(id));
        true
    }

    fn request(&mut self, request: DeviceRequest) {
        self.context.commands.push(Command::Device(request));
    }
}

/// An application's own small state.
///
/// Sized for what an application needs in order to open where it closed: a
/// reading position, a list, a preference. Deliberately far too small for
/// content, which is what a task and a real file are for.
#[derive(Debug)]
pub struct AppStore<'a> {
    context: &'a mut Context,
}

impl AppStore<'_> {
    /// Begins a browser-link pairing attempt.
    pub fn begin_link(&mut self) {
        self.context
            .commands
            .push(Command::Device(DeviceRequest::BeginAppLink));
    }

    /// Reads the current browser-link state.
    pub fn read_link(&mut self) {
        self.context
            .commands
            .push(Command::Device(DeviceRequest::ReadAppLink));
    }

    /// Polls for pairing and remote installation progress.
    pub fn poll_link(&mut self) {
        self.context
            .commands
            .push(Command::Device(DeviceRequest::PollAppLink));
    }

    /// Disconnects every paired browser.
    pub fn disconnect_link(&mut self) {
        self.context
            .commands
            .push(Command::Device(DeviceRequest::DisconnectAppLink));
    }

    /// Writes a value, replacing whatever was under that key.
    ///
    /// The write is atomic: a reader sees the previous value or the new one and
    /// never a splice of the two, which matters on a device that loses power
    /// without warning.
    pub fn save(&mut self, key: impl Into<String>, value: impl Into<Vec<u8>>) {
        self.request(StoreRequest::Save {
            key: key.into(),
            value: value.into(),
        });
    }

    /// Reads a value back. A key that was never written is not an error.
    pub fn load(&mut self, key: impl Into<String>) {
        self.request(StoreRequest::Load { key: key.into() });
    }

    /// Writes a value the runtime is free to throw away later.
    ///
    /// For anything that came from somewhere else and can come from there
    /// again: artwork, a rendered thumbnail, a parsed feed. Cache keys are
    /// counted and capped apart from ordinary ones ([`MAX_CACHE_KEYS`] of
    /// them), so caching a shelf of covers can never cost somebody their place
    /// in a book. At its key cap, it makes room by dropping its own oldest
    /// entry. Invalid data, oversized values and storage failures still refuse
    /// the write; availability requires its successful acknowledgement.
    ///
    /// Never for anything that cannot be fetched a second time. It will be
    /// gone, and there will be no warning that it went.
    pub fn cache(&mut self, key: impl AsRef<str>, value: impl Into<Vec<u8>>) {
        self.save(cache_key(key), value);
    }

    /// Reads back something written with [`Self::cache`].
    ///
    /// A miss is [`StoreResult::Loaded`] with no value, exactly as for a key
    /// that was never written -- because after an eviction that is what it is.
    pub fn load_cached(&mut self, key: impl AsRef<str>) {
        self.load(cache_key(key));
    }

    /// Removes a key. Removing one that is not there is a success.
    pub fn forget(&mut self, key: impl Into<String>) {
        self.request(StoreRequest::Forget { key: key.into() });
    }

    /// Lists the keys this application has written.
    pub fn list(&mut self) {
        self.request(StoreRequest::List);
    }

    fn request(&mut self, request: StoreRequest) {
        self.context.commands.push(Command::Store(request));
    }
}

/// The key `cache` and `load_cached` actually use.
///
/// Public because an answer arrives carrying the key it was asked for, and an
/// application matching that answer has to be able to spell the same key.
#[must_use]
pub fn cache_key(key: impl AsRef<str>) -> String {
    format!("{CACHE_PREFIX}{}", key.as_ref())
}

/// An application's large data.
///
/// Everything here is a request answered through [`KoboApp::on_store`], like
/// the ordinary store. The difference is that a blob does not fit in one
/// message, so a write is a sequence and a read is a sequence -- which is what
/// [`ShelfUpload`] and [`ShelfDownload`] exist to stop every application
/// writing for itself.
#[derive(Debug)]
pub struct AppShelf<'a> {
    context: &'a mut Context,
}

impl AppShelf<'_> {
    /// Writes one piece of a blob at `offset`, finishing it when `last`.
    ///
    /// A blob cannot be read until a piece arrives with `last` set. That is
    /// deliberate: a half-downloaded book that opens is worse than no book,
    /// because it reads correctly until it stops mid-sentence and nothing
    /// distinguishes that from a book which was always like that.
    ///
    /// Prefer [`ShelfUpload`] to calling this directly.
    pub fn write(
        &mut self,
        name: impl Into<String>,
        offset: u32,
        bytes: impl Into<Vec<u8>>,
        last: bool,
    ) {
        self.request(StoreRequest::ShelfWrite {
            name: name.into(),
            offset,
            bytes: bytes.into(),
            last,
        });
    }

    /// Reads up to `length` bytes from `offset`. Prefer [`ShelfDownload`].
    pub fn read(&mut self, name: impl Into<String>, offset: u32, length: u32) {
        self.request(StoreRequest::ShelfRead {
            name: name.into(),
            offset,
            length,
        });
    }

    /// Removes a blob, and any half-written copy of it.
    pub fn remove(&mut self, name: impl Into<String>) {
        self.request(StoreRequest::ShelfRemove { name: name.into() });
    }

    /// Lists what this application has stored, with sizes.
    pub fn list(&mut self) {
        self.request(StoreRequest::ShelfList);
    }

    fn request(&mut self, request: StoreRequest) {
        self.context.commands.push(Command::Store(request));
    }
}

/// The most an application may pull back into memory in one download.
///
/// The device has 256 MB of RAM for everything, so a shelf that allows a
/// quarter of a gigabyte on the card must not allow the same figure in a
/// `Vec`. A book that is genuinely larger than this has to be read in pieces
/// by whatever knows how to page it, and this ceiling is where that decision
/// gets forced rather than discovered by an out-of-memory kill.
pub const MAX_SHELF_DOWNLOAD: usize = 32 * 1024 * 1024;

/// How a transfer answered the last result it was shown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShelfProgress {
    /// Not this transfer's answer. Show it to whatever else is waiting.
    Elsewhere,
    /// Still going. `done` of `total` bytes have moved, and the next request
    /// has already been queued.
    Moving { done: u32, total: u32 },
    /// Finished.
    Done,
    /// Refused, and no further request was made.
    Failed(StoreError),
}

/// A clock for a screen that is waiting on something slow.
///
/// # Why an application needs one at all
///
/// Nothing else on this device ticks. The event loop is woken by taps, task
/// results and device answers, so a screen showing "Writing the spoken script"
/// against a request that takes a hundred seconds to send its first byte is
/// not slow to update, it is not updating at all. It is pixel for pixel
/// identical to the same application having crashed, and the only honest
/// difference is that one of them will eventually change.
///
/// So this borrows the one thing the runtime already has that finishes on a
/// schedule: a sleep task. Each nap that ends is a tick, and each tick is
/// re-armed until somebody stops it.
///
/// # What to do with the tick
///
/// Show [`Self::waited`]. Not a made-up percentage that advances on a timer,
/// which is a lie the moment the request finishes early or late, but the plain
/// count of how long this has been going. It is the one number that is always
/// true, and it is enough: a reader who can see the wait growing knows the
/// reader is alive, and a reader who can see it has reached four minutes knows
/// to press Cancel.
///
/// # What it costs
///
/// One partial refresh per tick. Five seconds is the default because it is
/// slow enough that a two minute wait costs two dozen repaints rather than a
/// hundred, and fast enough that the panel is never still for long enough to
/// look dead.
#[derive(Clone, Debug)]
pub struct Heartbeat {
    task: Option<TaskId>,
    seconds: u32,
    waited: u32,
}

/// How often a clock ticks when nobody says otherwise.
pub const DEFAULT_HEARTBEAT_SECONDS: u32 = 5;

/// Where a paginated screen tells the reader which page they are on.
///
/// The default is the foot of the list, which is the strip the layout engine
/// reserves and draws the turns' chevrons in. A screen that has already said
/// it in its top bar wants [`Position::Elsewhere`]: saying it twice is two
/// answers to one question, and paying for the strip anyway costs the list a
/// row.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Position {
    /// In the strip under the list.
    #[default]
    AtTheFoot,
    /// Anywhere but there, so no strip is reserved.
    Elsewhere,
}

/// A banner as the paginators measure it: its level, its words, and whether
/// it carries an action.
///
/// The height of a banner is more than its words. A banner sets a mark ahead
/// of them, so they wrap narrower, and an action from
/// [`ScreenBuilder::banner_action`] goes at the end of the words when they fit
/// beside it and takes a line of its own underneath when they do not.
/// A list paged under the words alone came out a line too long for each, and
/// its last row went under the bar, which is why retries were left off the
/// banners that explain them. Describe the banner the way the screen builds
/// it, and pass the same words.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BannerShape<'a> {
    level: BannerLevel,
    text: &'a str,
    action: bool,
    label: Option<&'a str>,
}

impl<'a> BannerShape<'a> {
    /// A banner of `level` saying `text`, with no action.
    #[must_use]
    pub const fn new(level: BannerLevel, text: &'a str) -> Self {
        Self {
            level,
            text,
            action: false,
            label: None,
        }
    }

    /// The same banner, carrying an action whose label is not known here.
    ///
    /// Measured as if the action had a line of its own under the words, which
    /// is the most room it can take, so a page is never too long. Prefer
    /// [`Self::with_labelled_action`]: whether the action fits at the end of
    /// the words depends on what it says, and without that a page under a
    /// short banner can come out a row short.
    #[must_use]
    pub const fn with_action(mut self) -> Self {
        self.action = true;
        self
    }

    /// The same banner, carrying an action labelled `label`, measured exactly
    /// as it is drawn. Pass the label given to
    /// [`ScreenBuilder::banner_action`].
    #[must_use]
    pub const fn with_labelled_action(mut self, label: &'a str) -> Self {
        self.action = true;
        self.label = Some(label);
        self
    }

    /// The height this banner takes on a page `width` wide.
    fn height(&self, width: i32, metrics: &DisplayMetrics) -> i32 {
        match self.label {
            Some(label) => {
                kobo_ui::banner_height_labelled(self.text, self.level, Some(label), width, metrics)
            }
            None => kobo_ui::banner_height_with(self.text, self.level, self.action, width, metrics),
        }
    }
}

/// Plain words, measured as the `_below_notice` paginators always measured
/// them: an info or attention banner with no action.
impl<'a> From<&'a str> for BannerShape<'a> {
    fn from(text: &'a str) -> Self {
        Self::new(BannerLevel::Info, text)
    }
}

/// Written out rather than derived, because a derived one would tick every
/// zero seconds. That is not a slow clock, it is a spin: the runtime completes
/// the nap immediately, the tick re-arms it, and the application asks for four
/// hundred sleeps in the time one request takes. Every application that holds
/// a clock in a `#[derive(Default)]` state struct gets it this way, so the
/// default has to be the sensible cadence rather than the zero value.
impl Default for Heartbeat {
    fn default() -> Self {
        Self::every(DEFAULT_HEARTBEAT_SECONDS)
    }
}

impl Heartbeat {
    /// A clock that ticks every `seconds`, not yet running.
    #[must_use]
    pub const fn every(seconds: u32) -> Self {
        Self {
            task: None,
            seconds: if seconds == 0 { 1 } else { seconds },
            waited: 0,
        }
    }

    /// Starts ticking from zero. Starting one that is already running does
    /// nothing, so this is safe to call on every stage change.
    pub fn start(&mut self, context: &mut Context) {
        if self.task.is_some() {
            return;
        }
        self.waited = 0;
        self.arm(context);
    }

    /// Stops ticking, and forgets the wait.
    ///
    /// The nap is cancelled rather than left to expire, because a tick that
    /// arrives after the thing it was timing has finished would re-arm itself
    /// against a screen nobody is waiting on.
    pub fn stop(&mut self, context: &mut Context) {
        if let Some(task) = self.task.take() {
            context.cancel(task);
        }
        self.waited = 0;
    }

    /// Whether `task` was this clock's, re-arming it if so.
    ///
    /// Call it first in [`KoboApp::on_task`] and return early when it is
    /// `true`: a tick is not the application's answer and must not be matched
    /// against whatever the application is waiting for.
    pub fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: &TaskOutcome) -> bool {
        if self.task != Some(task) {
            return false;
        }
        self.task = None;
        if matches!(outcome, TaskOutcome::Cancelled) {
            return true;
        }
        self.waited = self.waited.saturating_add(self.seconds);
        self.arm(context);
        true
    }

    /// How long this has been waiting, to the tick.
    #[must_use]
    pub const fn waited(&self) -> Duration {
        Duration::from_secs(self.waited as u64)
    }

    /// Whether the clock is running.
    #[must_use]
    pub const fn is_running(&self) -> bool {
        self.task.is_some()
    }

    /// The wait as words, for the line under an activity label.
    ///
    /// Empty until the first tick, so a screen that has only just appeared
    /// does not flash "0 seconds" at somebody before it has waited for
    /// anything at all.
    #[must_use]
    pub fn waited_words(&self) -> String {
        match self.waited {
            0 => String::new(),
            seconds if seconds < 60 => format!("{seconds} seconds so far"),
            seconds => {
                let (minutes, rest) = (seconds / 60, seconds % 60);
                if rest == 0 {
                    format!("{minutes} min so far")
                } else {
                    format!("{minutes} min {rest} s so far")
                }
            }
        }
    }

    fn arm(&mut self, context: &mut Context) {
        self.task = context.spawn(Task::Sleep {
            seconds: self.seconds.max(1),
        });
    }
}

/// Writes a blob to the shelf in as many pieces as it takes.
///
/// # Why the runtime's answer drives the next request
///
/// Each answer carries how much of the blob exists, and the next piece is cut
/// from there rather than from a cursor kept on this side. Two counters that
/// are supposed to agree eventually do not, and the failure that produces is a
/// book with a gap in the middle -- which opens, reads, and is quietly wrong.
/// One counter cannot disagree with itself.
#[derive(Clone, Debug)]
pub struct ShelfUpload {
    name: String,
    bytes: Vec<u8>,
    sent: u32,
    expected: Option<u32>,
}

impl ShelfUpload {
    #[must_use]
    pub fn new(name: impl Into<String>, bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            name: name.into(),
            bytes: bytes.into(),
            sent: 0,
            expected: None,
        }
    }

    /// Queues the first piece. Beginning at zero also discards anything left
    /// from an earlier attempt that never finished.
    pub fn start(&mut self, context: &mut Context) {
        self.sent = 0;
        self.send(context);
    }

    /// Feeds this transfer one store answer.
    pub fn advance(&mut self, context: &mut Context, result: &StoreResult) -> ShelfProgress {
        match result {
            StoreResult::ShelfWritten { name, size } if *name == self.name => {
                if self.expected.take() != Some(*size) {
                    return ShelfProgress::Failed(StoreError::Missing);
                }
                self.sent = *size;
                if usize::try_from(*size).unwrap_or(usize::MAX) >= self.bytes.len() {
                    ShelfProgress::Done
                } else {
                    self.send(context);
                    ShelfProgress::Moving {
                        done: *size,
                        total: self.total(),
                    }
                }
            }
            StoreResult::Denied(error) => ShelfProgress::Failed(*error),
            _ => ShelfProgress::Elsewhere,
        }
    }

    fn send(&mut self, context: &mut Context) {
        let from = usize::try_from(self.sent)
            .unwrap_or(usize::MAX)
            .min(self.bytes.len());
        let to = from.saturating_add(MAX_SHELF_CHUNK).min(self.bytes.len());
        let piece = self.bytes[from..to].to_vec();
        let last = to == self.bytes.len();
        self.expected = u32::try_from(to).ok();
        context
            .shelf()
            .write(self.name.clone(), self.sent, piece, last);
    }

    fn total(&self) -> u32 {
        u32::try_from(self.bytes.len()).unwrap_or(u32::MAX)
    }

    /// The whole blob this upload was given, for an application that goes on
    /// working with what it has just written.
    #[must_use]
    pub fn take(self) -> Vec<u8> {
        self.bytes
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Reads a blob back from the shelf in as many pieces as it takes.
#[derive(Clone, Debug)]
pub struct ShelfDownload {
    name: String,
    bytes: Vec<u8>,
    limit: usize,
    expected_size: Option<u32>,
}

impl ShelfDownload {
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            bytes: Vec::new(),
            limit: MAX_SHELF_DOWNLOAD,
            expected_size: None,
        }
    }

    /// Stops after `limit` bytes rather than [`MAX_SHELF_DOWNLOAD`].
    #[must_use]
    pub fn at_most(mut self, limit: usize) -> Self {
        self.limit = limit.min(MAX_SHELF_DOWNLOAD);
        self
    }

    /// Queues the first read.
    pub fn start(&mut self, context: &mut Context) {
        self.bytes.clear();
        self.expected_size = None;
        self.request(context);
    }

    /// Feeds this transfer one store answer.
    pub fn advance(&mut self, context: &mut Context, result: &StoreResult) -> ShelfProgress {
        let StoreResult::ShelfRead {
            name,
            offset,
            bytes,
            size,
        } = result
        else {
            return match result {
                StoreResult::Denied(error) => ShelfProgress::Failed(*error),
                _ => ShelfProgress::Elsewhere,
            };
        };
        if *name != self.name {
            return ShelfProgress::Elsewhere;
        }
        // A piece that does not begin where the last one ended would splice
        // the blob together wrongly. Refusing is the only safe answer: the
        // result would be a file that parses and is not the file.
        if usize::try_from(*offset).unwrap_or(usize::MAX) != self.bytes.len() {
            return ShelfProgress::Failed(StoreError::Missing);
        }
        if usize::try_from(*size).unwrap_or(usize::MAX) > self.limit {
            return ShelfProgress::Failed(StoreError::TooFull);
        }
        if self.expected_size.is_some_and(|expected| expected != *size)
            || bytes.len() > MAX_SHELF_CHUNK
            || self
                .bytes
                .len()
                .checked_add(bytes.len())
                .is_none_or(|end| end > usize::try_from(*size).unwrap_or(usize::MAX))
        {
            return ShelfProgress::Failed(StoreError::Missing);
        }
        self.expected_size = Some(*size);
        self.bytes.extend_from_slice(bytes);
        let done = u32::try_from(self.bytes.len()).unwrap_or(u32::MAX);
        if done >= *size {
            return ShelfProgress::Done;
        }
        // An empty piece before the end would otherwise ask again forever.
        if bytes.is_empty() {
            return ShelfProgress::Failed(StoreError::Missing);
        }
        self.request(context);
        ShelfProgress::Moving { done, total: *size }
    }

    fn request(&mut self, context: &mut Context) {
        let offset = u32::try_from(self.bytes.len()).unwrap_or(u32::MAX);
        let length = u32::try_from(MAX_SHELF_CHUNK).unwrap_or(u32::MAX);
        context.shelf().read(self.name.clone(), offset, length);
    }

    /// What has arrived so far, which is the whole blob once
    /// [`ShelfProgress::Done`] has been returned.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    #[must_use]
    pub fn take(self) -> Vec<u8> {
        self.bytes
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// The application's terminal.
///
/// Every method here is a request, answered through
/// [`KoboApp::on_shell_event`]. There is no return value to check because
/// there is nothing to check yet: the runtime may refuse, the program may fail
/// to start, and either way the answer arrives as an event like any other.
#[derive(Debug)]
pub struct AppShell<'a> {
    context: &'a mut Context,
}

impl AppShell<'_> {
    /// Starts a program on a terminal of exactly this grid.
    ///
    /// Ask [`terminal_grid_for`] what the grid is rather than choosing one.
    /// A program told a width the panel does not have wraps its lines in a
    /// different place from where the reader sees them wrap, which makes every
    /// full-screen program unusable.
    pub fn open(&mut self, columns: u16, rows: u16) {
        self.request(ShellRequest::Open { columns, rows });
    }

    /// Sends keystrokes, already encoded as the bytes a terminal expects.
    pub fn input(&mut self, bytes: impl Into<Vec<u8>>) {
        self.request(ShellRequest::Input(bytes.into()));
    }

    /// Tells the program the grid changed.
    pub fn resize(&mut self, columns: u16, rows: u16) {
        self.request(ShellRequest::Resize { columns, rows });
    }

    /// Ends the program.
    pub fn close(&mut self) {
        self.request(ShellRequest::Close);
    }

    fn request(&mut self, request: ShellRequest) {
        self.context.commands.push(Command::Shell(request));
    }
}

/// Capability-gated hardware operations.
///
/// An application never opens a device node, chooses a waveform, writes a sysfs
/// file, or talks to a radio. It states what it wants; the runtime decides.
/// Durations are advisory upper bounds and are clamped by system policy, so a
/// grant may be shorter than the request.
#[derive(Debug)]
pub struct Device<'a> {
    context: &'a mut Context,
}

impl Device<'_> {
    /// Asks for the battery percentage and charging state.
    pub fn read_battery(&mut self) {
        self.request(DeviceRequest::ReadBattery);
    }

    /// Asks for everything the gauge publishes: health, wear, temperature,
    /// voltage, current and time remaining.
    ///
    /// Ask this when a reader has opened a screen about the battery and is
    /// looking at it. Every field comes back optional, because these are a
    /// vendor driver's choice rather than a kernel guarantee, so show what
    /// arrives rather than reserving space for what might.
    pub fn read_battery_detail(&mut self) {
        self.request(DeviceRequest::ReadBatteryDetail);
    }

    /// Asks what this runtime is and what it is running on.
    ///
    /// The answer arrives as [`DeviceResult::Identity`] and carries the
    /// matched profile, model, firmware, kernel, panel size and runtime
    /// version. Ask this when a reader opens a screen that shows them, such
    /// as an about page whose photograph serves as evidence that a build ran
    /// on real hardware.
    pub fn read_identity(&mut self) {
        self.request(DeviceRequest::ReadIdentity);
    }

    /// Lists documents already on the card and in the stock Kobo library.
    pub fn list_library(&mut self) {
        self.request(DeviceRequest::ListLibrary);
    }

    /// Reads one listed document by the identifier the listing returned.
    pub fn read_library(&mut self, id: impl Into<String>) {
        self.request(DeviceRequest::ReadLibrary { id: id.into() });
    }

    /// Reads part of one listed document: at most `length` bytes of it from
    /// `offset`, answered with [`DeviceResult::LibraryRange`].
    ///
    /// This is how a document too large for [`Device::read_library`] is had:
    /// ask from the start, keep what arrives, and ask again from where it
    /// ended until the pieces add up to the `size` each answer states. Every
    /// answer also carries a `stamp`. One whose `size` or `stamp` differs
    /// from the first answer's means the file was replaced part-way through,
    /// and the pieces already in hand are not pieces of it.
    ///
    /// `length` is held to between one byte and [`MAX_LIBRARY_RANGE_BYTES`],
    /// because a request outside that cannot be sent at all.
    ///
    /// A runtime released before this request cannot read it, and ends the
    /// session of an application that sends it. So ask
    /// [`Device::read_identity`] first, and send this only when the
    /// `runtime_version` that comes back is the release the application
    /// shipped with.
    pub fn read_library_range(&mut self, id: impl Into<String>, offset: u32, length: u32) {
        let most = u32::try_from(MAX_LIBRARY_RANGE_BYTES).unwrap_or(u32::MAX);
        self.request(DeviceRequest::ReadLibraryRange {
            id: id.into(),
            offset,
            length: length.clamp(1, most),
        });
    }

    /// Deletes one book or article, by the identifier a listing returned.
    ///
    /// Only Books may ask, and only for a file its owner put on the reader's
    /// storage or its memory card. A book bought from Kobo, one another
    /// application keeps and one a computer syncs belong to something that
    /// would miss them or bring them back, and are answered
    /// `Failed(NotFound)`, as is everything but an article by a runtime from
    /// before books could be deleted. Ask the owner first: there is no undo.
    pub fn remove_document(&mut self, id: impl Into<String>) {
        self.request(DeviceRequest::RemoveDocument { id: id.into() });
    }

    /// Asks where the magnet is now.
    ///
    /// Changes arrive on their own through [`KoboApp::on_cover_change`]. This
    /// is for the screen that has just opened and has no state to change from.
    pub fn read_cover(&mut self) {
        self.request(DeviceRequest::ReadCover);
    }

    /// Asks to keep Wi-Fi associated for at most `duration`.
    ///
    /// Use this for a dashboard that must stay reachable. It is the most
    /// expensive thing an application can ask for, so expect a shorter grant
    /// than requested and a refusal on a low battery.
    pub fn hold_wifi(&mut self, duration: Duration) {
        self.request(DeviceRequest::HoldWifi {
            seconds: whole_seconds(duration),
        });
    }

    /// Releases a Wi-Fi hold before it expires.
    pub fn release_wifi(&mut self) {
        self.request(DeviceRequest::ReleaseWifi);
    }

    /// Asks to stay out of suspend for at most `duration`.
    ///
    /// The owner is asked the first time, and a yes is kept for the times
    /// after it, until they take it back in Settings or remove the
    /// application. A no lasts only until the application closes.
    ///
    /// A granted hold does not outlast the battery. Below the low battery
    /// floor and not charging it stops counting, and the next ask is answered
    /// [`DenyReason::WithheldForBattery`]. On a charger, or a few points back
    /// above the floor, the next ask is granted again without the owner being
    /// asked twice. Ask again with each use, as a frame does with every
    /// photo, to learn which.
    pub fn keep_awake(&mut self, duration: Duration) {
        self.request(DeviceRequest::KeepAwake {
            seconds: whole_seconds(duration),
        });
    }

    /// Releases a wake hold before it expires.
    pub fn allow_sleep(&mut self) {
        self.request(DeviceRequest::AllowSleep);
    }

    /// Asks to be woken after `delay` to refresh content.
    ///
    /// The runtime coalesces wakes across applications and enforces a minimum
    /// interval, so the granted delay is often longer than requested.
    pub fn schedule_wake(&mut self, delay: Duration) {
        self.request(DeviceRequest::ScheduleWake {
            seconds: whole_seconds(delay),
        });
    }

    /// Cancels a pending scheduled wake.
    pub fn cancel_wake(&mut self) {
        self.request(DeviceRequest::CancelWake);
    }

    /// Sets the front light, as a percentage of its range.
    pub fn set_frontlight(&mut self, percent: u8) {
        self.request(DeviceRequest::SetFrontlight {
            percent: percent.min(100),
        });
    }

    /// Asks for the current front light percentage.
    pub fn read_frontlight(&mut self) {
        self.request(DeviceRequest::ReadFrontlight);
    }

    /// Sets the warmth of the front light, where 0 is the coolest light the
    /// reader makes and 100 the warmest.
    ///
    /// The lamp has few settings, eleven on every reader known, so the
    /// runtime takes the one nearest `percent` and the reply says where that
    /// is: [`DeviceResult::Warmth`], with the percentage the lamp is now at
    /// and how many settings it has. To move one setting at a time, work the
    /// next percentage out from that count and not from a fixed step.
    ///
    /// A reader whose warmth this runtime cannot set answers
    /// [`DeviceResult::Denied`] with [`DenyReason::Unsupported`], whether or
    /// not its brightness can be set. Draw no control for it.
    ///
    /// Asked for under `frontlight-control`, as the brightness is, and like
    /// the brightness it lasts for the session: the runtime puts the light
    /// back as it found it when the session ends. A warmth set here is kept
    /// through later brightness changes, including to 100, which otherwise
    /// moves the balance between the lamps to light them all.
    ///
    /// Behind the `runtime-settings` switch for now. The request travels on
    /// a tag that runtimes released before it cannot read, and such a
    /// runtime ends the session of an application that sends one, so it is
    /// offered only to the settings application that ships with the runtime.
    #[cfg(feature = "runtime-settings")]
    pub fn set_warmth(&mut self, percent: u8) {
        self.request(DeviceRequest::SetWarmth {
            percent: percent.min(100),
        });
    }

    /// Asks where the warmth of the front light stands. The reply is
    /// [`DeviceResult::Warmth`], or a refusal as [`Self::set_warmth`]
    /// describes.
    ///
    /// Behind the `runtime-settings` switch, for the same reason.
    #[cfg(feature = "runtime-settings")]
    pub fn read_warmth(&mut self) {
        self.request(DeviceRequest::ReadWarmth);
    }

    /// Asks whether Bluetooth is available and powered, including remembered
    /// devices when the backend can enumerate them without scanning.
    pub fn read_bluetooth(&mut self) {
        self.request(DeviceRequest::ReadBluetooth);
    }

    /// Powers Bluetooth on or off.
    pub fn set_bluetooth(&mut self, enabled: bool) {
        self.request(DeviceRequest::SetBluetooth { enabled });
    }

    /// Starts a bounded discovery and returns the resulting device list.
    pub fn scan_bluetooth(&mut self) {
        self.request(DeviceRequest::ScanBluetooth);
    }

    /// Pairs with `address`. Returns `false` without queueing when the address
    /// is not a canonical six-byte Bluetooth address.
    pub fn pair_bluetooth(&mut self, address: impl Into<String>) -> bool {
        self.bluetooth_address(address, |address| DeviceRequest::PairBluetooth { address })
    }

    /// Connects a Bluetooth device.
    pub fn connect_bluetooth(&mut self, address: impl Into<String>) -> bool {
        self.bluetooth_address(address, |address| DeviceRequest::ConnectBluetooth {
            address,
        })
    }

    /// Disconnects a Bluetooth device without forgetting the pairing.
    pub fn disconnect_bluetooth(&mut self, address: impl Into<String>) -> bool {
        self.bluetooth_address(address, |address| DeviceRequest::DisconnectBluetooth {
            address,
        })
    }

    /// Removes a remembered Bluetooth pairing.
    pub fn forget_bluetooth(&mut self, address: impl Into<String>) -> bool {
        self.bluetooth_address(address, |address| DeviceRequest::ForgetBluetooth {
            address,
        })
    }

    /// Asks for Wi-Fi power and association state.
    pub fn read_wifi(&mut self) {
        self.request(DeviceRequest::ReadWifi);
    }

    /// Powers the Wi-Fi interface on or off.
    pub fn set_wifi(&mut self, enabled: bool) {
        self.request(DeviceRequest::SetWifi { enabled });
    }

    /// Scans for nearby Wi-Fi networks.
    pub fn scan_wifi(&mut self) {
        self.request(DeviceRequest::ScanWifi);
    }

    /// Joins a Wi-Fi network. Pass an empty password for an open network.
    /// Returns `false` without queueing malformed credentials.
    pub fn join_wifi(&mut self, ssid: impl Into<String>, password: impl Into<String>) -> bool {
        let ssid = ssid.into();
        let password = password.into();
        if ssid.is_empty()
            || ssid.len() > 32
            || !(password.is_empty() || (8..=63).contains(&password.len()))
        {
            return false;
        }
        self.request(DeviceRequest::JoinWifi { ssid, password });
        true
    }

    /// Leaves the current network without powering Wi-Fi off.
    pub fn disconnect_wifi(&mut self) {
        self.request(DeviceRequest::DisconnectWifi);
    }

    /// Reads the active audio transport state and position.
    pub fn read_audio(&mut self) {
        self.request(DeviceRequest::ReadAudio);
    }

    /// Prepares an audio source without starting playback.
    pub fn load_audio(&mut self, source: AudioSource) {
        self.request(DeviceRequest::LoadAudio { source });
    }

    /// Prepares a file in this application's shelf.
    ///
    /// Returns `false` without queueing when `name` is not a valid shelf key.
    pub fn load_shelf_audio(&mut self, name: impl Into<String>) -> bool {
        let name = name.into();
        if !kobo_protocol::is_valid_key(&name) {
            return false;
        }
        self.load_audio(AudioSource::Shelf(name));
        true
    }

    /// Prepares an unauthenticated HTTPS audio stream.
    ///
    /// Returns `false` without queueing for a malformed or oversized URL.
    pub fn load_audio_stream(&mut self, url: impl Into<String>) -> bool {
        let url = url.into();
        if !url.starts_with("https://") || url.len() > MAX_URL_LEN {
            return false;
        }
        self.load_audio(AudioSource::Stream(url));
        true
    }

    /// Lists the audiobooks on the reader, answered with
    /// [`DeviceResult::AudioLibrary`]: every file the runtime can play, and
    /// every folder of files that reads as one book.
    pub fn list_audio(&mut self) {
        self.request(DeviceRequest::ListAudio);
    }

    /// Prepares an audiobook from the listing, by the identifier it gave.
    pub fn load_library_audio(&mut self, id: impl Into<String>) {
        self.load_audio(AudioSource::Library(id.into()));
    }

    /// Asks what the prepared source says about itself, answered with
    /// [`DeviceResult::AudioDetail`] once a load has finished.
    pub fn read_audio_detail(&mut self) {
        self.request(DeviceRequest::ReadAudioDetail);
    }

    /// Plays the prepared source at `percent` of its own speed, pitch
    /// unchanged. The runtime clamps to what sounds acceptable, between half
    /// and three times.
    pub fn set_audio_speed(&mut self, percent: u16) {
        self.request(DeviceRequest::SetAudioSpeed { percent });
    }

    /// Starts or resumes the prepared audio source.
    pub fn play_audio(&mut self) {
        self.request(DeviceRequest::PlayAudio);
    }

    /// Pauses playback at the current position.
    pub fn pause_audio(&mut self) {
        self.request(DeviceRequest::PauseAudio);
    }

    /// Seeks to an absolute position from the start of the source.
    pub fn seek_audio(&mut self, position: Duration) {
        let millis = position.as_millis();
        self.request(DeviceRequest::SeekAudio {
            position_ms: u32::try_from(millis).unwrap_or(u32::MAX),
        });
    }

    /// Stops playback and returns the prepared source to its beginning.
    pub fn stop_audio(&mut self) {
        self.request(DeviceRequest::StopAudio);
    }

    /// Sets software playback volume, clamped to 0–100 percent.
    pub fn set_audio_volume(&mut self, percent: u8) {
        self.request(DeviceRequest::SetAudioVolume {
            percent: percent.min(100),
        });
    }

    /// Looks up one word using runtime-installed dictionaries without opening
    /// the radio. The answer arrives through `on_device_result` as
    /// `DeviceResult::Dictionary`, including an explicit empty result.
    pub fn lookup_word(
        &mut self,
        word: impl Into<String>,
        language: Option<impl Into<String>>,
    ) -> bool {
        let word = word.into();
        let language = language.map(Into::into);
        if word.trim().is_empty()
            || word.len() > MAX_LOOKUP_WORD_BYTES
            || language.as_deref().is_some_and(|language| {
                language.is_empty()
                    || language.len() > 16
                    || !language
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            })
        {
            return false;
        }
        self.request(DeviceRequest::LookupWord { word, language });
        true
    }

    /// Replaces the installed Cobalt with a published release archive.
    ///
    /// The runtime downloads `url`, refuses the bytes unless their SHA-256
    /// digest is exactly `sha256`, and swaps the new install into place while
    /// keeping the old one beside it. The reply is [`DeviceResult::Done`] or
    /// a [`DeviceResult::Failed`] naming what went wrong.
    ///
    /// Returns `false` without queueing for a malformed URL or a string that
    /// is not a sixty-four character lowercase hex digest.
    pub fn update(&mut self, url: impl Into<String>, sha256: impl Into<String>) -> bool {
        let url = url.into();
        let sha256 = sha256.into();
        if !url.starts_with("https://") || url.len() > MAX_URL_LEN {
            return false;
        }
        if sha256.len() != 64
            || !sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return false;
        }
        self.request(DeviceRequest::Update { url, sha256 });
        true
    }

    /// Asks which automatic updates the runtime performs on its own. The
    /// reply is [`DeviceResult::AutoUpdate`] with one switch for the platform
    /// and one for installed applications.
    ///
    /// Behind the `runtime-settings` switch, because the runtime answers this
    /// only for the settings application it ships with. See that feature in
    /// this crate's manifest for why it is not offered to everyone.
    #[cfg(feature = "runtime-settings")]
    pub fn read_auto_update(&mut self) {
        self.request(DeviceRequest::ReadAutoUpdate);
    }

    /// Chooses which automatic updates the runtime performs on its own. Both
    /// switches are stated together so two screens cannot interleave writes
    /// and leave a mixture neither of them chose. The reply restates what was
    /// recorded, as [`DeviceResult::AutoUpdate`].
    ///
    /// Behind the `runtime-settings` switch, for the same reason as
    /// [`Self::read_auto_update`].
    #[cfg(feature = "runtime-settings")]
    pub fn set_auto_update(&mut self, cobalt: bool, apps: bool) {
        self.request(DeviceRequest::SetAutoUpdate { cobalt, apps });
    }

    /// Asks which stable or beta release channel the runtime follows. The
    /// reply is [`DeviceResult::UpdateChannel`].
    #[cfg(feature = "runtime-settings")]
    pub fn read_update_channel(&mut self) {
        self.request(DeviceRequest::ReadUpdateChannel);
    }

    /// Atomically selects the stable or beta release channel used for both
    /// platform and Store app updates.
    #[cfg(feature = "runtime-settings")]
    pub fn set_update_channel(&mut self, channel: UpdateChannel) {
        self.request(DeviceRequest::SetUpdateChannel { channel });
    }

    /// Ends the whole Cobalt session and hands the reader back to Kobo, as
    /// closing the launcher does. [`Context::exit`] only closes the calling
    /// application, which lands the owner on the Apps tab; under a staged
    /// update they have to leave Cobalt for it to take over, so the button
    /// that says so has to actually leave.
    ///
    /// The runtime ends the session instead of replying. A reply means the
    /// host refused or has no Kobo reader to go back to, and the caller is
    /// expected to fall back to closing itself.
    ///
    /// Behind the `runtime-settings` switch, for the same reason as
    /// [`Self::read_auto_update`].
    #[cfg(feature = "runtime-settings")]
    pub fn return_to_reader(&mut self) {
        self.request(DeviceRequest::ReturnToReader);
    }

    /// Asks which time zone the owner picked. The reply is
    /// [`DeviceResult::TimeZone`].
    #[cfg(feature = "runtime-settings")]
    pub fn read_time_zone(&mut self) {
        self.request(DeviceRequest::ReadTimeZone);
    }

    /// Keeps `zone`, a standard zone name such as `Asia/Kolkata`, as the
    /// reader's time zone. The reply is [`DeviceResult::TimeZone`], or a
    /// failure for a zone the runtime does not know.
    #[cfg(feature = "runtime-settings")]
    pub fn set_time_zone(&mut self, zone: impl Into<String>) {
        self.request(DeviceRequest::SetTimeZone { zone: zone.into() });
    }

    fn bluetooth_address(
        &mut self,
        address: impl Into<String>,
        request: impl FnOnce(String) -> DeviceRequest,
    ) -> bool {
        let address = address.into();
        if !is_bluetooth_address(&address) {
            return false;
        }
        self.request(request(address));
        true
    }

    fn request(&mut self, request: DeviceRequest) {
        self.context.commands.push(Command::Device(request));
    }
}

fn is_bluetooth_address(address: &str) -> bool {
    let mut parts = address.split(':');
    let valid = (&mut parts)
        .take(6)
        .all(|part| part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_hexdigit()));
    valid && parts.next().is_none() && address.matches(':').count() == 5
}

/// Converts a duration to whole seconds without overflowing or rounding to zero.
fn whole_seconds(duration: Duration) -> u32 {
    let seconds = duration.as_secs();
    if seconds == 0 && duration.subsec_nanos() > 0 {
        return 1;
    }
    u32::try_from(seconds).unwrap_or(u32::MAX)
}

/// Application lifecycle driven by the embedding platform.
pub trait KoboApp {
    /// The wire format for this session. An app that must also run on
    /// older readers can choose an earlier protocol if it uses only
    /// commands and screen features available at that version.
    #[must_use]
    fn protocol_version() -> u8
    where
        Self: Sized,
    {
        kobo_protocol::VERSION
    }

    fn on_start(&mut self, context: &mut Context);
    fn on_action(&mut self, context: &mut Context, action: ActionId);

    /// Like [`Self::on_action`], with the same immediate screen delivery and
    /// restrictions as [`Self::on_device_result_with_progress`].
    fn on_action_with_progress(
        &mut self,
        context: &mut Context,
        action: ActionId,
        _progress: &mut dyn FnMut(Screen),
    ) {
        self.on_action(context, action);
    }

    /// The application's colour, for readers whose panel can show one.
    ///
    /// Given, as each screen is sent, to every screen that has not chosen for
    /// itself with [`ScreenBuilder::accent`] or
    /// [`ScreenBuilder::without_accent`], so an application that is orange
    /// says so once, here, and every one of its screens agrees. The default
    /// is none: the bar stays paper and the controls take the platform's own
    /// colour, which is what most applications should want. A greyscale
    /// reader draws the same screen whatever this answers.
    fn accent(&self) -> Option<Accent> {
        None
    }

    /// Whether this application fetches many files at once, as a web page
    /// asks for.
    ///
    /// One that does may have as many tasks in flight as the runtime offers,
    /// with four timers beside them, and answers longer than
    /// [`MAX_TASK_BYTES`]. It learns how many and how long from
    /// [`Context::tasks_at_once`] and [`Context::longest_answer`], and has to
    /// work with four of 4 MB as well: a reader that has not been updated does
    /// no more. Asked once, when the application starts.
    fn fetches_many_files(&self) -> bool {
        false
    }

    /// Receives a held word in stable application text coordinates. A tap
    /// on a tinted highlight on a sweep-enabled page also picks out a word.
    /// Applications that have not opted into selection retain the historical
    /// hold action behavior.
    fn on_text_hold(&mut self, context: &mut Context, action: ActionId, _hit: TextHit) {
        self.on_action(context, action);
    }

    /// Receives the run of words a held finger was drawn across, on a screen
    /// that asked for sweeps with [`ScreenBuilder::sweep`].
    ///
    /// The runtime has already washed those words and leaves them washed
    /// until this application draws again, so an application that keeps the
    /// run as a highlight draws the same page and one that does not draws it
    /// clean. Does nothing by default, and unlike a held word does not fall
    /// back to the hold's action: a run of words is not a request for the
    /// screen a hold on empty paper opens.
    fn on_text_sweep(&mut self, _context: &mut Context, _action: ActionId, _sweep: TextSweep) {}

    /// A public snapshot offered for pinning on Home. Called on leaving
    /// the app for preview, discovery or while pinned. Return None while loading. Never include credentials or private
    /// text. The SDK saves changed values only and consumes their replies.
    /// A tap opens this app at the place set by `HomeDisplay::at`, or
    /// "home-display" when the snapshot has no specific destination.
    fn home_display(&self) -> Option<HomeDisplay> {
        None
    }

    fn on_resume(&mut self, _context: &mut Context) {}

    /// Save work before sleep. The SDK waits for the resulting acknowledgements.
    fn on_suspend(&mut self, context: &mut Context) {
        self.on_background(context);
    }

    /// Return false while edits cannot be safely left on durable storage.
    /// Override this for app-owned drafts or unresolved save failures.
    fn can_suspend(&self) -> bool {
        true
    }

    fn on_scheduled_wake(&mut self, _context: &mut Context) {}

    fn on_exit(&mut self, _context: &mut Context) {}

    /// Receives the runtime's answer to exactly one earlier device request.
    ///
    /// Every request produces exactly one call, so an application never has to
    /// guess whether something was honoured.
    fn on_device_result(
        &mut self,
        _context: &mut Context,
        _request: DeviceRequest,
        _result: DeviceResult,
    ) {
    }

    /// Like [`Self::on_device_result`], with a way to show intermediate
    /// progress during long synchronous work. These screens must only use
    /// pictures already delivered to the runtime. Actions and the commands
    /// queued on the context still wait for the callback to return.
    fn on_device_result_with_progress(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
        _progress: &mut dyn FnMut(Screen),
    ) {
        self.on_device_result(context, request, result);
    }

    /// A magnet arrived at, or left, the reader's hall sensor.
    ///
    /// The sensor is behind one edge of the bezel and is what a sleep cover
    /// closes against, but it cannot tell a cover from any other magnet, so
    /// this reports what was measured rather than what it might mean.
    ///
    /// Only changes arrive, and only real ones: the sensor bounces while a
    /// magnet is moved slowly past it, and the runtime settles that before
    /// telling anyone. Ask [`Device::read_cover`] for the state to start from.
    fn on_cover_change(&mut self, _context: &mut Context, _magnet_present: bool) {}

    /// Receives a physical page-turn key press, already resolved to intent.
    ///
    /// A finger drawn across a screen that declares no page turns arrives here
    /// too: up or left is forward, down or right is back. A screen that does
    /// declare them hears the declared action instead, from either.
    ///
    /// The runtime owns the raw keycodes and knows how the reader is held;
    /// an application only hears which way the reader wants to go. Doing
    /// nothing here is the default and is honest: there is no runtime
    /// fallback for an application that ignores its buttons.
    fn on_page_turn(&mut self, _context: &mut Context, _forward: bool) {}

    /// Receives one key pressed on a keyboard connected to the reader.
    ///
    /// Only an application that asked with [`Context::listen_for_keys`] is
    /// sent any. The runtime owns the raw codes and the layout, so a
    /// character arrives as the character, with shift already applied;
    /// [`KeyPress::typed`] is that character for a press that types one and
    /// nothing for a named key or a shortcut.
    fn on_key(&mut self, _context: &mut Context, _press: KeyPress) {}

    /// Receives how the reader is being held: upright, on its side, or
    /// `None` when the reader has not been able to say.
    ///
    /// Only an application that asked with [`Context::watch_orientation`]
    /// is told. Lying flat is not a way up and is never reported, so a
    /// reader put down on a table stays as it was.
    fn on_held(&mut self, _context: &mut Context, _orientation: Option<Orientation>) {}

    /// Receives the runtime's notices, newest first: when the application
    /// starts and whenever they change. Sent only to the launcher.
    fn on_notices(&mut self, _context: &mut Context, _notices: NoticeList) {}

    /// The runtime asks this application to open one library document, by
    /// the identifier [`Device::list_library`] gives it: the owner tapped a
    /// notice announcing it. Sent only to Books.
    fn on_open_document(&mut self, _context: &mut Context, _id: String) {}

    /// Another application opened this one onto the page it calls `place`,
    /// with [`Context::launch_at`]. Delivered on cold and warm launches
    /// alike. One this application has no page for is left alone.
    fn on_open_place(&mut self, _context: &mut Context, _place: &str) {}

    /// Somebody tapped a link this application opens: any address, for the
    /// browser, and for others one matching what `opens_links` in their
    /// `cobalt-app.json` declares. Delivered on cold and warm launches alike,
    /// so it can arrive before anything asked for in [`KoboApp::on_start`].
    ///
    /// The address was written by whoever made the page. Check its host and
    /// shape here as well, show what it names, and leave anything that saves,
    /// sends or deletes to a tap of its own.
    fn on_open_url(&mut self, _context: &mut Context, _url: &str) {}

    /// Receives the outcome of exactly one earlier [`Context::spawn`].
    ///
    /// Like device results, a task always reports back, including when it fails
    /// or is cancelled, so an application never has to time out its own work.
    fn on_task(&mut self, _context: &mut Context, _task: TaskId, _outcome: TaskOutcome) {}

    /// Receives what becomes of a connection that was opened with
    /// [`Context::open_socket`]: the server's answer, every message in the
    /// order it was sent, how much of what was said has left, and the end.
    ///
    /// The next messages are asked for when this has returned, so an
    /// application that takes its time makes the server wait and not the
    /// reader's memory grow.
    fn on_socket(&mut self, _context: &mut Context, _socket: SocketId, _news: SocketNews) {}

    /// The reader left this application for another one.
    ///
    /// Nothing is stopped: work in flight keeps running and answers keep
    /// arriving. What changes is that nothing drawn from here will be seen
    /// until [`KoboApp::on_foreground`], so this is the moment to write
    /// anything that would be missed if the device never came back.
    fn on_background(&mut self, _context: &mut Context) {}

    /// The reader came back.
    ///
    /// The panel still holds whatever was last drawn from this application, so
    /// there is no blank to cover, but anything that changed while it was away
    /// has to be drawn now.
    fn on_foreground(&mut self, _context: &mut Context) {}

    /// Receives the runtime's answer to exactly one earlier store request.
    ///
    /// Like device results, every request reports back, so an application never
    /// has to guess whether its state was written.
    fn on_store(&mut self, _context: &mut Context, _result: StoreResult) {}

    /// Receives a record load together with its requested key, including a
    /// keyless refusal. This distinguishes a failed library read from another
    /// pending record's failure without treating either as an empty library.
    /// Existing applications receive `on_store` by default.
    fn on_load(&mut self, context: &mut Context, _key: &str, result: StoreResult) {
        self.on_store(context, result);
    }

    /// Receives the answer to a record save together with its requested key.
    /// Store replies arrive in request order, including failures that carry no
    /// key on the wire. Override this to acknowledge a particular draft without
    /// attributing another record or shelf's failure to it. Existing apps keep
    /// receiving these answers through `on_store` by default.
    fn on_save(&mut self, context: &mut Context, _key: &str, result: StoreResult) {
        self.on_store(context, result);
    }

    /// Receives a named shelf read/write/remove response, including keyless
    /// refusals. Route this name to the matching transfer; unrelated state
    /// writes cannot fail it. Existing apps still receive `on_store` by default.
    fn on_shelf(&mut self, context: &mut Context, _name: &str, result: StoreResult) {
        self.on_store(context, result);
    }

    /// Receives everything a terminal has to say: that it opened, what the
    /// program printed, that it finished, or that the request was refused.
    fn on_shell_event(&mut self, _context: &mut Context, _event: ShellEvent) {}
}

/// The longest a lifecycle callback may run before the runtime intervenes.
///
/// This exists because an application that blocks in a callback would otherwise
/// hold the only thread that can repaint the screen, read a touch, or honour a
/// request to leave. That is a safety problem rather than a style one: the
/// reader's only remaining option would be a hard power cycle.
pub const CALLBACK_DEADLINE: Duration = Duration::from_millis(250);

/// What of the runtime's offers is this application's. A longer address costs
/// it nothing, and the rest it gets when it asks for it.
fn offers_for(app: &impl KoboApp, all: Offers) -> Offers {
    if app.fetches_many_files() {
        all
    } else {
        Offers {
            address: all.address,
            sites: all.sites,
            sockets: all.sockets,
            body: all.body,
            sign_in: all.sign_in,
            ..Offers::default()
        }
    }
}

/// A fetch, or a request written out in full, that asks for no more than the
/// runtime brings, and that says so
/// when it can take a long answer: one that did not would be sent none.
fn within(longest: u32, mut work: Task) -> Task {
    let may_be_long = match &work {
        Task::Fetch { .. } => true,
        Task::Post { headers, .. } => kobo_protocol::is_exchange(headers),
        _ => false,
    };
    if let Task::Fetch {
        max_bytes, headers, ..
    }
    | Task::Post {
        max_bytes, headers, ..
    } = &mut work
    {
        if !may_be_long {
            return work;
        }
        *max_bytes = (*max_bytes).min(longest);
        let says_so = headers
            .iter()
            .any(|header| header.name.eq_ignore_ascii_case(LARGE_ANSWER_HEADER));
        if *max_bytes > MAX_TASK_BYTES_U32 && !says_so {
            if headers.len() < MAX_HEADERS {
                headers.push(Header::new(LARGE_ANSWER_HEADER, "1"));
            } else {
                *max_bytes = MAX_TASK_BYTES_U32;
            }
        }
    }
    work
}

/// The ceiling on tasks in flight for one application at once, unless it asks
/// for more: see [`KoboApp::fetches_many_files`].
///
/// Each task is a real connection or file handle, and an unbounded queue is an
/// unbounded amount of radio time.
pub const MAX_TASKS_IN_FLIGHT: usize = 4;

/// How long the runner waits before trying failed work a second time.
///
/// Long enough for a Kobo's radio to finish coming up, which is the failure
/// this retry exists for, and short enough that a reader watching a spinner
/// does not conclude the application has hung.
pub const RETRY_DELAY_SECONDS: u32 = 3;

#[derive(Debug, Default)]
struct DisplayPublication {
    requested: bool,
    last: Option<HomeDisplay>,
}

#[derive(Debug)]
pub struct AppRunner<A> {
    app: A,
    metrics: DisplayMetrics,
    /// What the runtime said about the panel at the handshake; see
    /// [`Context::panel_shows_colour`].
    colour_panel: bool,
    /// See [`Context::plays_audio`].
    without_audio: bool,
    started: bool,
    pending: VecDeque<DeviceRequest>,
    /// Text fields the runtime is holding open for this application. Kept
    /// out of `pending` because their answers do not arrive in turn: see
    /// [`Self::device_result`].
    pending_text: usize,
    /// How many questions about how far an install is are unanswered. They
    /// are answered while the install is still going, ahead of its own
    /// answer.
    pending_progress: usize,
    /// Last snapshot sent this session. A failed save clears it for retry.
    publication: DisplayPublication,
    /// Store requests sent but not yet answered. Every request is answered
    /// exactly once, in request order. Save keys are retained because denied
    /// results carry no key. Payloads are never copied into this queue.
    pending_stores: VecDeque<StoreReplyTarget>,
    /// Task counters live here rather than in `Context`, because a fresh
    /// context is built for every callback. Left in the context they would
    /// restart at one on each dispatch, so the second callback to spawn work
    /// would hand out an identifier already in use and the two tasks would
    /// report back as one.
    next_task: u32,
    in_flight: usize,
    timers: BTreeSet<TaskId>,
    offers: Offers,
    lines: sockets::Lines,
    settled: Option<TaskId>,
    /// Work handed over by [`Context::spawn_retrying`] that has not yet been
    /// given its second chance, keyed by the identifier the application holds.
    retrying: BTreeMap<TaskId, Task>,
    /// Naps between a first failure and a second attempt, each remembering the
    /// identifier the application is waiting on and the work to try again.
    napping: BTreeMap<TaskId, (TaskId, Task)>,
    /// Second attempts, mapped back to the identifier the application holds.
    attempts: BTreeMap<TaskId, TaskId>,
    /// The screen the runtime is believed to be showing.
    ///
    /// A screen identical to the one already on the panel is dropped here
    /// rather than sent. Gutenbird rebuilt and re-sent its whole reading
    /// screen on every 256 KB chunk of a download; the frame planner then
    /// found no changed pixel and did nothing, but the screen had already been
    /// laid out, encoded, written and decoded to discover that. Forgotten
    /// whenever the panel could have gone elsewhere -- a launch, or being sent
    /// to the background -- because after that the runtime is showing somebody
    /// else's screen and skipping the resend would leave it there.
    displayed: Option<Screen>,
    // A launch invalidates the paint cache, but returning to the same
    // screen must still allow a second link to be opened.
    web_links: Vec<(ActionId, String)>,
    suspend_barrier: Option<suspend::Barrier>,
    suspend_generation: u64,
    scheduled_occurrence: u64,
}

#[derive(Debug)]
enum StoreReplyTarget {
    Load(String),
    Save(String),
    Shelf(String),
    Other,
}

impl<A: KoboApp> AppRunner<A> {
    #[must_use]
    pub fn new(app: A) -> Self {
        // The same typeface the runtime lays out with, installed here as well
        // as on the socket path, because an application's own tests are where
        // wrapping, pagination and one-line labels are actually asserted. Left
        // to the built-in bitmap they would be asserted against a fixed-width
        // uppercase fallback nothing ever draws with.
        #[cfg(feature = "text")]
        let _ = kobo_text::install(DisplayMetrics::default());
        let offers = offers_for(&app, Offers::of_the_runtime());
        Self {
            timers: BTreeSet::new(),
            offers,
            app,
            metrics: DisplayMetrics::default(),
            colour_panel: false,
            without_audio: false,
            started: false,
            pending: VecDeque::new(),
            pending_text: 0,
            pending_progress: 0,
            publication: DisplayPublication::default(),
            pending_stores: VecDeque::new(),
            next_task: 0,
            in_flight: 0,
            lines: sockets::Lines::default(),
            settled: None,
            retrying: BTreeMap::new(),
            napping: BTreeMap::new(),
            attempts: BTreeMap::new(),
            displayed: None,
            web_links: Vec::new(),
            suspend_barrier: None,
            suspend_generation: 0,
            scheduled_occurrence: 0,
        }
    }

    /// Runs an application as if the runtime offered this much, for its tests.
    #[must_use]
    pub fn offered(mut self, offers: Offers) -> Self {
        self.offers = offers;
        self
    }

    /// Runs an application against a specific panel.
    ///
    /// [`AppRunner::new`] assumes the default Clara BW metrics, which is right
    /// for a test and wrong for the device: the runtime states which panel it
    /// owns during the handshake.
    #[must_use]
    pub fn with_metrics(app: A, metrics: DisplayMetrics) -> Self {
        #[cfg(feature = "text")]
        let _ = kobo_text::install(metrics);
        Self {
            metrics,
            ..Self::new(app)
        }
    }

    #[must_use]
    pub const fn app(&self) -> &A {
        &self.app
    }

    pub fn app_mut(&mut self) -> &mut A {
        &mut self.app
    }

    /// A context measuring against the same panel the application ran on.
    ///
    /// For tests that need to ask what fits: a test computing its own widths
    /// is testing its own arithmetic, and the whole point of `one_line_row`
    /// and `clamped_row` is that there is exactly one measure.
    #[must_use]
    pub fn context(&self) -> Context {
        Context {
            home_display: None,
            commands: Vec::new(),
            protocol_version: Some(A::protocol_version()),
            next_task: self.next_task,
            in_flight: self.in_flight,
            timers: self.timers.clone(),
            offers: self.offers,
            metrics: self.metrics,
            colour_panel: self.colour_panel,
            without_audio: self.without_audio,
            retrying: Vec::new(),
            sockets: self.lines.waiting(),
            sockets_ending: self.sockets_ending(),
            orders: Vec::new(),
        }
    }

    /// Tells the runner what the runtime said about the panel, so every
    /// context it builds can answer [`Context::panel_shows_colour`].
    #[must_use]
    pub const fn showing_colour(mut self, colour_panel: bool) -> Self {
        self.colour_panel = colour_panel;
        self
    }

    /// The same for sound, and [`Context::plays_audio`].
    #[must_use]
    pub const fn playing_audio(mut self, plays_audio: bool) -> Self {
        self.without_audio = !plays_audio;
        self
    }

    pub fn start(&mut self) -> Vec<Command> {
        if self.started {
            return Vec::new();
        }
        self.started = true;
        self.dispatch(KoboApp::on_start)
    }

    pub fn action(&mut self, action: ActionId) -> Vec<Command> {
        self.action_with_progress(action, &mut |_| {})
    }

    /// Delivers an action and forwards intermediate screens immediately.
    pub fn action_with_progress(
        &mut self,
        action: ActionId,
        progress: &mut dyn FnMut(Screen),
    ) -> Vec<Command> {
        // Answered here rather than passed on, so that no application has to
        // know the name of the settings application or that it is the thing
        // that owns the radio. An application that never offers the control
        // never sees the action, because nothing on its screen raises it.
        if let Some((_, url)) = self.web_links.iter().find(|(id, _)| *id == action) {
            let url = url.clone();
            return self.dispatch(|_, context| {
                context.open_url(&url);
            });
        }
        if action == action_id(JOIN_WIFI) {
            return self.dispatch(|_, context| context.launch(NETWORK_SETTINGS_APP));
        }
        self.dispatch_with_display(|app, context, displayed| {
            app.on_action_with_progress(context, action, &mut |screen| {
                *displayed = None;
                progress(screen);
            });
        })
    }

    pub fn text_hold(&mut self, action: ActionId, hit: TextHit) -> Vec<Command> {
        self.dispatch(|app, context| app.on_text_hold(context, action, hit))
    }

    pub fn text_sweep(&mut self, action: ActionId, sweep: TextSweep) -> Vec<Command> {
        // The runtime has drawn over this screen. Even an unchanged range
        // needs its menu and handles restored when the finger lifts.
        self.forget_displayed();
        self.dispatch(|app, context| app.on_text_sweep(context, action, sweep))
    }

    pub fn resume(&mut self) -> Vec<Command> {
        self.dispatch(KoboApp::on_resume)
    }

    pub fn suspend(&mut self) -> Vec<Command> {
        self.dispatch(KoboApp::on_suspend)
    }

    pub fn scheduled_wake(&mut self) -> Vec<Command> {
        self.dispatch(KoboApp::on_scheduled_wake)
    }

    pub fn exit(&mut self) -> Vec<Command> {
        self.dispatch(KoboApp::on_exit)
    }

    /// Delivers one hall-sensor change.
    ///
    /// Unlike a device answer this is not matched to anything outstanding,
    /// because nothing asked for it.
    pub fn cover_changed(&mut self, magnet_present: bool) -> Vec<Command> {
        self.dispatch(|app, context| app.on_cover_change(context, magnet_present))
    }

    /// Delivers one page-turn key press to the application.
    ///
    /// Unsolicited, like [`Self::cover_changed`]: nothing asked for it, the
    /// reader pressed a button.
    pub fn page_turn(&mut self, forward: bool) -> Vec<Command> {
        self.dispatch(|app, context| app.on_page_turn(context, forward))
    }

    /// Delivers one key pressed on a connected keyboard.
    ///
    /// Unsolicited, like [`Self::page_turn`]. A test types a word with
    /// [`Self::type_keys`].
    pub fn key(&mut self, press: KeyPress) -> Vec<Command> {
        self.dispatch(|app, context| app.on_key(context, press))
    }

    /// Tells the application how the reader is held, or with `None` that
    /// the reader cannot say.
    pub fn held(&mut self, orientation: Option<Orientation>) -> Vec<Command> {
        self.dispatch(|app, context| app.on_held(context, orientation))
    }

    /// Presses the key for each character of `text` in turn, as somebody
    /// typing it on a connected keyboard would, and returns everything the
    /// application asked for along the way, in order. A line break is Enter.
    pub fn type_keys(&mut self, text: &str) -> Vec<Command> {
        let mut commands = Vec::new();
        for character in text.chars() {
            let key = match character {
                '\n' => Key::Enter,
                '\t' => Key::Tab,
                character => Key::Character(character),
            };
            commands.extend(self.key(KeyPress::plain(key)));
        }
        commands
    }

    /// Delivers the runtime's notices. Unsolicited, like [`Self::cover_changed`].
    pub fn notices(&mut self, notices: NoticeList) -> Vec<Command> {
        self.dispatch(|app, context| app.on_notices(context, notices))
    }

    pub fn open_url(&mut self, url: &str) -> Vec<Command> {
        if !kobo_protocol::is_web_url(url) {
            return Vec::new();
        }
        self.dispatch(|app, context| app.on_open_url(context, url))
    }

    /// Delivers the runtime's request to open one library document.
    pub fn open_document(&mut self, id: String) -> Vec<Command> {
        if let Some(place) = id.strip_prefix(kobo_protocol::PLACE) {
            if place == on_home::REQUEST {
                self.publication.requested = true;
                return Vec::new();
            }
            let preview = place.strip_prefix("preview:");
            self.publication.requested |= preview.is_some() || place == "home-display";
            let place = preview.unwrap_or(place);
            return self.dispatch(|app, context| app.on_open_place(context, place));
        }
        self.dispatch(|app, context| app.on_open_document(context, id))
    }

    /// Delivers one device answer, matched to the request that produced it.
    ///
    /// Answers arrive in request order on a single ordered stream. An answer
    /// with nothing outstanding is ignored rather than mismatched.
    pub fn device_result(&mut self, result: DeviceResult) -> Vec<Command> {
        self.device_result_with_progress(result, &mut |_| {})
    }

    /// Delivers a device answer and forwards intermediate screens immediately.
    pub fn device_result_with_progress(
        &mut self,
        result: DeviceResult,
        progress: &mut dyn FnMut(Screen),
    ) -> Vec<Command> {
        // A text field's answer is matched by its shape, not its place in the
        // queue: the field stays open for as long as the owner takes, and the
        // answers to everything asked meanwhile arrive before it.
        if let DeviceResult::Text(outcome) = result {
            if self.pending_text == 0 {
                return Vec::new();
            }
            self.pending_text -= 1;
            keyboard::runtime::answer(outcome);
            // The runtime was showing its field, not this application's
            // screen, so the next screen is sent even if it is the same one.
            self.displayed = None;
            return self.dispatch(|app, context| app.on_action(context, keyboard::answered()));
        }
        // How far an install is, is asked while the install itself is still
        // owed its answer, so it too comes ahead of its place.
        let request = if matches!(result, DeviceResult::AppInstall { .. }) {
            if self.pending_progress == 0 {
                return Vec::new();
            }
            self.pending_progress -= 1;
            DeviceRequest::ReadAppInstall
        } else {
            let Some(request) = self.pending.pop_front() else {
                return Vec::new();
            };
            request
        };
        self.dispatch_with_display(|app, context, displayed| {
            app.on_device_result_with_progress(context, request, result, &mut |screen| {
                // Even a return to the original screen now needs a repaint.
                *displayed = None;
                progress(screen);
            });
        })
    }

    /// Answers the text field the application has open, as if the owner had
    /// typed `text` on the runtime's keyboard and submitted it.
    ///
    /// For an application's tests, which have no runtime to draw the field.
    /// See [`keyboard::testing`] for one that drives the application
    /// directly rather than through a runner.
    ///
    /// # Panics
    ///
    /// When the application has no field open.
    pub fn type_text(&mut self, text: &str) -> Vec<Command> {
        self.answer_text(kobo_protocol::TextOutcome::Typed(text.to_owned()))
    }

    /// Backs out of the text field the application has open, as if the owner
    /// had tapped Back on the runtime's keyboard.
    ///
    /// # Panics
    ///
    /// When the application has no field open.
    pub fn cancel_text(&mut self) -> Vec<Command> {
        self.answer_text(kobo_protocol::TextOutcome::Cancelled)
    }

    /// Answers the newest text field the application has open with
    /// `outcome`, cancelling any older one first, which is the order the
    /// runtime answers in.
    ///
    /// # Panics
    ///
    /// When the application has no field open, which is a test that typed
    /// before tapping whatever opens one.
    pub fn answer_text(&mut self, outcome: kobo_protocol::TextOutcome) -> Vec<Command> {
        assert!(self.pending_text > 0, "no text field is open to answer");
        let mut commands = Vec::new();
        for _ in 1..self.pending_text {
            commands.extend(
                self.device_result(DeviceResult::Text(kobo_protocol::TextOutcome::Cancelled)),
            );
        }
        commands.extend(self.device_result(DeviceResult::Text(outcome)));
        commands
    }

    /// Delivers the outcome of one task.
    ///
    /// Reporting back frees the slot the task occupied, so an application that
    /// keeps starting work can keep starting it, while one that never hears
    /// back stays capped.
    pub fn task_outcome(&mut self, task: TaskId, outcome: TaskOutcome) -> Vec<Command> {
        let outcome = match self.line_outcome(task, outcome) {
            Ok(commands) => return commands,
            Err(outcome) => outcome,
        };
        // A nap between two attempts finishing is not news for the
        // application, which never learned there was one.
        if let Some((waiting_on, work)) = self.napping.remove(&task) {
            if matches!(outcome, TaskOutcome::Cancelled) || self.suspend_barrier.is_some() {
                self.settle_refused(waiting_on);
                self.settled = Some(waiting_on);
                return self.dispatch(|app, context| {
                    app.on_task(context, waiting_on, TaskOutcome::Cancelled);
                });
            }
            let (again, command) = self.hand_over(work);
            self.attempts.insert(again, waiting_on);
            return vec![command];
        }
        // A second attempt reports under the identifier the application is
        // holding, never the one this runner invented for it.
        let task = self.attempts.remove(&task).unwrap_or(task);
        if let TaskOutcome::Failed(error) = outcome {
            if error.worth_retrying() {
                if let Some(work) = self.retrying.remove(&task) {
                    let (nap, command) = self.hand_over(Task::Sleep {
                        seconds: RETRY_DELAY_SECONDS,
                    });
                    self.napping.insert(nap, (task, work));
                    return vec![command];
                }
            }
        }
        self.retrying.remove(&task);
        self.settle_refused(task);
        self.settled = Some(task);
        self.dispatch(|app, context| app.on_task(context, task, outcome))
    }

    /// Starts work the application did not ask for directly.
    ///
    /// One task has just settled and one is starting in its place, so the
    /// count of tasks in flight does not move and `settled` stays empty: there
    /// is no callback coming that would settle it.
    fn hand_over(&mut self, work: Task) -> (TaskId, Command) {
        self.next_task = self.next_task.saturating_add(1);
        let task = TaskId(self.next_task);
        let work = within(self.offers.answer, work);
        (task, Command::Spawn { task, work })
    }

    /// The identifier the runtime knows a task by, which is not the one the
    /// application holds while a second attempt is in the air.
    fn live_attempt(&self, held: TaskId) -> Option<TaskId> {
        self.attempts
            .iter()
            .find_map(|(actual, waiting_on)| (*waiting_on == held).then_some(*actual))
            .or_else(|| {
                self.napping
                    .iter()
                    .find_map(|(nap, (waiting_on, _))| (*waiting_on == held).then_some(*nap))
            })
    }

    /// Tells the application it gained or lost the panel.
    pub fn lifecycle(&mut self, state: Lifecycle) -> Vec<Command> {
        match state {
            Lifecycle::Foreground => {
                // An app left running is visited again without being started
                // again, and Home wants to see it after that visit too.
                self.publication.requested = true;
                self.dispatch(KoboApp::on_foreground)
            }
            Lifecycle::Background => {
                // Somebody else has the panel now, so the next screen this
                // application builds must be sent even if it is the same one
                // it was showing when it lost it.
                self.displayed = None;
                let requested = std::mem::take(&mut self.publication.requested);
                self.dispatch(|app, context| {
                    app.on_background(context);
                    if requested {
                        context.home_display = app.home_display();
                    }
                })
            }
        }
    }

    /// Forgets what the panel is believed to be showing.
    ///
    /// For a host that repaints from somewhere other than this application, so
    /// the next identical screen is sent rather than skipped.
    pub fn forget_displayed(&mut self) {
        self.displayed = None;
    }

    /// Delivers one store answer.
    pub fn store_result(&mut self, result: StoreResult) -> Vec<Command> {
        if matches!(result, StoreResult::Denied(_)) {
            if let Some(barrier) = &mut self.suspend_barrier {
                barrier.failed = true;
            }
        }
        // An answer that names what it is about is matched by that. The
        // runtime reads some keys on a thread of their own, so those come
        // back in the order they were found and not the order they were
        // asked: Home once showed the audiobook as the book being read, and
        // waited for ever for a record it had already been told was saved. A
        // refusal names nothing. It belongs to the oldest question that can
        // be refused, which what is read on a thread never is.
        let place = self.pending_stores.iter().position(|asked| match &result {
            StoreResult::Loaded { key, .. } => {
                matches!(asked, StoreReplyTarget::Load(name) if name == key)
            }
            StoreResult::Saved { key } => {
                matches!(asked, StoreReplyTarget::Save(name) if name == key)
            }
            StoreResult::ShelfWritten { name: about, .. }
            | StoreResult::ShelfRead { name: about, .. }
            | StoreResult::ShelfRemoved { name: about } => {
                matches!(asked, StoreReplyTarget::Shelf(name) if name == about)
            }
            StoreResult::Forgotten { .. } | StoreResult::Keys(_) | StoreResult::Shelf(_) => {
                matches!(asked, StoreReplyTarget::Other)
            }
            StoreResult::Denied(_) => !matches!(asked, StoreReplyTarget::Load(key)
                if key == on_home::UPDATE || on_home::answered_by(key).is_some()),
        });
        let target = self
            .pending_stores
            .remove(place.unwrap_or(0))
            .unwrap_or(StoreReplyTarget::Other);
        if matches!(&target, StoreReplyTarget::Save(key) if key == on_home::DISPLAY) {
            if !matches!(result, StoreResult::Saved { .. }) {
                self.publication.last = None;
            }
            return self.dispatch(|_, _| {});
        }
        self.dispatch(|app, context| match target {
            StoreReplyTarget::Load(key) => app.on_load(context, &key, result),
            StoreReplyTarget::Save(key) => app.on_save(context, &key, result),
            StoreReplyTarget::Shelf(name) => app.on_shelf(context, &name, result),
            StoreReplyTarget::Other => app.on_store(context, result),
        })
    }

    /// Delivers one terminal event.
    pub fn shell_event(&mut self, event: ShellEvent) -> Vec<Command> {
        self.dispatch(|app, context| app.on_shell_event(context, event))
    }

    /// The device requests still awaiting an answer, oldest first.
    #[must_use]
    pub fn outstanding_requests(&self) -> usize {
        self.pending.len() + self.pending_text + self.pending_progress
    }

    /// Every answer the runtime still owes this application.
    ///
    /// A harness that leaves while an answer is in flight closes the socket
    /// under a runtime that is about to write to it, which is a broken pipe on
    /// the runtime rather than the clean shutdown it looks like from here.
    #[must_use]
    pub fn outstanding_answers(&self) -> usize {
        self.pending.len() + self.pending_text + self.pending_progress + self.pending_stores.len()
    }

    #[must_use]
    pub const fn tasks_in_flight(&self) -> usize {
        self.in_flight
    }

    fn dispatch(&mut self, callback: impl FnOnce(&mut A, &mut Context)) -> Vec<Command> {
        self.dispatch_with_display(|app, context, _| callback(app, context))
    }

    fn dispatch_with_display(
        &mut self,
        callback: impl FnOnce(&mut A, &mut Context, &mut Option<Screen>),
    ) -> Vec<Command> {
        let mut context = self.context();
        if let Some(task) = self.settled.take() {
            context.settle(task);
        }
        let started = std::time::Instant::now();
        // Measurement inside app callbacks uses the same interface scale as
        // the runtime. The renderer's scoped environment cannot set thread
        // locals in this separate process. Restore the caller's environment
        // afterwards, including when a callback unwinds.
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            kobo_ui::with_reading_scale(self.metrics.text_scale, || {
                callback(&mut self.app, &mut context, &mut self.displayed);
            });
        });
        let elapsed = started.elapsed();
        self.next_task = context.next_task;
        self.in_flight = context.in_flight;
        self.timers = std::mem::take(&mut context.timers);
        for (task, work) in std::mem::take(&mut context.retrying) {
            self.retrying.insert(task, work);
        }
        let orders = std::mem::take(&mut context.orders);
        let mut commands = context.take_commands();
        // An application cancelling a task names it by the identifier it was
        // given, which is not what the runtime is holding once a second
        // attempt is in the air. Left untranslated the cancel would name
        // nothing and the attempt would run on.
        for command in &mut commands {
            if let Command::Cancel(held) = command {
                if let Some(actual) = self.live_attempt(*held) {
                    self.retrying.remove(held);
                    *command = Command::Cancel(actual);
                }
            }
        }
        commands.retain_mut(|command| match command {
            Command::SetScreen(screen) => {
                self.web_links = std::mem::take(&mut screen.web_links);
                if self.displayed.as_ref() == Some(screen) {
                    return false;
                }
                self.displayed = Some(screen.clone());
                true
            }
            // Anything that can hand the panel to somebody else invalidates
            // what we believe is on it, and so does handing over pixels. A
            // screen refers to a picture by handle, so filling that handle in
            // later changes what is on the panel without changing a byte of
            // the tree that describes it -- and the tree is all the
            // comparison above can see. A book of plates opened on an
            // illustration and showed an empty frame until something
            // unrelated happened to redraw the page, because every repaint
            // the pipeline asked for was thrown away here for being identical
            // to the one already displayed.
            Command::Launch(_) | Command::Exit | Command::PutPicture { .. } => {
                self.displayed = None;
                true
            }
            _ => true,
        });
        if let Some(snapshot) = context
            .home_display
            .filter(|next| self.publication.last.as_ref() != Some(next))
        {
            commands.push(Command::Store(StoreRequest::Save {
                key: on_home::DISPLAY.into(),
                value: snapshot.encode(),
            }));
            self.publication.last = Some(snapshot);
        }
        for command in &commands {
            match command {
                Command::Device(DeviceRequest::TypeText { .. }) => self.pending_text += 1,
                Command::Device(DeviceRequest::ReadAppInstall) => self.pending_progress += 1,
                Command::Device(request) => self.pending.push_back(request.clone()),
                Command::Store(request) => {
                    self.pending_stores.push_back(match request {
                        StoreRequest::Load { key } => StoreReplyTarget::Load(key.clone()),
                        StoreRequest::Save { key, .. } => StoreReplyTarget::Save(key.clone()),
                        StoreRequest::ShelfWrite { name, .. }
                        | StoreRequest::ShelfRead { name, .. }
                        | StoreRequest::ShelfRemove { name } => {
                            StoreReplyTarget::Shelf(name.clone())
                        }
                        _ => StoreReplyTarget::Other,
                    });
                }
                _ => {}
            }
        }
        // An application that blocks here has already held the only thread that
        // can repaint the screen or read a touch. The overrun cannot be
        // prevented from inside the callback, so it is reported instead, and
        // the host runtime is expected to act on a repeat offender.
        if elapsed > CALLBACK_DEADLINE {
            commands.insert(
                0,
                Command::Log {
                    level: LogLevel::Warn,
                    message: format!(
                        "a lifecycle callback ran for {} ms, over the {} ms deadline; move this work to Context::spawn",
                        elapsed.as_millis(),
                        CALLBACK_DEADLINE.as_millis()
                    ),
                },
            );
        }
        self.append_suspend_reply(&mut commands);
        // After it: a connection is no work that a reader waits for before it
        // sleeps, and is closed by then.
        self.take_orders(orders, &mut commands);
        commands
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ClientEvent {
    OpenUrl(String),
    Action(ActionId),
    TextHold {
        action: ActionId,
        hit: TextHit,
    },
    TextSweep {
        action: ActionId,
        sweep: TextSweep,
    },
    Device(DeviceResult),
    Task {
        task: TaskId,
        outcome: TaskOutcome,
    },
    Store(StoreResult),
    Lifecycle(Lifecycle),
    PrepareSuspend(u64),
    Resume(u64, kobo_protocol::WakeReason),
    ScheduledWake(u64),
    Shell(ShellEvent),
    /// A magnet arrived at, or left, the hall sensor. Unsolicited.
    CoverChanged(bool),
    /// A physical page-turn key was pressed. Unsolicited; `true` is forward.
    PageTurn(bool),
    /// A key was pressed on a connected keyboard. Unsolicited, and only to
    /// an application that asked to listen.
    Key(KeyPress),
    /// How the reader is held, to an application that asked to be told.
    Held(Option<Orientation>),
    /// The runtime's notices. Unsolicited, and only ever to the launcher.
    Notices(NoticeList),
    /// Open this library document. Unsolicited, and only ever to Books.
    OpenDocument(String),
    Exit,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ClientError {
    Stream(StreamError),
    UnexpectedMessage,
    /// The runtime did not say where to connect, which means this binary was
    /// started by something other than the runtime.
    MissingSocket,
}

impl fmt::Display for ClientError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stream(error) => write!(formatter, "{error}"),
            Self::UnexpectedMessage => formatter.write_str("unexpected daemon message"),
            Self::MissingSocket => formatter.write_str(
                "KOBO_SOCKET is not set; a Kobo application is started by the runtime, not directly",
            ),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<StreamError> for ClientError {
    fn from(error: StreamError) -> Self {
        Self::Stream(error)
    }
}

/// Synchronous client for one managed Kobo application.
#[derive(Debug)]
pub struct Client {
    stream: channel::Stream,
    version: u8,
    /// The same connection, for reading.
    inbox: std::rc::Rc<std::cell::RefCell<inbox::Inbox>>,
    next_request: u32,
    metrics: DisplayMetrics,
    simulator_callbacks: bool,
    colour_panel: bool,
    plays_audio: bool,
    /// The application's accent, given to every screen that left the choice
    /// to it as the screen goes out. Resolved here rather than in the runner
    /// so a screen an application's own tests see is the screen it built,
    /// and comparing it with one built again stays an equality.
    app_accent: Option<Accent>,
}

impl Client {
    /// Connects to `kobod` and completes the protocol handshake.
    ///
    /// # Errors
    ///
    /// Returns a stream error when the socket cannot be opened or the handshake
    /// cannot be exchanged, and `UnexpectedMessage` for a non-welcome response.
    pub fn connect(path: impl AsRef<Path>, app_name: &str) -> Result<Self, ClientError> {
        let stream = channel::connect(path.as_ref()).map_err(StreamError::from)?;
        Self::from_stream(stream, app_name)
    }

    /// Completes a handshake over an already connected private stream.
    ///
    /// # Errors
    ///
    /// Returns a protocol or stream error, or `UnexpectedMessage` when the peer
    /// does not identify itself as `kobod`.
    pub fn from_stream(stream: channel::Stream, app_name: &str) -> Result<Self, ClientError> {
        Self::from_stream_at(stream, app_name, kobo_protocol::VERSION)
    }

    fn from_stream_at(
        mut stream: channel::Stream,
        app_name: &str,
        version: u8,
    ) -> Result<Self, ClientError> {
        kobo_protocol::write_to(
            &mut stream,
            &Frame {
                version,
                request_id: 1,
                message: Message::Hello {
                    name: app_name.to_owned(),
                },
            },
        )?;
        let response = kobo_protocol::read_from(&mut stream)?;
        if response.version != version {
            return Err(ClientError::UnexpectedMessage);
        }
        let Message::Welcome {
            width,
            height,
            pixels_per_inch,
            text_scale,
            colour_panel,
            plays_audio,
        } = response.message
        else {
            return Err(ClientError::UnexpectedMessage);
        };
        let inbox = inbox::Inbox::new(stream.try_clone().map_err(StreamError::from)?);
        Ok(Self {
            stream,
            version,
            inbox,
            next_request: 2,
            simulator_callbacks: std::env::var("KOBO_SIM_CALLBACKS").as_deref() == Ok("1"),
            metrics: DisplayMetrics {
                width: i32::from(width),
                height: i32::from(height),
                pixels_per_inch: i32::from(pixels_per_inch),
                text_scale,
            },
            colour_panel,
            plays_audio,
            app_accent: None,
        })
    }

    /// Whether the runtime said its panel shows colour.
    #[must_use]
    pub const fn colour_panel(&self) -> bool {
        self.colour_panel
    }

    /// Whether the runtime said that sound can be played here.
    #[must_use]
    pub const fn plays_audio(&self) -> bool {
        self.plays_audio
    }

    /// The accent to give screens that left the choice to the application.
    pub fn set_app_accent(&mut self, accent: Option<Accent>) {
        self.app_accent = accent;
    }

    /// The panel this application is running on.
    ///
    /// Learned from the runtime rather than assumed, so an application that
    /// measures text measures it for the panel it is actually drawing to.
    #[must_use]
    pub const fn metrics(&self) -> DisplayMetrics {
        self.metrics
    }

    fn deliver_device<A: KoboApp>(
        &mut self,
        runner: &mut AppRunner<A>,
        result: DeviceResult,
    ) -> Result<Vec<Command>, ClientError> {
        self.deliver_with_progress(|progress| runner.device_result_with_progress(result, progress))
    }

    fn deliver_with_progress(
        &mut self,
        dispatch: impl FnOnce(&mut dyn FnMut(Screen)) -> Vec<Command>,
    ) -> Result<Vec<Command>, ClientError> {
        let mut sent = Ok(());
        let mut last: Option<std::time::Instant> = None;
        let commands = dispatch(&mut |screen| {
            // Deliver the first available page immediately. Bound subsequent
            // refreshes so they cannot accumulate ahead of the panel.
            if sent.is_ok()
                && last.is_none_or(|when| when.elapsed() >= std::time::Duration::from_millis(180))
            {
                sent = self.send(Message::SetScreen(decided_for(self.app_accent, screen)));
                last = Some(std::time::Instant::now());
            }
        });
        sent.map(|()| commands)
    }

    /// Sends all commands produced by an application callback.
    ///
    /// # Errors
    ///
    /// Returns a stream or protocol error if any command cannot be delivered.
    pub fn send_commands(
        &mut self,
        commands: impl IntoIterator<Item = Command>,
    ) -> Result<(), ClientError> {
        let mut exits = false;
        for command in commands {
            let command = match command {
                Command::PutPicture {
                    handle,
                    width,
                    height,
                    format,
                    pixels,
                } => {
                    if pixels.len() <= MAX_INLINE_PICTURE_BYTES {
                        self.send(Message::PutPicture {
                            handle,
                            width,
                            height,
                            format,
                            pixels,
                        })?;
                    } else {
                        self.send(Message::BeginPicture {
                            handle,
                            width,
                            height,
                            format,
                        })?;
                        for (index, chunk) in pixels.chunks(MAX_PICTURE_CHUNK_BYTES).enumerate() {
                            let offset = index
                                .checked_mul(MAX_PICTURE_CHUNK_BYTES)
                                .and_then(|offset| u32::try_from(offset).ok())
                                .ok_or(ClientError::Stream(StreamError::Protocol(
                                    kobo_protocol::ProtocolError::FrameTooLarge,
                                )))?;
                            self.send(Message::PictureChunk {
                                handle,
                                offset,
                                pixels: chunk.to_vec(),
                            })?;
                        }
                        self.send(Message::CommitPicture { handle })?;
                    }
                    continue;
                }
                other => other,
            };
            let message = match command {
                Command::SetScreen(screen) => {
                    Message::SetScreen(decided_for(self.app_accent, screen))
                }
                Command::SetOrientation(orientation) => Message::SetOrientation(orientation),
                Command::ListenForKeys(listening) => Message::ListenForKeys { listening },
                Command::WatchOrientation(watching) => Message::WatchOrientation { watching },
                Command::TurnSideways(turn) => Message::TurnSideways { turn },
                Command::SuspendReady { generation, ready } => {
                    Message::SuspendReady { generation, ready }
                }
                Command::Log { level, message } => Message::Log { level, message },
                Command::Device(request) => Message::DeviceRequest(request),
                Command::Spawn { task, work } => Message::Spawn { task, work },
                Command::Cancel(task) => Message::Cancel { task },
                Command::Store(request) => Message::StoreRequest(request),
                Command::Shell(request) => Message::ShellRequest(request),
                Command::Exit => {
                    exits = true;
                    Message::Exit
                }
                Command::Launch(name) => Message::Launch { name },
                Command::PutPicture { .. } => unreachable!("handled above"),
                Command::DropPicture(handle) => Message::DropPicture { handle },
                Command::PutFont {
                    handle,
                    name,
                    bytes,
                } => Message::PutFont {
                    handle,
                    name,
                    bytes,
                },
                Command::DropFont(handle) => Message::DropFont { handle },
            };
            self.send(message)?;
        }
        if self.simulator_callbacks && !exits {
            self.send(Message::Log {
                level: LogLevel::Debug,
                message: kobo_protocol::SIM_CALLBACK_COMPLETE.into(),
            })?;
        }
        Ok(())
    }

    /// Waits for the next user action or daemon exit request.
    ///
    /// # Errors
    ///
    /// Returns a stream/protocol error or `UnexpectedMessage` for a message that
    /// is not an application event.
    pub fn next_event(&mut self) -> Result<ClientEvent, ClientError> {
        match kobo_protocol::read_from(&mut *self.inbox.borrow_mut())?.message {
            Message::Launch { name } if kobo_protocol::is_web_url(&name) => {
                Ok(ClientEvent::OpenUrl(name))
            }
            Message::Action { action } => Ok(ClientEvent::Action(action)),
            Message::TextHold {
                action,
                context,
                start,
                end,
            } => Ok(ClientEvent::TextHold {
                action,
                hit: TextHit {
                    context,
                    start,
                    end,
                },
            }),
            Message::TextSweep { action, sweep } => Ok(ClientEvent::TextSweep { action, sweep }),
            Message::DeviceResult(result) => Ok(ClientEvent::Device(result)),
            Message::TaskOutcome { task, outcome } => Ok(ClientEvent::Task { task, outcome }),
            Message::StoreResult(result) => Ok(ClientEvent::Store(result)),
            Message::Lifecycle(state) => Ok(ClientEvent::Lifecycle(state)),
            Message::PrepareSuspend { generation } => Ok(ClientEvent::PrepareSuspend(generation)),
            Message::Resume { generation, reason } => Ok(ClientEvent::Resume(generation, reason)),
            Message::ScheduledWake { occurrence } => Ok(ClientEvent::ScheduledWake(occurrence)),
            Message::ShellEvent(event) => Ok(ClientEvent::Shell(event)),
            Message::CoverChanged { magnet_present } => {
                Ok(ClientEvent::CoverChanged(magnet_present))
            }
            Message::PageTurn { forward } => Ok(ClientEvent::PageTurn(forward)),
            Message::Key(press) => Ok(ClientEvent::Key(press)),
            Message::Held { orientation } => Ok(ClientEvent::Held(orientation)),
            Message::Notices(list) => Ok(ClientEvent::Notices(list)),
            Message::OpenDocument { id } => Ok(ClientEvent::OpenDocument(id)),
            Message::Exit => Ok(ClientEvent::Exit),
            _ => Err(ClientError::UnexpectedMessage),
        }
    }

    fn send(&mut self, message: Message) -> Result<(), ClientError> {
        let request_id = self.next_request;
        self.next_request = self.next_request.wrapping_add(1).max(2);
        kobo_protocol::write_to(
            &mut self.stream,
            &Frame {
                version: self.version,
                request_id,
                message,
            },
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn page_loading_has_a_centered_bar_only_for_known_work() {
        for (counts, expected) in [
            (None, None),
            (Some((4, 0)), None),
            (Some((1, 3)), Some("30")),
            (Some((4, 3)), Some("100")),
        ] {
            let screen = ScreenBuilder::new("waiting")
                .loading_page("Loading", counts)
                .build();
            let layout = screen.layout();
            let bar = layout
                .nodes
                .iter()
                .find(|node| node.kind == kobo_ui::LayoutKind::Progress);
            assert_eq!(bar.map(|node| node.text_lines[0].as_str()), expected);
            if let Some(bar) = bar {
                let height = kobo_ui::CLARA_BW_METRICS.height;
                assert!((height * 4 / 10..height * 6 / 10).contains(&bar.rect.y));
            }
        }
    }

    #[test]
    fn runs_recorded_by_the_builder_belong_to_nodes_the_builder_made() {
        use super::*;
        let red = [200, 30, 30];
        let style = TextPresentation {
            foreground: Some(red),
            ..TextPresentation::default()
        };
        let screen = ScreenBuilder::new("coloured")
            .coloured_heading_at_level(
                2,
                "Contents",
                vec![RichTextSpan {
                    start: 0,
                    end: 4,
                    presentation: style,
                }],
            )
            .coloured_quote(
                1,
                "and the answer was no",
                vec![RichTextSpan {
                    start: 4,
                    end: 10,
                    presentation: style,
                }],
            )
            .heading("Plain")
            .quote(1, "no runs here")
            .build();
        // Every id the map names is a heading or a quote on the screen, and
        // every heading or quote that was given runs is in the map. The two
        // cannot disagree because the same call writes both.
        for id in screen.runs.keys() {
            assert!(
                screen.nodes.iter().any(|node| match node {
                    Node::Heading { id: other, .. } | Node::Quote { id: other, .. } => other == id,
                    _ => false,
                }),
                "the map names a node the screen does not have"
            );
        }
        let coloured: Vec<&NodeId> = screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::Heading { id, text, .. } if text == "Contents" => Some(id),
                Node::Quote { id, text, .. } if text == "and the answer was no" => Some(id),
                _ => None,
            })
            .collect();
        assert_eq!(coloured.len(), 2);
        assert!(
            coloured.iter().all(|id| screen.runs.contains_key(id)),
            "a node built with runs has to have them recorded against its id"
        );
        assert!(
            screen.runs.values().all(|runs| runs
                .iter()
                .any(|run| run.presentation.foreground == Some(red))),
            "the ink the caller asked for is the ink the map carries"
        );
        // And a heading or quote built without runs records nothing, so it
        // renders exactly as it did before the map existed.
        assert_eq!(screen.runs.len(), 2);
    }

    #[test]
    fn answers_that_come_back_in_another_order_still_go_to_the_keys_they_are_for() {
        #[derive(Default)]
        struct App {
            answers: Vec<(String, super::StoreResult)>,
        }
        impl super::KoboApp for App {
            fn on_action(&mut self, _: &mut super::Context, _: super::ActionId) {}
            fn on_start(&mut self, context: &mut super::Context) {
                context.store().load("book");
                context.store().save("recent", b"1".to_vec());
                context.store().load("audio");
            }
            fn on_save(&mut self, _: &mut super::Context, key: &str, result: super::StoreResult) {
                assert!(matches!(result, super::StoreResult::Saved { key: saved } if saved == key));
            }
            fn on_load(&mut self, _: &mut super::Context, key: &str, result: super::StoreResult) {
                self.answers.push((key.to_owned(), result));
            }
        }
        let mut runner = super::AppRunner::new(App::default());
        runner.start();
        runner.store_result(super::StoreResult::Saved {
            key: "recent".into(),
        });
        for key in ["audio", "book"] {
            runner.store_result(super::StoreResult::Loaded {
                key: key.into(),
                value: Some(key.into()),
            });
        }
        assert_eq!(runner.outstanding_answers(), 0);
        for (asked, answer) in &runner.app_mut().answers {
            assert!(
                matches!(answer, super::StoreResult::Loaded { key, .. } if key == asked),
                "{asked} was given {answer:?}"
            );
        }
        assert_eq!(runner.app_mut().answers.len(), 2);
    }

    #[test]
    fn save_failures_keep_the_requested_key_without_copying_payloads() {
        #[derive(Default)]
        struct App {
            answers: Vec<Option<String>>,
        }
        impl super::KoboApp for App {
            fn on_action(&mut self, _: &mut super::Context, _: super::ActionId) {}
            fn on_start(&mut self, context: &mut super::Context) {
                context.store().save("position", b"1".to_vec());
                context.store().load("library");
                context.store().save("draft", b"letter".to_vec());
                context.shelf().read("comic", 0, 16);
            }
            fn on_save(&mut self, _: &mut super::Context, key: &str, _: super::StoreResult) {
                self.answers.push(Some(key.into()));
            }
            fn on_store(&mut self, _: &mut super::Context, _: super::StoreResult) {
                self.answers.push(None);
            }
            fn on_shelf(&mut self, _: &mut super::Context, name: &str, _: super::StoreResult) {
                self.answers.push(Some(name.into()));
            }
        }
        let mut runner = super::AppRunner::new(App::default());
        runner.start();
        assert_eq!(runner.outstanding_answers(), 4);
        runner.store_result(super::StoreResult::Denied(super::StoreError::TooFull));
        runner.store_result(super::StoreResult::Denied(super::StoreError::TooFull));
        runner.store_result(super::StoreResult::Saved {
            key: "draft".into(),
        });
        runner.store_result(super::StoreResult::Denied(super::StoreError::Missing));
        assert_eq!(
            runner.app_mut().answers,
            [
                Some("position".into()),
                None,
                Some("draft".into()),
                Some("comic".into())
            ]
        );
        assert_eq!(runner.outstanding_answers(), 0);
    }
    use super::*;
    use std::thread;

    #[test]
    fn orientation_request_is_queued_as_a_protocol_command() {
        let mut context = Context::default();
        context.set_orientation(Orientation::Landscape);
        assert_eq!(
            context.take_commands(),
            vec![Command::SetOrientation(Orientation::Landscape)]
        );
    }

    #[test]
    fn an_update_that_could_not_possibly_verify_is_refused_before_the_wire() {
        struct Updater;
        impl KoboApp for Updater {
            fn on_start(&mut self, context: &mut Context) {
                let good_digest = "a".repeat(64);
                assert!(
                    !context
                        .device()
                        .update("http://plain.example", &good_digest),
                    "an update must not travel over plain HTTP"
                );
                assert!(
                    !context.device().update("https://good.example", "DEADBEEF"),
                    "a string that is not a digest can never match a download"
                );
                assert!(context
                    .device()
                    .update("https://good.example", &good_digest));
            }
            fn on_action(&mut self, _context: &mut Context, _action: ActionId) {}
        }
        let queued = AppRunner::new(Updater)
            .start()
            .into_iter()
            .filter(|command| matches!(command, Command::Device(DeviceRequest::Update { .. })))
            .count();
        assert_eq!(queued, 1, "only the well-formed request may be queued");
    }

    #[cfg(feature = "runtime-settings")]
    #[test]
    fn the_warmth_helpers_queue_requests_the_protocol_can_carry() {
        let mut context = Context::default();
        context.device().set_warmth(70);
        context.device().set_warmth(u8::MAX);
        context.device().read_warmth();
        assert_eq!(
            context.take_commands(),
            vec![
                Command::Device(DeviceRequest::SetWarmth { percent: 70 }),
                Command::Device(DeviceRequest::SetWarmth { percent: 100 }),
                Command::Device(DeviceRequest::ReadWarmth),
            ]
        );
    }

    #[test]
    fn app_store_link_helpers_queue_device_requests() {
        let mut context = Context::default();
        {
            let mut store = context.store();
            store.begin_link();
            store.read_link();
            store.poll_link();
            store.disconnect_link();
        }
        assert_eq!(
            context.take_commands(),
            vec![
                Command::Device(DeviceRequest::BeginAppLink),
                Command::Device(DeviceRequest::ReadAppLink),
                Command::Device(DeviceRequest::PollAppLink),
                Command::Device(DeviceRequest::DisconnectAppLink),
            ]
        );
    }

    #[test]
    fn action_progress_allows_returning_to_the_original_screen() {
        struct Example;
        impl KoboApp for Example {
            fn on_start(&mut self, context: &mut Context) {
                context.set_screen(ScreenBuilder::new("ready").build());
            }
            fn on_action(&mut self, context: &mut Context, _: ActionId) {
                self.on_start(context);
            }
            fn on_action_with_progress(
                &mut self,
                context: &mut Context,
                action: ActionId,
                progress: &mut dyn FnMut(Screen),
            ) {
                progress(ScreenBuilder::new("working").build());
                self.on_action(context, action);
            }
        }
        let mut runner = AppRunner::new(Example);
        let original = runner.start();
        let mut screens = Vec::new();
        let final_commands = runner.action_with_progress(ActionId(1), &mut |s| screens.push(s));
        assert_eq!(screens, [ScreenBuilder::new("working").build()]);
        assert_eq!(final_commands, original);
    }

    #[test]
    fn a_screen_identical_to_the_one_showing_is_not_sent_again() {
        #[derive(Default)]
        struct Counter {
            received: u64,
        }
        impl KoboApp for Counter {
            fn on_start(&mut self, context: &mut Context) {
                self.paint(context);
            }
            fn on_action(&mut self, context: &mut Context, _action: ActionId) {
                self.paint(context);
            }
        }
        impl Counter {
            fn paint(&self, context: &mut Context) {
                context.set_screen(
                    ScreenBuilder::new("counter")
                        .transfer("Downloading", self.received, Some(11_534_336))
                        .build(),
                );
            }
        }

        let mut runner = AppRunner::new(Counter::default());
        let sent = |commands: &[Command]| {
            commands
                .iter()
                .filter(|command| matches!(command, Command::SetScreen(_)))
                .count()
        };
        assert_eq!(sent(&runner.start()), 1, "the first screen always goes");
        assert_eq!(
            sent(&runner.action(ActionId(1))),
            0,
            "an unchanged screen costs the wire, the renderer and the panel nothing"
        );
        runner.app_mut().received = 4_404_019;
        assert_eq!(
            sent(&runner.action(ActionId(1))),
            1,
            "a transfer that has moved must still repaint"
        );
    }

    /// A picture arriving after the screen that refers to it still repaints.
    ///
    /// A screen names a picture by handle, so filling that handle in later
    /// changes the panel without changing the tree. On the reader this was a
    /// book of plates opening on an illustration and drawing an empty frame:
    /// the pipeline decoded the plate, handed over the pixels and asked for a
    /// repaint, and the repaint was thrown away for being identical to the
    /// screen already displayed. The frame stayed empty until a page turn
    /// happened to change the tree for some other reason.
    #[test]
    fn pixels_handed_over_after_the_screen_that_names_them_still_reach_the_panel() {
        #[derive(Default)]
        struct Plate {
            filled: bool,
        }
        impl KoboApp for Plate {
            fn on_start(&mut self, context: &mut Context) {
                Self::paint(context);
            }
            fn on_action(&mut self, context: &mut Context, _action: ActionId) {
                if !self.filled {
                    self.filled = true;
                    let _ = context.put_picture(PictureHandle(1), 2, 2, vec![0, 1, 2, 3]);
                }
                Self::paint(context);
            }
        }
        impl Plate {
            fn paint(context: &mut Context) {
                // The same tree either way: what changed is behind the handle.
                context.set_screen(ScreenBuilder::new("plate").text("A plate.").build());
            }
        }

        let mut runner = AppRunner::new(Plate::default());
        let sent = |commands: &[Command]| {
            commands
                .iter()
                .filter(|command| matches!(command, Command::SetScreen(_)))
                .count()
        };
        assert_eq!(sent(&runner.start()), 1, "the first screen always goes");
        assert_eq!(
            sent(&runner.action(ActionId(1))),
            1,
            "the plate was handed over and the page was never redrawn to show it"
        );
        assert_eq!(
            sent(&runner.action(ActionId(1))),
            0,
            "an unchanged screen with no new pixels still costs nothing"
        );
    }

    #[test]
    fn a_hero_puts_the_cover_beside_the_metadata_and_adds_no_node_kind() {
        let screen = ScreenBuilder::new("book")
            .hero(
                Some(TilePicture::new(PictureHandle(1), 300, 450)),
                40,
                "Moby Dick",
                Some("Herman Melville".to_owned()),
                [("Language", "English"), ("Downloads", "12,043")],
            )
            .build();
        assert!(
            matches!(screen.nodes.as_slice(), [Node::Band { slots, .. }] if slots.len() == 2),
            "a hero is a band, not a node of its own: {:?}",
            screen.nodes
        );
    }

    #[test]
    fn a_hero_without_a_cover_gives_the_metadata_the_whole_width() {
        let screen = ScreenBuilder::new("book")
            .hero(None, 40, "Moby Dick", None, [("Language", "English")])
            .build();
        assert!(
            !screen
                .nodes
                .iter()
                .any(|node| matches!(node, Node::Band { .. })),
            "nothing should sit beside a cover that never arrived: {:?}",
            screen.nodes
        );
    }

    #[test]
    fn two_secondary_actions_share_one_line() {
        // Stacked, each took the full width of the panel to say one word.
        let screen = ScreenBuilder::new("todo")
            .buttons([("add", "Add"), ("clear", "Clear finished")])
            .build();
        let Some(Node::Band { slots, .. }) = screen.nodes.first() else {
            panic!("a pair of actions is a band: {:?}", screen.nodes);
        };
        assert_eq!(slots.len(), 2);
        assert!(
            slots
                .iter()
                .all(|slot| matches!(slot.nodes.as_slice(), [Node::Button { .. }])),
            "a slot holds one button and nothing else"
        );
    }

    #[test]
    fn one_action_beside_nothing_is_just_a_button() {
        // A band of one costs a node and reads the same.
        let screen = ScreenBuilder::new("todo").buttons([("add", "Add")]).build();
        assert!(
            matches!(screen.nodes.as_slice(), [Node::Button { .. }]),
            "{:?}",
            screen.nodes
        );
    }

    #[test]
    fn paired_actions_are_still_separately_addressable() {
        // The failure this guards: a band that registered one action for the
        // whole row would make the second button do the first one's job.
        let screen = ScreenBuilder::new("todo")
            .buttons([("add", "Add"), ("clear", "Clear finished")])
            .build();
        let Some(Node::Band { slots, .. }) = screen.nodes.first() else {
            panic!("a pair of actions is a band");
        };
        let actions: Vec<ActionId> = slots
            .iter()
            .filter_map(|slot| match slot.nodes.as_slice() {
                [Node::Button { action, .. }] => Some(*action),
                _ => None,
            })
            .collect();
        assert_eq!(actions.len(), 2);
        assert_ne!(actions[0], actions[1], "both buttons sent the same action");
    }

    #[test]
    fn three_dots_open_a_menu_that_a_tap_anywhere_else_closes() {
        let screen = ScreenBuilder::new("story")
            .top_bar("Moby Dick")
            .top_bar_overflow("more", true, [("save", "Save"), ("share", "Copy the link")])
            .build();
        let bar = screen.top_bar.expect("a top bar");
        assert_eq!(bar.actions.len(), 1, "the bar does not grow, the menu does");
        assert_eq!(bar.actions[0].glyph, Some(kobo_ui::Glyph::More));
        let overlay = screen.overlay.expect("a popover");
        assert!(
            matches!(overlay.kind, kobo_ui::OverlayKind::Popover { anchor } if anchor == bar.actions[0].action),
            "the menu must hang off the dots it came out of"
        );
        assert!(
            overlay.dismissed_by_a_miss(),
            "a menu that has to be told to close is a menu that gets left open"
        );
        assert_eq!(overlay.nodes.len(), 2);
    }

    /// The dots are drawn whether or not the menu is showing.
    ///
    /// Otherwise the bar has two items on one screen and three on the next,
    /// and every verb in it moves sideways the moment a menu opens.
    #[test]
    fn a_closed_menu_still_leaves_its_dots_in_the_bar() {
        let screen = ScreenBuilder::new("story")
            .top_bar("Moby Dick")
            .top_bar_overflow("more", false, [("save", "Save")])
            .build();
        let bar = screen.top_bar.expect("a top bar");
        assert_eq!(bar.actions.len(), 1);
        assert_eq!(bar.actions[0].glyph, Some(kobo_ui::Glyph::More));
        assert!(screen.overlay.is_none(), "a closed menu was drawn open");
    }

    #[test]
    fn three_dots_with_nothing_under_them_are_not_drawn() {
        let screen = ScreenBuilder::new("story")
            .top_bar("Moby Dick")
            .top_bar_overflow("more", true, Vec::<(String, String)>::new())
            .build();
        assert!(screen.top_bar.expect("a top bar").actions.is_empty());
        assert!(screen.overlay.is_none());
    }

    /// The panel has one bottom band, and losing a bar to it should say so.
    ///
    /// The failure this catches: a screen builds an action bar, a shared
    /// helper then appends the application's navigation, and the verbs vanish
    /// with nothing anywhere reporting it.
    #[test]
    fn a_second_bottom_bar_is_reported_rather_than_swallowed() {
        let quiet = ScreenBuilder::new("one").action_bar([("save", "Save")]);
        assert!(quiet.warnings().is_empty(), "one bar warned about nothing");

        let two = ScreenBuilder::new("two")
            .action_bar([("save", "Save")])
            .nav_bar(0, [("a", "A"), ("b", "B")]);
        assert!(
            two.warnings().iter().any(|issue| matches!(
                issue.kind,
                LayoutIssueKind::CollectionTruncated {
                    collection: "bottom bar",
                    ..
                }
            )),
            "the action bar was replaced in silence: {:?}",
            two.warnings()
        );
    }

    /// A bare context, for exercising the request builders directly.
    fn context() -> Context {
        Context {
            commands: Vec::new(),
            next_task: 1,
            in_flight: 0,
            timers: BTreeSet::new(),
            offers: Offers::default(),
            metrics: DisplayMetrics::default(),
            colour_panel: false,
            retrying: Vec::new(),
            ..Context::default()
        }
    }

    #[test]
    fn a_grid_fills_every_row_the_panel_can_draw() {
        // The launcher holds twelve applications and a Clara draws three rows
        // of three. It shipped showing six, with four hundred pixels of paper
        // under them and the other six on a second page, for two reasons that
        // both came down to reserving room nobody was going to use: the row
        // gap was measured with the wider column gutter, and the page
        // position's strip was subtracted from a screen that draws no page
        // position.
        let context = context();
        let pages = context.paginate_tiles(12, TileShape::Square, true);
        assert_eq!(
            pages[0].len(),
            9,
            "a Clara's grid came back holding {} of its nine cells",
            pages[0].len()
        );

        // And the promise is kept: every cell of the page is drawn.
        let mut screen = ScreenBuilder::new("launcher").top_bar("Cobalt 1 of 2");
        screen = screen.tiles(
            pages[0]
                .iter()
                .map(|index| (format!("open-{index}"), format!("App {index}"), Glyph::App)),
        );
        let drawn = screen
            .build()
            .layout_with(&context.metrics, &Chrome::measuring(true))
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, kobo_ui::LayoutKind::Tile(..)))
            .count();
        assert_eq!(drawn, pages[0].len(), "the grid dropped what it was given");
    }

    /// A tick is not the application's answer, and a stopped clock stops.
    #[test]
    fn a_heartbeat_re_arms_itself_until_it_is_stopped() {
        let mut context = context();
        let mut clock = Heartbeat::every(5);
        assert!(!clock.is_running());
        clock.start(&mut context);
        let first = clock.task.expect("the clock armed a nap");
        assert!(clock.waited_words().is_empty(), "nothing has been waited");

        // Somebody else's task is left alone.
        assert!(!clock.on_task(&mut context, TaskId(first.0 + 99), &TaskOutcome::Cancelled));

        assert!(clock.on_task(&mut context, first, &TaskOutcome::Completed(Vec::new())));
        assert_eq!(clock.waited(), Duration::from_secs(5));
        let second = clock.task.expect("the clock re-armed");
        assert_ne!(second, first);
        assert!(clock.on_task(&mut context, second, &TaskOutcome::Completed(Vec::new())));
        assert_eq!(clock.waited_words(), "10 seconds so far");

        clock.stop(&mut context);
        assert!(!clock.is_running());
        assert_eq!(clock.waited(), Duration::ZERO);
        assert!(context
            .commands
            .iter()
            .any(|command| matches!(command, Command::Cancel(_))));
    }

    /// A cancelled nap is the runtime agreeing to stop, not a tick.
    #[test]
    fn a_cancelled_nap_does_not_re_arm_the_clock() {
        let mut context = context();
        let mut clock = Heartbeat::every(5);
        clock.start(&mut context);
        let task = clock.task.expect("the clock armed a nap");
        assert!(clock.on_task(&mut context, task, &TaskOutcome::Cancelled));
        assert!(!clock.is_running());
    }

    /// The default is the cadence, not the zero value.
    ///
    /// A clock left at `u32::default()` asks for a zero second sleep, which
    /// the runtime completes at once, which re-arms it: four hundred and fifty
    /// naps went out in the half minute this was live, and the application
    /// that held the clock never showed a single tick.
    #[test]
    fn a_missing_key_keeps_the_customer_facing_remedy() {
        let missing = Failure::of(TaskError::NoCredential);
        let said = missing.naming("elevenlabs");
        assert_eq!(said, "Add account details to connect this service.");

        // Naming a key is meaningless for a failure that had nothing to do
        // with one, so the sentence is left exactly as it was.
        let slow = Failure::of(TaskError::TimedOut);
        assert_eq!(slow.naming("elevenlabs"), slow.advice);
    }

    #[test]
    fn a_default_heartbeat_naps_for_a_sensible_time() {
        let mut context = context();
        let mut clock = Heartbeat::default();
        clock.start(&mut context);
        let napped = context
            .commands
            .iter()
            .filter_map(|command| match command {
                Command::Spawn {
                    work: Task::Sleep { seconds },
                    ..
                } => Some(*seconds),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(napped, vec![DEFAULT_HEARTBEAT_SECONDS]);
        const { assert!(DEFAULT_HEARTBEAT_SECONDS > 0) };
    }

    #[test]
    fn a_long_wait_is_spelled_in_minutes() {
        let mut clock = Heartbeat::every(5);
        clock.waited = 60;
        assert_eq!(clock.waited_words(), "1 min so far");
        clock.waited = 135;
        assert_eq!(clock.waited_words(), "2 min 15 s so far");
    }

    /// Runs a transfer against the real policy shelf until it stops.
    ///
    /// Not a stub. A chunking bug is an agreement between two sides, and a
    /// fake that agrees with the code under test proves only that the code
    /// agrees with itself.
    fn drive(
        shelf: &kobo_policy::shelf::Shelf,
        mut step: impl FnMut(&mut Context, Option<&StoreResult>) -> ShelfProgress,
    ) -> (ShelfProgress, usize) {
        let mut context = context();
        let mut progress = step(&mut context, None);
        let mut trips = 0;
        while matches!(progress, ShelfProgress::Moving { .. }) || trips == 0 {
            let Some(Command::Store(request)) = context.take_commands().pop() else {
                break;
            };
            trips += 1;
            assert!(trips < 10_000, "a transfer did not terminate");
            let result = shelf.handle(&request).expect("a shelf request");
            progress = step(&mut context, Some(&result));
            if !matches!(progress, ShelfProgress::Moving { .. }) {
                break;
            }
        }
        (progress, trips)
    }

    fn temporary_shelf() -> kobo_policy::shelf::Shelf {
        let root = std::env::temp_dir().join(format!(
            "kobo-sdk-shelf-{}-{:?}",
            std::process::id(),
            thread::current().id()
        ));
        let _ignored = std::fs::remove_dir_all(&root);
        kobo_policy::shelf::Shelf::new(root)
    }

    #[test]
    fn a_blob_larger_than_a_frame_survives_the_whole_round_trip() {
        // The case the shelf exists for: bigger than one message, so it can
        // only work if the cutting and the rejoining agree.
        let shelf = temporary_shelf();
        let book: Vec<u8> = (0..600_000u32).map(|index| (index % 251) as u8).collect();

        let mut upload = ShelfUpload::new("book.txt", book.clone());
        let (progress, trips) = drive(&shelf, |context, result| match result {
            None => {
                upload.start(context);
                ShelfProgress::Moving { done: 0, total: 0 }
            }
            Some(result) => upload.advance(context, result),
        });
        assert_eq!(progress, ShelfProgress::Done);
        assert_eq!(trips, 3, "600 kB took an unexpected number of round trips");

        let mut download = ShelfDownload::new("book.txt");
        let (progress, _) = drive(&shelf, |context, result| match result {
            None => {
                download.start(context);
                ShelfProgress::Moving { done: 0, total: 0 }
            }
            Some(result) => download.advance(context, result),
        });
        assert_eq!(progress, ShelfProgress::Done);
        assert_eq!(download.take(), book, "the book came back different");
    }

    #[test]
    fn an_empty_blob_still_finishes() {
        // Zero bytes is a real answer -- an empty file, a book that failed to
        // download -- and a loop written around "send until empty" hangs here.
        let shelf = temporary_shelf();
        let mut upload = ShelfUpload::new("empty.txt", Vec::new());
        let (progress, trips) = drive(&shelf, |context, result| match result {
            None => {
                upload.start(context);
                ShelfProgress::Moving { done: 0, total: 0 }
            }
            Some(result) => upload.advance(context, result),
        });
        assert_eq!(progress, ShelfProgress::Done);
        assert_eq!(trips, 1);

        let mut download = ShelfDownload::new("empty.txt");
        let (progress, _) = drive(&shelf, |context, result| match result {
            None => {
                download.start(context);
                ShelfProgress::Moving { done: 0, total: 0 }
            }
            Some(result) => download.advance(context, result),
        });
        assert_eq!(progress, ShelfProgress::Done);
        assert!(download.take().is_empty());
    }

    #[test]
    fn a_restarted_upload_replaces_what_the_first_attempt_left() {
        let shelf = temporary_shelf();
        let mut abandoned = ShelfUpload::new("book.txt", vec![b'x'; 300_000]);
        let mut context = context();
        abandoned.start(&mut context);
        if let Some(Command::Store(request)) = context.take_commands().pop() {
            let _ignored = shelf.handle(&request);
        }

        let mut upload = ShelfUpload::new("book.txt", b"the real one".to_vec());
        let (progress, _) = drive(&shelf, |context, result| match result {
            None => {
                upload.start(context);
                ShelfProgress::Moving { done: 0, total: 0 }
            }
            Some(result) => upload.advance(context, result),
        });
        assert_eq!(progress, ShelfProgress::Done);

        let mut download = ShelfDownload::new("book.txt");
        let (progress, _) = drive(&shelf, |context, result| match result {
            None => {
                download.start(context);
                ShelfProgress::Moving { done: 0, total: 0 }
            }
            Some(result) => download.advance(context, result),
        });
        assert_eq!(progress, ShelfProgress::Done);
        assert_eq!(download.take(), b"the real one");
    }

    #[test]
    fn a_download_of_something_that_is_not_there_fails_rather_than_returning_nothing() {
        // An empty Vec and a missing book must not look the same, or an
        // application shows a reader full of blank pages instead of an error.
        let shelf = temporary_shelf();
        let mut download = ShelfDownload::new("absent.txt");
        let (progress, _) = drive(&shelf, |context, result| match result {
            None => {
                download.start(context);
                ShelfProgress::Moving { done: 0, total: 0 }
            }
            Some(result) => download.advance(context, result),
        });
        assert_eq!(progress, ShelfProgress::Failed(StoreError::Missing));
    }

    #[test]
    fn a_transfer_that_has_received_nothing_reports_no_amount() {
        let nodes = |received, total| match ScreenBuilder::new("t")
            .transfer("Downloading", received, total)
            .build()
            .nodes
            .first()
            .expect("the transfer was built")
        {
            Node::Activity { transferred, .. } => *transferred,
            other => panic!("a transfer is an activity, not {other:?}"),
        };
        // Nothing has arrived and nothing is expected: there is no amount, so
        // none is claimed. "0 B" reads as a download that is going wrong.
        assert_eq!(nodes(0, None), None);
        // Once bytes are in, or once a total is known, the report is real.
        assert_eq!(nodes(512, None), Some((512, None)));
        assert_eq!(nodes(0, Some(2048)), Some((0, Some(2048))));
    }

    #[test]
    fn a_transfer_ignores_an_answer_that_is_not_its_own() {
        let mut context = context();
        let mut upload = ShelfUpload::new("mine.txt", b"x".to_vec());
        assert_eq!(
            upload.advance(
                &mut context,
                &StoreResult::ShelfWritten {
                    name: "theirs.txt".into(),
                    size: 1,
                }
            ),
            ShelfProgress::Elsewhere
        );
        assert_eq!(
            upload.advance(&mut context, &StoreResult::Keys(Vec::new())),
            ShelfProgress::Elsewhere
        );
        assert!(
            context.take_commands().is_empty(),
            "a transfer acted on somebody else's answer"
        );
    }

    #[test]
    fn shelf_transfers_reject_overshoot_and_a_changed_volume_before_appending() {
        let mut context = context();
        let mut upload = ShelfUpload::new("comic", b"abc".to_vec());
        upload.start(&mut context);
        assert_eq!(
            upload.advance(
                &mut context,
                &StoreResult::ShelfWritten {
                    name: "comic".into(),
                    size: 4
                }
            ),
            ShelfProgress::Failed(StoreError::Missing)
        );
        let mut download = ShelfDownload::new("comic");
        assert!(matches!(
            download.advance(
                &mut context,
                &StoreResult::ShelfRead {
                    name: "comic".into(),
                    offset: 0,
                    bytes: b"ab".to_vec(),
                    size: 4
                }
            ),
            ShelfProgress::Moving { .. }
        ));
        assert_eq!(
            download.advance(
                &mut context,
                &StoreResult::ShelfRead {
                    name: "comic".into(),
                    offset: 2,
                    bytes: b"cd".to_vec(),
                    size: 5
                }
            ),
            ShelfProgress::Failed(StoreError::Missing)
        );
        assert_eq!(download.bytes(), b"ab");
        assert_eq!(
            download.advance(
                &mut context,
                &StoreResult::ShelfRead {
                    name: "comic".into(),
                    offset: 2,
                    bytes: b"cde".to_vec(),
                    size: 4
                }
            ),
            ShelfProgress::Failed(StoreError::Missing)
        );
        assert_eq!(download.bytes(), b"ab");
    }

    #[test]
    fn a_download_refuses_a_piece_that_does_not_join_on() {
        // Splicing at the wrong offset yields a file that parses and is not
        // the file, which is the failure hardest to notice.
        let mut context = context();
        let mut download = ShelfDownload::new("book.txt");
        assert_eq!(
            download.advance(
                &mut context,
                &StoreResult::ShelfRead {
                    name: "book.txt".into(),
                    offset: 4096,
                    bytes: b"middle".to_vec(),
                    size: 9000,
                }
            ),
            ShelfProgress::Failed(StoreError::Missing)
        );
    }

    #[test]
    fn a_download_stops_at_its_ceiling_instead_of_filling_memory() {
        let mut context = context();
        let mut download = ShelfDownload::new("huge.txt").at_most(1024);
        assert_eq!(
            download.advance(
                &mut context,
                &StoreResult::ShelfRead {
                    name: "huge.txt".into(),
                    offset: 0,
                    bytes: vec![0; 16],
                    size: 40_000_000,
                }
            ),
            ShelfProgress::Failed(StoreError::TooFull)
        );
        assert!(context.take_commands().is_empty());
    }

    struct Example;

    impl KoboApp for Example {
        fn on_start(&mut self, context: &mut Context) {
            context.set_screen(Screen::new(
                1,
                vec![Node::Button {
                    id: NodeId(1),
                    action: ActionId(1),
                    label: "Tap".into(),
                    state: ControlState::Enabled,
                    emphasis: Emphasis::Normal,
                }],
            ));
        }

        fn on_action(&mut self, context: &mut Context, action: ActionId) {
            context.log(LogLevel::Info, format!("action {}", action.0));
        }
    }

    struct Tofu;

    impl KoboApp for Tofu {
        fn on_start(&mut self, context: &mut Context) {
            // An ideograph, and not a tick: neither face on the device carries
            // one, whereas the tick this used to say has been drawn from the
            // grid face ever since the interface face got somewhere to fall
            // back to. A label that comes out fine is not a label worth
            // failing a build over.
            context.set_screen(
                ScreenBuilder::new("tofu")
                    .button("ok", "Chosen \u{4e2d}")
                    .build(),
            );
        }

        fn on_action(&mut self, _context: &mut Context, _action: ActionId) {}
    }

    /// A character the face has no glyph for is an empty box on the panel, and
    /// the only place that is cheap to find out is here.
    #[cfg(all(debug_assertions, feature = "text"))]
    #[test]
    #[should_panic(expected = "which the installed face cannot draw")]
    fn a_screen_carrying_a_character_the_face_cannot_draw_fails_here() {
        AppRunner::new(Tofu).start();
    }

    #[test]
    fn an_unanswered_store_request_keeps_an_application_from_leaving() {
        struct Loader;

        impl KoboApp for Loader {
            fn on_start(&mut self, context: &mut Context) {
                context.store().load("items");
            }

            fn on_action(&mut self, _context: &mut Context, _action: ActionId) {}
        }

        let mut runner = AppRunner::new(Loader);
        assert!(matches!(runner.start().as_slice(), [Command::Store(_)]));
        // Nothing is outstanding by the device's reckoning, which is exactly
        // why a harness that only counted those closed the socket under a
        // runtime still holding an answer for it.
        assert_eq!(runner.outstanding_requests(), 0);
        assert_eq!(runner.outstanding_answers(), 1);
        runner.store_result(StoreResult::Loaded {
            key: "items".into(),
            value: None,
        });
        assert_eq!(runner.outstanding_answers(), 0);
    }

    #[test]
    fn a_preview_keeps_the_exact_place_and_only_requests_one_snapshot() {
        #[derive(Default)]
        struct Provider {
            place: String,
            calls: std::cell::Cell<usize>,
        }
        impl KoboApp for Provider {
            fn on_start(&mut self, _: &mut super::Context) {}
            fn on_action(&mut self, _: &mut super::Context, _: ActionId) {}
            fn on_open_place(&mut self, _: &mut super::Context, place: &str) {
                self.place = place.into();
            }
            fn home_display(&self) -> Option<super::HomeDisplay> {
                self.calls.set(self.calls.get() + 1);
                None
            }
        }
        let mut runner = AppRunner::new(Provider::default());
        runner.start();
        runner.lifecycle(Lifecycle::Background);
        assert_eq!(runner.app().calls.get(), 0);
        let (_, id) = kobo_protocol::place_in("lichess#preview:puzzle-42".into());
        runner.open_document(id.unwrap());
        assert_eq!(runner.app().place, "puzzle-42");
        runner.lifecycle(Lifecycle::Background);
        runner.lifecycle(Lifecycle::Background);
        assert_eq!(runner.app().calls.get(), 1);
        assert!(kobo_protocol::place_in("lichess#preview:../bad".into())
            .1
            .is_none());
    }

    #[test]
    fn a_failed_display_save_is_retried_without_telling_the_app_its_work_failed() {
        struct Provider;
        impl KoboApp for Provider {
            fn on_start(&mut self, _: &mut super::Context) {}
            fn on_action(&mut self, _: &mut super::Context, _: ActionId) {}
            fn on_save(&mut self, _: &mut super::Context, key: &str, _: super::StoreResult) {
                panic!("unexpected app save {key}");
            }
            fn home_display(&self) -> Option<super::HomeDisplay> {
                Some(super::HomeDisplay::new("Tasks", "3 open", ""))
            }
        }
        let mut runner = AppRunner::new(Provider);
        runner.start();
        assert!(runner.lifecycle(Lifecycle::Background).is_empty());
        runner.open_document("place:home-display".into());
        let first = runner.lifecycle(Lifecycle::Background);
        assert!(
            matches!(first.as_slice(), [Command::Store(super::StoreRequest::Save { key, .. })] if key == super::on_home::DISPLAY)
        );
        runner.store_result(super::StoreResult::Denied(super::StoreError::TooFull));
        runner.open_document(format!("place:{}", super::on_home::REQUEST));
        assert_eq!(runner.lifecycle(Lifecycle::Background), first);
        runner.store_result(super::StoreResult::Saved {
            key: super::on_home::DISPLAY.into(),
        });
        runner.open_document(format!("place:{}", super::on_home::REQUEST));
        assert!(runner.lifecycle(Lifecycle::Background).is_empty());
        assert_eq!(runner.outstanding_answers(), 0);
    }

    #[test]
    fn every_visit_to_a_running_app_shows_home_what_it_has_become() {
        #[derive(Default)]
        struct Tasks(usize);
        impl KoboApp for Tasks {
            fn on_start(&mut self, _: &mut super::Context) {}
            fn on_action(&mut self, _: &mut super::Context, _: ActionId) {
                self.0 += 1;
            }
            fn home_display(&self) -> Option<super::HomeDisplay> {
                Some(super::HomeDisplay::new(
                    "Tasks",
                    format!("{} open", self.0),
                    "",
                ))
            }
        }
        let mut runner = AppRunner::new(Tasks::default());
        runner.start();
        for changes in [1, 1, 0] {
            runner.lifecycle(Lifecycle::Foreground);
            for _ in 0..changes {
                runner.action(action_id("add"));
            }
            let commands = runner.lifecycle(Lifecycle::Background);
            assert_eq!(commands.len(), changes, "{commands:?}");
        }
    }

    #[test]
    fn runner_collects_lifecycle_commands() {
        let mut runner = AppRunner::new(Example);
        assert!(matches!(runner.start().as_slice(), [Command::SetScreen(_)]));
        assert!(runner.start().is_empty());
        assert!(matches!(
            runner.action(ActionId(9)).as_slice(),
            [Command::Log { .. }]
        ));
    }

    #[test]
    fn builder_uses_stable_nodes_and_action_names() {
        let builder = ScreenBuilder::new("hello")
            .heading("Hello, Kobo")
            .text("A dependency-free app")
            .button("close", "Close");
        assert_eq!(builder.action("close"), Some(action_id("close")));
        let screen = builder.build();
        assert_eq!(screen.id, ScreenBuilder::new("hello").build().id);
        assert_eq!(
            screen.nodes.iter().map(Node::id).collect::<Vec<_>>(),
            vec![NodeId(1), NodeId(2), NodeId(3)]
        );
        assert!(matches!(
            screen.nodes.last(),
            Some(Node::Button { action, .. }) if *action == action_id("close")
        ));
    }

    #[test]
    fn navigator_keeps_a_root_and_supports_push_replace_and_reset() {
        let mut navigation = Navigator::new("home");
        assert_eq!(navigation.current(), &"home");
        assert!(!navigation.back());
        navigation.push("details");
        navigation.replace("confirmation");
        assert_eq!(navigation.depth(), 2);
        assert_eq!(navigation.current(), &"confirmation");
        assert!(navigation.back());
        assert_eq!(navigation.current(), &"home");
        navigation.reset("library");
        assert_eq!(navigation.current(), &"library");
        assert!(!navigation.can_go_back());
    }

    #[test]
    fn standard_states_and_confirmations_have_consistent_structure() {
        let state = ScreenBuilder::new("offline")
            .offline_state("Reconnect, then try again.")
            .button("retry", "Try again")
            .build();
        // A splash and nothing above it. A banner here would be a second,
        // vaguer report of the event the splash already names.
        assert!(matches!(state.nodes.first(), Some(Node::Splash { .. })));
        assert!(
            !state
                .nodes
                .iter()
                .any(|node| matches!(node, Node::Banner { .. })),
            "a whole-screen state reports once"
        );
        // A splash rather than a heading: the title is centred in the room
        // that is left, and the button chained after it still lands under it.
        assert!(state
            .nodes
            .iter()
            .any(|node| matches!(node, Node::Splash { title, .. } if title == "You're offline")));
        assert!(matches!(state.nodes.last(), Some(Node::Button { .. })));

        let confirmation = ScreenBuilder::new("delete")
            .confirmation(
                "Delete this note?",
                "This cannot be undone.",
                DialogAction::new("delete", "Delete"),
                DialogAction::new("cancel", "Cancel").disabled(true),
            )
            .build();
        let states = confirmation
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::Button { state, .. } => Some(*state),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(states, vec![ControlState::Enabled, ControlState::Disabled]);
    }

    #[test]
    fn application_metadata_builds_launcher_tiles_with_image_fallbacks() {
        const APP: AppMetadata = AppMetadata::new(
            "notes",
            "Notes",
            "Write without distraction.",
            AppIcon::picture(TilePicture::new(PictureHandle(8), 128, 128), Glyph::Note),
        );
        let screen = ScreenBuilder::new("apps").apps([APP]).build();
        let Node::TileGrid { tiles, .. } = &screen.nodes[0] else {
            panic!("metadata did not produce a tile grid");
        };
        assert_eq!(tiles[0].action, action_id(APP.id));
        assert_eq!(tiles[0].label, APP.display_name);
        assert_eq!(tiles[0].glyph, Glyph::Note);
        assert_eq!(
            tiles[0].picture,
            Some(TilePicture::new(PictureHandle(8), 128, 128))
        );
    }

    #[test]
    fn contextual_tiles_register_primary_and_visible_secondary_actions() {
        let builder = ScreenBuilder::new("tiles").contextual_tiles(
            TileShape::Card,
            [("open", "Reader", Glyph::Reader, "details")],
        );
        assert_eq!(builder.action("open"), Some(action_id("open")));
        assert_eq!(builder.action("details"), Some(action_id("details")));
        let screen = builder.build();
        let Node::TileGrid { tiles, .. } = &screen.nodes[0] else {
            panic!("contextual tiles did not produce a tile grid");
        };
        assert_eq!(tiles[0].action, action_id("open"));
        assert_eq!(tiles[0].menu, Some(action_id("details")));
    }

    #[test]
    fn checked_build_reports_collection_items_it_had_to_drop() {
        let builder = ScreenBuilder::new("choice").choose(
            "Pick one",
            (0..=MAX_CHOICE_OPTIONS).map(|index| {
                let name = format!("option-{index}");
                (name, format!("Option {index}"))
            }),
        );
        assert!(builder.warnings().iter().any(|issue| matches!(
            issue.kind,
            LayoutIssueKind::CollectionTruncated {
                collection: "choice options",
                ..
            }
        )));
        assert!(builder.build_checked().is_err());
    }

    #[test]
    fn action_ids_are_name_deterministic() {
        assert_eq!(action_id("increment"), action_id("increment"));
        assert_ne!(action_id("increment"), action_id("close"));
    }

    fn welcome(version: u8, request_id: u32) -> Frame {
        Frame {
            version,
            request_id,
            message: Message::Welcome {
                colour_panel: false,
                plays_audio: true,
                width: 1072,
                height: 1448,
                pixels_per_inch: 300,
                text_scale: kobo_ui::TextScale::Default,
            },
        }
    }

    #[test]
    fn client_handshake_rejects_a_different_screen_format() {
        let (client, mut daemon) = channel::pair().expect("socket pair");
        kobo_protocol::write_to(&mut daemon, &welcome(kobo_protocol::VERSION, 1)).expect("welcome");
        assert!(matches!(
            Client::from_stream_at(client, "counter", SWEEP_VERSION),
            Err(ClientError::UnexpectedMessage)
        ));
    }

    #[test]
    fn client_handshake_and_screen_delivery() {
        check_client_delivery(kobo_protocol::VERSION);
        check_client_delivery(SWEEP_VERSION);
    }

    fn check_client_delivery(version: u8) {
        let (client_stream, mut daemon_stream) = channel::pair().expect("socket pair");
        let daemon = thread::spawn(move || {
            let hello = kobo_protocol::read_from(&mut daemon_stream).expect("hello");
            assert_eq!(hello.version, version);
            assert!(matches!(hello.message, Message::Hello { .. }));
            kobo_protocol::write_to(&mut daemon_stream, &welcome(version, hello.request_id))
                .expect("welcome");
            let screen = kobo_protocol::read_from(&mut daemon_stream).expect("screen");
            assert_eq!(screen.version, version);
            assert!(matches!(screen.message, Message::SetScreen(_)));
        });
        let mut client = if version == kobo_protocol::VERSION {
            Client::from_stream(client_stream, "counter")
        } else {
            Client::from_stream_at(client_stream, "counter", version)
        }
        .expect("connect");
        assert_eq!(client.metrics(), kobo_ui::CLARA_BW_METRICS);
        client
            .send_commands([Command::SetScreen(
                ScreenBuilder::new("counter").heading("Counter").build(),
            )])
            .expect("send screen");
        daemon.join().expect("daemon");
    }

    #[test]
    fn client_transparently_chunks_a_full_width_picture() {
        let (client_stream, mut daemon_stream) = channel::pair().expect("socket pair");
        let daemon = thread::spawn(move || {
            let hello = kobo_protocol::read_from(&mut daemon_stream).expect("hello");
            kobo_protocol::write_to(
                &mut daemon_stream,
                &welcome(kobo_protocol::VERSION, hello.request_id),
            )
            .expect("welcome");

            assert!(matches!(
                kobo_protocol::read_from(&mut daemon_stream)
                    .expect("begin")
                    .message,
                Message::BeginPicture {
                    handle: PictureHandle(9),
                    width: 1072,
                    height: 1448,
                    format: PictureFormat::Grey,
                }
            ));
            let expected = 1072_usize * 1448;
            let mut received = 0;
            while received < expected {
                let Message::PictureChunk {
                    handle,
                    offset,
                    pixels,
                } = kobo_protocol::read_from(&mut daemon_stream)
                    .expect("chunk")
                    .message
                else {
                    panic!("expected a picture chunk");
                };
                assert_eq!(handle, PictureHandle(9));
                assert_eq!(usize::try_from(offset).expect("offset"), received);
                assert!(pixels.len() <= MAX_PICTURE_CHUNK_BYTES);
                received += pixels.len();
            }
            assert!(matches!(
                kobo_protocol::read_from(&mut daemon_stream)
                    .expect("commit")
                    .message,
                Message::CommitPicture {
                    handle: PictureHandle(9)
                }
            ));
        });
        let mut client = Client::from_stream(client_stream, "gallery").expect("connect");
        client
            .send_commands([Command::PutPicture {
                handle: PictureHandle(9),
                width: 1072,
                height: 1448,
                format: PictureFormat::Grey,
                pixels: vec![127; 1072 * 1448],
            }])
            .expect("upload");
        daemon.join().expect("daemon");
    }

    #[test]
    fn a_colour_picture_is_checked_at_three_bytes_a_pixel() {
        let mut context = Context {
            commands: Vec::new(),
            next_task: 1,
            in_flight: 0,
            timers: BTreeSet::new(),
            offers: Offers::default(),
            metrics: CLARA_BW_METRICS,
            colour_panel: false,
            retrying: Vec::new(),
            ..Context::default()
        };
        assert!(context
            .put_colour_picture(PictureHandle(1), 2, 2, vec![0; 4])
            .is_none());
        assert!(context
            .put_picture(PictureHandle(1), 2, 2, vec![0; 12])
            .is_none());
        let placed = context
            .put_colour_picture(PictureHandle(1), 2, 2, vec![0; 12])
            .expect("sized correctly");
        assert_eq!(placed, TilePicture::new(PictureHandle(1), 2, 2));
        assert!(matches!(
            context.commands.last(),
            Some(Command::PutPicture {
                format: PictureFormat::Rgb,
                ..
            })
        ));
        // Two Clara panels of grey fit the byte bound; two of colour do not.
        assert!(context
            .put_picture(PictureHandle(2), 1072, 1448 * 2, vec![0; 1072 * 1448 * 2])
            .is_some());
        assert!(context
            .put_colour_picture(PictureHandle(2), 1072, 1448 * 2, vec![0; 1072 * 1448 * 6])
            .is_none());
    }
}

#[cfg(test)]
mod task_tests {
    use super::*;

    #[derive(Default)]
    struct Spawner {
        outcomes: Vec<(TaskId, TaskOutcome)>,
        spawn_on_action: bool,
    }

    impl KoboApp for Spawner {
        fn on_start(&mut self, context: &mut Context) {
            context.spawn(Task::Sleep { seconds: 1 });
        }

        fn on_action(&mut self, context: &mut Context, _action: ActionId) {
            if self.spawn_on_action {
                context.spawn(Task::Sleep { seconds: 1 });
            }
        }

        fn on_task(&mut self, _context: &mut Context, task: TaskId, outcome: TaskOutcome) {
            self.outcomes.push((task, outcome));
        }
    }

    fn spawned(commands: &[Command]) -> Vec<TaskId> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::Spawn { task, .. } => Some(*task),
                _ => None,
            })
            .collect()
    }

    /// An application that asks for one retryable fetch and records what it is
    /// told, so a test can assert on what reached it and, more importantly,
    /// what did not.
    #[derive(Default)]
    struct Fetcher {
        asked: Option<TaskId>,
        outcomes: Vec<(TaskId, TaskOutcome)>,
        cancel_on_action: bool,
    }

    impl Fetcher {
        fn work() -> Task {
            Task::Fetch {
                url: "https://example.invalid/feed".into(),
                offset: 0,
                max_bytes: 1024,
                credential: None,
                headers: Vec::new(),
            }
        }
    }

    impl KoboApp for Fetcher {
        fn on_start(&mut self, context: &mut Context) {
            self.asked = context.spawn_retrying(Self::work());
        }

        fn on_action(&mut self, context: &mut Context, _action: ActionId) {
            if self.cancel_on_action {
                if let Some(task) = self.asked {
                    context.cancel(task);
                }
            }
        }

        fn on_task(&mut self, _context: &mut Context, task: TaskId, outcome: TaskOutcome) {
            self.outcomes.push((task, outcome));
        }
    }

    fn spawned_work(commands: &[Command]) -> Vec<(TaskId, Task)> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::Spawn { task, work } => Some((*task, work.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn update_failure_is_reported_without_an_invisible_retry() {
        struct Updater {
            method: UpdateMethod,
            outcomes: Vec<TaskOutcome>,
        }
        impl KoboApp for Updater {
            fn on_start(&mut self, context: &mut Context) {
                context.spawn_retrying(Task::Update {
                    method: self.method,
                    url: "https://example.invalid/entry/7".into(),
                    body: "{}".into(),
                    content_type: "application/json".into(),
                    credential: None,
                    headers: Vec::new(),
                    max_bytes: 1024,
                });
            }
            fn on_action(&mut self, _: &mut Context, _: ActionId) {}
            fn on_task(&mut self, _: &mut Context, _: TaskId, outcome: TaskOutcome) {
                self.outcomes.push(outcome);
            }
        }
        for method in [UpdateMethod::Put, UpdateMethod::Patch] {
            let mut runner = AppRunner::new(Updater {
                method,
                outcomes: Vec::new(),
            });
            let first = spawned_work(&runner.start());
            assert_eq!(first.len(), 1);
            let outcome = TaskOutcome::Failed(TaskError::Unreachable);
            assert!(spawned_work(&runner.task_outcome(first[0].0, outcome.clone())).is_empty());
            assert_eq!(runner.app().outcomes, vec![outcome]);
        }
    }

    /// Starts one request through `spawn_retrying`, fails it, and answers what
    /// the runtime was asked for next and how much was reported.
    fn failed_once(work: &Task) -> (Vec<(TaskId, Task)>, usize) {
        struct Asker {
            work: Option<Task>,
            reported: usize,
        }
        impl KoboApp for Asker {
            fn on_start(&mut self, context: &mut Context) {
                context.spawn_retrying(self.work.take().expect("one request"));
            }
            fn on_action(&mut self, _: &mut Context, _: ActionId) {}
            fn on_task(&mut self, _: &mut Context, _: TaskId, _: TaskOutcome) {
                self.reported += 1;
            }
        }
        let mut runner = AppRunner::new(Asker {
            work: Some(work.clone()),
            reported: 0,
        });
        let first = spawned_work(&runner.start());
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].1, *work);
        let next = spawned_work(
            &runner.task_outcome(first[0].0, TaskOutcome::Failed(TaskError::Unreachable)),
        );
        (next, runner.app().reported)
    }

    fn framed(header: &str, body: String) -> Task {
        Task::Post {
            url: "https://example.invalid/sign-in".into(),
            body,
            content_type: kobo_net::exchanged::REQUEST_TYPE.into(),
            credential: None,
            headers: vec![Header {
                name: header.into(),
                value: "framed".into(),
            }],
            max_bytes: 1024,
        }
    }

    #[test]
    fn a_framed_request_is_tried_again_only_when_its_method_may_repeat() {
        for (verb, repeats) in [
            (kobo_net::Verb::Get, true),
            (kobo_net::Verb::Head, true),
            (kobo_net::Verb::Options, true),
            (kobo_net::Verb::Post, false),
            (kobo_net::Verb::Put, false),
            (kobo_net::Verb::Patch, false),
            (kobo_net::Verb::Delete, false),
        ] {
            let frame = kobo_net::Asking {
                verb,
                headers: Vec::new(),
                body: "",
            }
            .framed()
            .expect("a frame");
            for header in ["x-cobalt-exchange", "X-Cobalt-Exchange"] {
                let work = framed(header, frame.clone());
                let (next, reported) = failed_once(&work);
                if repeats {
                    assert!(matches!(next[..], [(_, Task::Sleep { .. })]), "{verb:?}");
                    assert_eq!(reported, 0, "{verb:?} was reported too early");
                } else {
                    assert!(next.is_empty(), "{verb:?} was sent again");
                    assert_eq!(reported, 1, "{verb:?} was not reported");
                }
            }
        }
    }

    #[test]
    fn a_frame_that_cannot_be_read_is_not_tried_again() {
        for body in ["", "GET / HTTP/1.1", "\0Cobalt-Request get\n\n"] {
            let (next, reported) = failed_once(&framed("x-cobalt-exchange", body.into()));
            assert!(next.is_empty(), "{body:?} was sent again");
            assert_eq!(reported, 1);
        }
    }

    #[test]
    fn a_plain_post_is_still_tried_again() {
        // What applications send this way today asks a question. Taking the
        // second attempt from them would bring back the failure this is for.
        let Task::Post {
            url,
            body,
            credential,
            max_bytes,
            ..
        } = framed("x", "{}".into())
        else {
            unreachable!()
        };
        let (next, reported) = failed_once(&Task::Post {
            url,
            body,
            content_type: "application/json".into(),
            credential,
            headers: Vec::new(),
            max_bytes,
        });
        assert!(matches!(next[..], [(_, Task::Sleep { .. })]));
        assert_eq!(reported, 0);
    }

    #[test]
    fn a_retryable_failure_naps_and_tries_again_without_telling_the_application() {
        // The radio powers down when idle. The first request after a while
        // sitting on a page fails while the interface comes up and succeeds
        // moments later, so reporting that first failure would tell the reader
        // they are offline at the moment they are not.
        let mut runner = AppRunner::new(Fetcher::default());
        let first = spawned_work(&runner.start());
        assert_eq!(first.len(), 1);
        let held = first[0].0;

        let nap = spawned_work(&runner.task_outcome(held, TaskOutcome::Failed(TaskError::Offline)));
        assert_eq!(
            nap,
            vec![(
                TaskId(2),
                Task::Sleep {
                    seconds: RETRY_DELAY_SECONDS
                }
            )]
        );
        assert!(runner.app().outcomes.is_empty(), "the failure was reported");

        let again =
            spawned_work(&runner.task_outcome(TaskId(2), TaskOutcome::Completed(Vec::new())));
        assert_eq!(again, vec![(TaskId(3), Fetcher::work())]);
        assert!(runner.app().outcomes.is_empty());
    }

    #[test]
    fn a_second_attempt_reports_under_the_identifier_the_application_holds() {
        // Otherwise every application would have to keep a set of identifiers
        // rather than one, and match an answer it never asked for.
        let mut runner = AppRunner::new(Fetcher::default());
        runner.start();
        let held = runner.app().asked.expect("asked");
        runner.task_outcome(held, TaskOutcome::Failed(TaskError::Offline));
        runner.task_outcome(TaskId(2), TaskOutcome::Completed(Vec::new()));
        runner.task_outcome(TaskId(3), TaskOutcome::Completed(b"ok".to_vec()));
        let outcomes = &runner.app().outcomes;
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].0, held);
        assert!(matches!(
            outcomes[0].1,
            TaskOutcome::Completed(ref body) if body == b"ok"
        ));
    }

    #[test]
    fn a_second_failure_is_reported_rather_than_retried_forever() {
        let mut runner = AppRunner::new(Fetcher::default());
        runner.start();
        let held = runner.app().asked.expect("asked");
        runner.task_outcome(held, TaskOutcome::Failed(TaskError::Offline));
        runner.task_outcome(TaskId(2), TaskOutcome::Completed(Vec::new()));
        let commands = runner.task_outcome(TaskId(3), TaskOutcome::Failed(TaskError::Offline));
        assert!(spawned_work(&commands).is_empty(), "retried a third time");
        assert_eq!(runner.app().outcomes.len(), 1);
        assert!(matches!(
            runner.app().outcomes[0].1,
            TaskOutcome::Failed(TaskError::Offline)
        ));
    }

    #[test]
    fn a_failure_a_second_attempt_cannot_survive_is_reported_at_once() {
        // A refused permission is not going to change, and a reader watching a
        // spinner is owed an answer rather than a wait for the same no.
        let mut runner = AppRunner::new(Fetcher::default());
        runner.start();
        let held = runner.app().asked.expect("asked");
        let commands = runner.task_outcome(held, TaskOutcome::Failed(TaskError::Denied));
        assert!(spawned_work(&commands).is_empty());
        assert_eq!(runner.app().outcomes.len(), 1);
    }

    #[test]
    fn retrying_holds_one_slot_rather_than_two() {
        let mut runner = AppRunner::new(Fetcher::default());
        runner.start();
        let held = runner.app().asked.expect("asked");
        runner.task_outcome(held, TaskOutcome::Failed(TaskError::Offline));
        runner.task_outcome(TaskId(2), TaskOutcome::Completed(Vec::new()));
        assert_eq!(runner.in_flight, 1);
        runner.task_outcome(TaskId(3), TaskOutcome::Completed(Vec::new()));
        assert_eq!(runner.in_flight, 0);
    }

    #[test]
    fn cancelling_reaches_the_attempt_actually_in_the_air() {
        // The application names the task it was given. The runtime is holding
        // a different identifier once a second attempt has started, so an
        // untranslated cancel would name nothing and the fetch would run on.
        let mut runner = AppRunner::new(Fetcher {
            cancel_on_action: true,
            ..Fetcher::default()
        });
        runner.start();
        let held = runner.app().asked.expect("asked");
        runner.task_outcome(held, TaskOutcome::Failed(TaskError::Offline));
        runner.task_outcome(TaskId(2), TaskOutcome::Completed(Vec::new()));
        let commands = runner.action(ActionId(1));
        assert!(
            commands.contains(&Command::Cancel(TaskId(3))),
            "cancelled the wrong task: {commands:?}"
        );
    }

    #[test]
    fn cancelling_during_the_nap_stops_it_rather_than_retrying_anyway() {
        let mut runner = AppRunner::new(Fetcher {
            cancel_on_action: true,
            ..Fetcher::default()
        });
        runner.start();
        let held = runner.app().asked.expect("asked");
        runner.task_outcome(held, TaskOutcome::Failed(TaskError::Offline));
        let commands = runner.action(ActionId(1));
        assert!(commands.contains(&Command::Cancel(TaskId(2))));
        let after = runner.task_outcome(TaskId(2), TaskOutcome::Cancelled);
        assert!(spawned_work(&after).is_empty(), "retried a cancelled fetch");
        assert_eq!(runner.app().outcomes, vec![(held, TaskOutcome::Cancelled)]);
    }

    #[test]
    fn joining_wifi_opens_settings_without_troubling_the_application() {
        // The application never sees the action and never names the settings
        // application, which is the whole point of the reserved name.
        let mut runner = AppRunner::new(Spawner {
            spawn_on_action: true,
            ..Spawner::default()
        });
        runner.start();
        let commands = runner.action(action_id(JOIN_WIFI));
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, Command::Launch(name) if name == "settings")),
            "join Wi-Fi did not open settings: {commands:?}"
        );
        assert!(
            spawned(&commands).is_empty(),
            "the application was handed an action it should never see"
        );
    }

    #[test]
    fn an_offline_failure_offers_the_radio_as_well_as_a_retry() {
        let screen = ScreenBuilder::new("t")
            .failure_state(Failure::of(TaskError::Offline), "refresh")
            .build();
        let names: Vec<ActionId> = button_actions(&screen);
        assert!(names.contains(&action_id(JOIN_WIFI)), "{names:?}");
        assert!(names.contains(&action_id("refresh")), "{names:?}");
    }

    #[test]
    fn a_failure_that_will_not_come_right_offers_nothing() {
        // Denied is not retryable, so a Try again would fail identically and a
        // control that cannot help is worse than no control.
        let screen = ScreenBuilder::new("t")
            .failure_state(Failure::of(TaskError::Denied), "refresh")
            .build();
        assert!(button_actions(&screen).is_empty());
    }

    #[test]
    fn a_retryable_failure_that_is_not_the_network_offers_only_a_retry() {
        let screen = ScreenBuilder::new("t")
            .failure_state(Failure::of(TaskError::TimedOut), "refresh")
            .build();
        assert_eq!(button_actions(&screen), vec![action_id("refresh")]);
    }

    /// Every button on a screen, however deeply a band has nested it.
    fn button_actions(screen: &Screen) -> Vec<ActionId> {
        fn walk(nodes: &[Node], found: &mut Vec<ActionId>) {
            for node in nodes {
                match node {
                    Node::Button { action, .. } => found.push(*action),
                    Node::Band { slots, .. } => {
                        for slot in slots {
                            walk(&slot.nodes, found);
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut found = Vec::new();
        walk(&screen.nodes, &mut found);
        found
    }

    #[test]
    fn plain_spawn_is_left_alone() {
        // Only work handed over through spawn_retrying is tried twice.
        let mut runner = AppRunner::new(Spawner::default());
        let held = spawned(&runner.start())[0];
        let commands = runner.task_outcome(held, TaskOutcome::Failed(TaskError::Offline));
        assert!(spawned_work(&commands).is_empty());
        assert_eq!(runner.app().outcomes.len(), 1);
    }

    #[test]
    fn task_identifiers_stay_unique_across_separate_callbacks() {
        // A fresh Context is built for every callback. With the counters living
        // there, the second callback to spawn work handed out an identifier
        // already in use, and the two tasks would have reported back as one.
        let mut runner = AppRunner::new(Spawner {
            spawn_on_action: true,
            ..Spawner::default()
        });
        let first = spawned(&runner.start());
        let second = spawned(&runner.action(ActionId(1)));
        let third = spawned(&runner.action(ActionId(2)));
        assert_eq!(first, vec![TaskId(1)]);
        assert_eq!(second, vec![TaskId(2)]);
        assert_eq!(third, vec![TaskId(3)]);
    }

    #[test]
    fn work_in_flight_is_capped_rather_than_queued_without_limit() {
        struct Greedy(usize);
        impl KoboApp for Greedy {
            fn on_start(&mut self, context: &mut Context) {
                for _ in 0..MAX_TASKS_IN_FLIGHT + 5 {
                    if context.spawn(Task::Sleep { seconds: 1 }).is_some() {
                        self.0 += 1;
                    }
                }
            }
            fn on_action(&mut self, _context: &mut Context, _action: ActionId) {}
        }
        let mut runner = AppRunner::new(Greedy(0));
        let commands = runner.start();
        assert_eq!(spawned(&commands).len(), MAX_TASKS_IN_FLIGHT);
        assert_eq!(runner.app().0, MAX_TASKS_IN_FLIGHT);
    }

    /// Starts whatever it is told to, and keeps what became of it.
    struct Reader {
        many: bool,
        works: Vec<Task>,
        started: Vec<Option<TaskId>>,
        ended: Vec<TaskId>,
    }

    impl KoboApp for Reader {
        fn fetches_many_files(&self) -> bool {
            self.many
        }
        fn on_start(&mut self, _context: &mut Context) {}
        fn on_action(&mut self, context: &mut Context, _action: ActionId) {
            for work in self.works.drain(..) {
                self.started.push(context.spawn_retrying(work));
            }
        }
        fn on_task(&mut self, _context: &mut Context, task: TaskId, _outcome: TaskOutcome) {
            self.ended.push(task);
        }
    }

    fn file(max_bytes: u32) -> Task {
        Task::Fetch {
            url: "https://example.org/program.js".into(),
            offset: 0,
            max_bytes,
            credential: None,
            headers: Vec::new(),
        }
    }

    fn reader(offers: Offers) -> AppRunner<Reader> {
        let app = Reader {
            many: true,
            works: Vec::new(),
            started: Vec::new(),
            ended: Vec::new(),
        };
        AppRunner::new(app).offered(offers)
    }

    #[test]
    fn an_application_with_many_files_gets_what_the_runtime_offers_and_timers_beside_it() {
        let mut runner = reader(Offers::HERE);
        let nap = || Task::Sleep { seconds: 1 };
        runner.app_mut().works = [vec![nap(); 4], vec![file(100); 12]].concat();
        let commands = runner.action(ActionId(1));
        assert_eq!(spawned(&commands).len(), 16);
        assert_eq!(runner.tasks_in_flight(), 12);
        // No fifth timer without a place, and no place is left.
        runner.app_mut().works = vec![nap(), file(100)];
        assert!(spawned(&runner.action(ActionId(1))).is_empty());
        // A timer that ends leaves room for a timer and not for a file.
        let timer = runner.app().started[0].expect("started");
        runner.task_outcome(timer, TaskOutcome::Completed(Vec::new()));
        assert_eq!(runner.tasks_in_flight(), 12);
        runner.app_mut().works = vec![file(100), nap()];
        assert_eq!(spawned(&runner.action(ActionId(1))).len(), 1);
        // A file that ends leaves room for a file.
        let first = runner.app().started[4].expect("started");
        runner.task_outcome(first, TaskOutcome::Completed(Vec::new()));
        assert_eq!(runner.tasks_in_flight(), 11);
        assert_eq!(runner.app().ended, [timer, first]);
    }

    #[test]
    fn a_runtime_that_offers_nothing_is_asked_for_nothing_new() {
        let mut runner = reader(Offers::default());
        let mut works = vec![Task::Sleep { seconds: 1 }];
        works.extend(vec![file(10_000_000); 9]);
        runner.app_mut().works = works;
        let commands = runner.action(ActionId(1));
        let works = spawned_work(&commands);
        assert_eq!(works.len(), MAX_TASKS_IN_FLIGHT);
        for (_, work) in &works[1..] {
            let Task::Fetch {
                max_bytes, headers, ..
            } = work
            else {
                panic!("not a fetch: {work:?}");
            };
            assert_eq!(*max_bytes, MAX_TASK_BYTES_U32);
            assert!(headers.is_empty(), "an older runtime refuses {headers:?}");
        }
    }

    #[test]
    fn a_long_address_goes_only_to_a_runtime_that_takes_it() {
        let at = |length: usize| {
            let mut work = file(100);
            if let Task::Fetch { url, .. } = &mut work {
                *url = format!("{url}?{}", "a".repeat(length - url.len() - 1));
            }
            work
        };
        for (offers, longest) in [
            (Offers::HERE, MAX_TASK_URL_LEN),
            (Offers::default(), MAX_URL_LEN),
        ] {
            let mut runner = reader(offers);
            assert_eq!(runner.context().longest_address(), longest);
            assert!(!runner.context().can_send(&at(longest + 1)));
            // The one that is refused takes no place from the others.
            runner.app_mut().works = vec![at(longest + 1), at(longest)];
            let commands = runner.action(ActionId(1));
            assert_eq!(spawned_work(&commands).len(), 1);
            assert_eq!(runner.tasks_in_flight(), 1);
            assert!(runner.app().started[0].is_none());
        }
        // It is there without asking for anything, and nothing else is.
        let mut plain = reader(Offers::HERE);
        plain.app_mut().many = false;
        let offers = offers_for(plain.app(), Offers::HERE);
        assert_eq!(offers.address, MAX_TASK_URL_LEN);
        let plain = Offers::default();
        assert_eq!((offers.tasks, offers.answer), (plain.tasks, plain.answer));
    }

    #[test]
    fn a_long_answer_is_asked_for_by_name_also_the_second_time() {
        let mut runner = reader(Offers::HERE);
        runner.app_mut().works = vec![file(u32::MAX), file(100)];
        let commands = runner.action(ActionId(1));
        let check = |work: &Task, large: bool| {
            let Task::Fetch {
                max_bytes, headers, ..
            } = work
            else {
                panic!("not a fetch: {work:?}");
            };
            assert_eq!(headers.len(), usize::from(large));
            assert_eq!(*max_bytes, if large { Offers::HERE.answer } else { 100 });
        };
        let works = spawned_work(&commands);
        check(&works[0].1, true);
        check(&works[1].1, false);
        let first = runner.app().started[0].expect("started");
        let failed = TaskOutcome::Failed(TaskError::Unreachable);
        let nap = spawned(&runner.task_outcome(first, failed))[0];
        let again = runner.task_outcome(nap, TaskOutcome::Completed(Vec::new()));
        check(&spawned_work(&again)[0].1, true);
        assert_eq!(runner.tasks_in_flight(), 2);
    }

    #[test]
    fn a_framed_request_may_have_a_long_answer_and_address_only_where_both_are_taken() {
        for offers in [Offers::HERE, Offers::default()] {
            let mut runner = reader(offers);
            let works = ["x-cobalt-exchange", "accept"].map(|name| {
                let mut work = framed(name, String::new());
                if let Task::Post { url, max_bytes, .. } = &mut work {
                    *max_bytes = u32::MAX;
                    *url = format!("{url}?{}", "a".repeat(offers.address - url.len() - 1));
                }
                work
            });
            let mut past = works[0].clone();
            if let Task::Post { url, .. } = &mut past {
                url.push('a');
            }
            assert!(!runner.context().can_send(&past));
            runner.app_mut().works = works.to_vec();
            let commands = runner.action(ActionId(1));
            let sent = spawned_work(&commands);
            assert_eq!(sent.len(), 2);
            let is_long = offers == Offers::HERE;
            for (at, (_, work)) in sent.iter().enumerate() {
                let Task::Post {
                    max_bytes, headers, ..
                } = work
                else {
                    panic!("not a post: {work:?}");
                };
                let long = is_long && at == 0;
                assert_eq!(headers.len(), 1 + usize::from(long));
                if at == 0 {
                    assert_eq!(*max_bytes, offers.answer);
                }
            }
        }
    }

    #[test]
    fn a_settled_task_frees_its_slot() {
        struct Filler;
        impl KoboApp for Filler {
            fn on_start(&mut self, context: &mut Context) {
                while context.spawn(Task::Sleep { seconds: 1 }).is_some() {}
            }
            fn on_action(&mut self, context: &mut Context, _action: ActionId) {
                context.spawn(Task::Sleep { seconds: 1 });
            }
            fn on_task(&mut self, _context: &mut Context, _task: TaskId, _outcome: TaskOutcome) {}
        }
        let mut runner = AppRunner::new(Filler);
        runner.start();
        assert_eq!(runner.tasks_in_flight(), MAX_TASKS_IN_FLIGHT);
        // Nothing has reported back, so there is still no room.
        assert!(spawned(&runner.action(ActionId(1))).is_empty());
        runner.task_outcome(TaskId(1), TaskOutcome::Completed(Vec::new()));
        assert_eq!(spawned(&runner.action(ActionId(2))).len(), 1);
    }

    #[test]
    fn a_cancelled_task_still_reaches_the_application() {
        let mut runner = AppRunner::new(Spawner::default());
        runner.start();
        runner.task_outcome(TaskId(1), TaskOutcome::Cancelled);
        assert_eq!(
            runner.app().outcomes,
            vec![(TaskId(1), TaskOutcome::Cancelled)]
        );
    }

    #[test]
    fn a_failed_task_still_reaches_the_application() {
        let mut runner = AppRunner::new(Spawner::default());
        runner.start();
        runner.task_outcome(TaskId(1), TaskOutcome::Failed(TaskError::Denied));
        assert_eq!(
            runner.app().outcomes,
            vec![(TaskId(1), TaskOutcome::Failed(TaskError::Denied))]
        );
    }

    #[test]
    fn a_library_range_is_asked_for_within_what_the_wire_carries_and_answered_to_its_asker() {
        #[derive(Default)]
        struct Reader {
            answered: Vec<(DeviceRequest, DeviceResult)>,
        }
        impl KoboApp for Reader {
            fn on_start(&mut self, context: &mut Context) {
                context
                    .device()
                    .read_library_range("0/Atlas.epub", 0, u32::MAX);
                context.device().read_library_range("0/Atlas.epub", 7, 0);
                context.device().read_library_range("0/Atlas.epub", 9, 512);
            }
            fn on_action(&mut self, _context: &mut Context, _action: ActionId) {}
            fn on_device_result(
                &mut self,
                _context: &mut Context,
                request: DeviceRequest,
                result: DeviceResult,
            ) {
                self.answered.push((request, result));
            }
        }
        let mut runner = AppRunner::new(Reader::default());
        let asked: Vec<(u32, u32)> = runner
            .start()
            .into_iter()
            .filter_map(|command| match command {
                Command::Device(DeviceRequest::ReadLibraryRange { id, offset, length }) => {
                    assert_eq!(id, "0/Atlas.epub");
                    Some((offset, length))
                }
                _ => None,
            })
            .collect();
        let piece = u32::try_from(MAX_LIBRARY_RANGE_BYTES).expect("a piece fits the wire");
        assert_eq!(asked, [(0, piece), (7, 1), (9, 512)]);
        for (offset, length) in &asked {
            let frame = Frame {
                version: kobo_protocol::VERSION,
                request_id: 1,
                message: Message::DeviceRequest(DeviceRequest::ReadLibraryRange {
                    id: "0/Atlas.epub".into(),
                    offset: *offset,
                    length: *length,
                }),
            };
            assert!(
                kobo_protocol::encode(&frame).is_ok(),
                "a range the SDK asked for cannot be sent"
            );
        }
        let range = DeviceResult::LibraryRange {
            id: "0/Atlas.epub".into(),
            offset: 0,
            size: 3,
            stamp: 11,
            bytes: b"PK\x03".to_vec(),
        };
        runner.device_result(range.clone());
        assert_eq!(
            runner.app().answered,
            [(
                DeviceRequest::ReadLibraryRange {
                    id: "0/Atlas.epub".into(),
                    offset: 0,
                    length: piece,
                },
                range
            )]
        );
    }

    #[test]
    fn a_callback_that_overruns_the_deadline_is_reported() {
        // The runtime cannot stop a callback from blocking, because it is the
        // callback that holds the thread. What it can do is refuse to let the
        // overrun go unnoticed.
        struct Slow;
        impl KoboApp for Slow {
            fn on_start(&mut self, _context: &mut Context) {
                std::thread::sleep(CALLBACK_DEADLINE + Duration::from_millis(60));
            }
            fn on_action(&mut self, _context: &mut Context, _action: ActionId) {}
        }
        let commands = AppRunner::new(Slow).start();
        assert!(matches!(
            commands.first(),
            Some(Command::Log {
                level: LogLevel::Warn,
                message,
            }) if message.contains("deadline")
        ));
    }

    #[test]
    fn a_prompt_callback_is_not_reported() {
        let commands = AppRunner::new(Spawner::default()).start();
        assert!(!commands.iter().any(|command| matches!(
            command,
            Command::Log {
                level: LogLevel::Warn,
                ..
            }
        )));
    }
}

/// Connects to the runtime and runs an application until it exits.
///
/// This is the whole of an application's `main`. It exists because every
/// application would otherwise hand-roll the same event loop, and each
/// hand-rolled copy is a chance to forget one of the things that has to be
/// right: collecting outstanding device answers before leaving, forwarding
/// every command, honouring a runtime request to exit, and never blocking.
///
/// The socket path comes from the environment the runtime provides, so an
/// application never names a path and never has to be told where it is running.
///
/// # Errors
///
/// Returns the first transport error. There is deliberately no retry: if the
/// runtime is gone, the screen belongs to something else now.
pub fn run<A: KoboApp>(name: &str, app: A) -> Result<(), ClientError> {
    let socket = std::env::var("KOBO_SOCKET").map_err(|_| ClientError::MissingSocket)?;
    run_on(name, app, Path::new(&socket))
}

/// Runs an application against a specific runtime socket.
///
/// # Errors
///
/// Returns the first transport error.
pub fn run_on<A: KoboApp>(name: &str, app: A, socket: &Path) -> Result<(), ClientError> {
    // Asked once, before the application is handed to the runner: every
    // screen that leaves its colour to the application gets this as it is
    // sent. See [`KoboApp::accent`].
    let accent = app.accent();
    let stream = channel::connect(socket).map_err(StreamError::from)?;
    let mut client = Client::from_stream_at(stream, name, A::protocol_version())?;
    client.set_app_accent(accent);
    // The same typeface the runtime lays out with, so an application that
    // measures its own text agrees with what will actually be drawn. Failure
    // is not fatal: both sides then fall back to the built-in bitmap, which is
    // still one shared answer rather than two different ones.
    #[cfg(feature = "text")]
    let _ = kobo_text::install(client.metrics());
    let mut runner = AppRunner::with_metrics(app, client.metrics())
        .showing_colour(client.colour_panel())
        .playing_audio(client.plays_audio());
    // Every app shows itself to Home once a visit, as it is left. This is the
    // first visit; coming forward asks again for each later one. The owner
    // chooses a display by how it looks, and one that waited to be asked had
    // nothing to be seen by until it was opened a second time for that.
    runner.publication.requested = true;
    client.send_commands(runner.start())?;

    // A test harness needs the application to settle and leave rather than wait
    // for a touch that will never come.
    let oneshot = std::env::var_os("KOBO_SIM_ONESHOT").is_some();
    while !oneshot || runner.outstanding_answers() > 0 {
        let event = client.next_event()?;
        if oneshot
            && matches!(
                event,
                ClientEvent::Action(_)
                    | ClientEvent::TextHold { .. }
                    | ClientEvent::TextSweep { .. }
                    | ClientEvent::Exit
            )
        {
            break;
        }
        let commands = match event {
            ClientEvent::OpenUrl(url) => runner.open_url(&url),
            ClientEvent::Action(action) => client
                .deliver_with_progress(|progress| runner.action_with_progress(action, progress))?,
            ClientEvent::TextHold { action, hit } => runner.text_hold(action, hit),
            ClientEvent::TextSweep { action, sweep } => runner.text_sweep(action, sweep),
            ClientEvent::Device(result) => client.deliver_device(&mut runner, result)?,
            ClientEvent::Task { task, outcome } => runner.task_outcome(task, outcome),
            ClientEvent::Store(result) => runner.store_result(result),
            ClientEvent::Lifecycle(state) => runner.lifecycle(state),
            ClientEvent::ScheduledWake(occurrence) => runner.deliver_scheduled_wake(occurrence),
            ClientEvent::PrepareSuspend(generation) => runner.prepare_suspend(generation),
            ClientEvent::Resume(generation, reason) => {
                runner.resume_from_suspend(generation, reason)
            }
            ClientEvent::Shell(event) => runner.shell_event(event),
            ClientEvent::CoverChanged(present) => runner.cover_changed(present),
            ClientEvent::PageTurn(forward) => runner.page_turn(forward),
            ClientEvent::Key(press) => runner.key(press),
            ClientEvent::Held(orientation) => runner.held(orientation),
            ClientEvent::Notices(list) => runner.notices(list),
            ClientEvent::OpenDocument(id) => runner.open_document(id),
            ClientEvent::Exit => {
                // The runtime is taking the screen back. Give the application
                // its exit callback, then go, rather than arguing about it.
                let _ = client.send_commands(runner.exit());
                return Ok(());
            }
        };
        let leaving = !oneshot
            && commands
                .iter()
                .any(|command| matches!(command, Command::Exit));
        client.send_commands(commands)?;
        if leaving {
            return Ok(());
        }
    }
    client.send_commands([Command::Exit])
}

/// The screen as the runtime will see it: a screen that left its colour to
/// the application takes the application's accent, or none, and a screen that
/// decided for itself is sent as it was.
fn decided_for(app_accent: Option<Accent>, mut screen: Screen) -> Screen {
    if screen.accent == ScreenAccent::Inherit {
        screen.accent = ScreenAccent::decided(app_accent);
    }
    screen
}

#[cfg(test)]
mod accent_tests {
    use super::*;

    /// An orange application that shows three screens at once: one that
    /// leaves the colour to the application, one with a colour of its own,
    /// and a reader's page that asked for none.
    struct Orange;

    impl KoboApp for Orange {
        fn accent(&self) -> Option<Accent> {
            Some(Accent::Orange)
        }

        fn on_start(&mut self, context: &mut Context) {
            context.set_screen(ScreenBuilder::new("list").top_bar("List").build());
            context.set_screen(
                ScreenBuilder::new("teal")
                    .top_bar("Teal")
                    .accent(Accent::Teal)
                    .build(),
            );
            context.set_screen(
                ScreenBuilder::new("page")
                    .top_bar("Page")
                    .without_accent()
                    .build(),
            );
        }

        fn on_action(&mut self, _: &mut Context, _: ActionId) {}
    }

    fn screens_shown() -> Vec<Screen> {
        AppRunner::new(Orange)
            .start()
            .into_iter()
            .filter_map(|command| match command {
                Command::SetScreen(screen) => Some(screen),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_runner_leaves_the_choice_as_the_application_made_it() {
        // An application's own tests compare the screen the runner emitted
        // with one built again, so the runner must not decide on its behalf.
        let accents: Vec<ScreenAccent> = screens_shown().iter().map(|s| s.accent).collect();
        assert_eq!(
            accents,
            [
                ScreenAccent::Inherit,
                ScreenAccent::Own(Accent::Teal),
                ScreenAccent::Plain
            ]
        );
    }

    #[test]
    fn a_screen_inherits_the_apps_accent_as_it_is_sent_unless_it_decided_for_itself() {
        let sent: Vec<ScreenAccent> = screens_shown()
            .into_iter()
            .map(|screen| decided_for(Orange.accent(), screen).accent)
            .collect();
        assert_eq!(
            sent,
            [
                ScreenAccent::Own(Accent::Orange),
                ScreenAccent::Own(Accent::Teal),
                ScreenAccent::Plain
            ],
            "inherit, own colour, explicitly none"
        );
        // Without an application accent, inheriting means plain.
        let plain = decided_for(None, ScreenBuilder::new("list").build());
        assert_eq!(plain.accent, ScreenAccent::Plain);
    }
}

#[cfg(test)]
mod web_link_tests {
    use super::*;

    #[derive(Default)]
    struct WebPage(String);
    impl KoboApp for WebPage {
        fn on_start(&mut self, context: &mut Context) {
            context.set_screen(
                ScreenBuilder::new("source")
                    .text_linking("Read more", [("http://example.org/page#intro", 0, 9)])
                    .build(),
            );
        }
        fn on_action(&mut self, context: &mut Context, _: ActionId) {
            context.set_screen(Screen::new(2, Vec::new()));
        }
        fn on_open_url(&mut self, _: &mut Context, url: &str) {
            self.0 = url.into();
        }
    }

    #[test]
    fn message_links_use_byte_offsets_and_leave_private_addresses_alone() {
        let text = "Résumé (https://example.org/wiki/A_(B)), http://example.org/a#b. https://user:pw@host/";
        let screen = ScreenBuilder::new("post").text_with_web_links(text).build();
        let kobo_ui::Node::Text { links, .. } = &screen.nodes[0] else {
            panic!()
        };
        assert_eq!(links.len(), 2);
        assert_eq!(
            &text[links[0].start..links[0].end],
            "https://example.org/wiki/A_(B)"
        );
        assert_eq!(
            &text[links[1].start..links[1].end],
            "http://example.org/a#b"
        );
        assert!(ScreenBuilder::new("settings")
            .text(text)
            .build()
            .web_links
            .is_empty());
    }

    #[test]
    fn web_targets_are_local_to_the_current_screen() {
        let mut runner = AppRunner::with_metrics(WebPage::default(), kobo_ui::CLARA_BW_METRICS);
        runner.start();
        let target = "http://example.org/page#intro";
        assert_eq!(
            runner.action(action_id(target)),
            vec![Command::Launch(target.into())]
        );
        runner.lifecycle(Lifecycle::Background);
        runner.lifecycle(Lifecycle::Foreground);
        assert_eq!(
            runner.action(action_id(target)),
            vec![Command::Launch(target.into())]
        );
        runner.action(action_id("other"));
        assert!(!runner
            .action(action_id(target))
            .iter()
            .any(|cmd| matches!(cmd, Command::Launch(_))));
        runner.open_url(target);
        assert_eq!(runner.app().0, target);
        for invalid in [
            "file:///local",
            "javascript:alert(1)",
            "https://",
            "http://x@y.com",
            "https://example.org/\n",
        ] {
            runner.open_url(invalid);
            assert_eq!(runner.app().0, target);
        }
    }
}
