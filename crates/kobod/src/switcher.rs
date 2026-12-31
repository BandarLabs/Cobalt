//! Moving between open applications from a connected keyboard.
//!
//! Shared by the device host and the simulator, so a route that holds the
//! switcher open in the simulator is deciding with the code the reader runs.
//!
//! ## Why a quick press draws nothing
//!
//! Somebody writing on a reader that stands on a desk goes back and forth
//! between two applications, and the shortcut for that is over in a tenth of
//! a second. The panel takes a quarter to half a second to draw a screen, so
//! a list drawn for every press would be one whole refresh spent on something
//! the writer never looked at, and a second to take it away again. A press let
//! go inside [`GRACE_MILLIS`] therefore goes straight to the application used
//! before this one, in the single refresh that shows it. Only a modifier that
//! is still held when the grace runs out gets the list.
//!
//! ## What moves when the selection moves
//!
//! The pictures are grey, and grey is slow: a region holding any is driven
//! with the sixteen-level waveform. So nothing about a picture, its frame or
//! its name changes with the selection. The mark is a bar of ink under the
//! selected name, on paper and clear of everything else, which the frame
//! planner sees as two small rectangles going between black and white and
//! drives with the fast waveform. The screen itself is the same screen
//! whichever card is selected; only the bar's picture is found or not.
//!
//! ## What the pictures cost
//!
//! One pass over the surface when an application leaves the front, and for
//! the one in front when the list is first drawn. A picture is a
//! quarter-scale copy of what was already on the panel, so nothing is
//! rendered to make one. The exception is the host's, and is taken only when
//! the list is about to be drawn: an application that has drawn a new screen
//! while it was behind another is drawn once more for its picture, because
//! the picture taken as it left would be of a screen it no longer shows.

use crate::navigation::BackRoute;
use kobo_protocol::{Key, KeyModifiers, KeyPress};
use kobo_ui::{
    BandAlign, BandSlot, Chrome, DisplayMetrics, FontSize, LandscapeTurn, Layout, LayoutKind, Node,
    NodeId, Orientation, PictureHandle, PicturePixels, Pictures, Rect, Screen, Space, Surface,
};
use std::cmp::Reverse;
use std::sync::Arc;
use std::time::Duration;

/// How long the modifier has to stay down before the list is drawn.
///
/// Tab struck with a modifier held, by somebody who is not waiting to see
/// anything, is down and up again in well under a tenth of a second, so 150
/// milliseconds takes every such press and leaves a margin for a slow hand
/// and for the keyboard's own reporting interval. It is also short enough to
/// go unnoticed by somebody who does want the list: the panel needs longer
/// than this to draw anything at all, so the wait disappears into the
/// refresh.
pub const GRACE_MILLIS: u64 = 150;

/// What the launcher is called in the list. It is where every application
/// is started from, and nobody who uses the reader calls it a launcher.
pub const HOME: &str = "Home";

/// The most cards the list holds. A host may keep more running than this;
/// the launcher always has its card, and the ones used longest ago do not.
pub const MAX_ENTRIES: usize = 4;

/// A picture is this many times smaller than the panel on each side.
///
/// A quarter keeps the shape of a page readable, which is what tells one
/// open application from another at a glance, and makes a six inch panel's
/// picture under a hundred kilobytes, so four of them are nothing beside the
/// screens the host already holds.
const SHRINK: usize = 4;

/// The identity of the screen the runtime draws, so a capture or a log line
/// says whose screen it was.
const SCREEN_NAME: &str = "cobalt.switcher";

/// How many identifiers each card takes: its picture, its name, its bar and
/// the two gaps between them.
const CARD_IDS: u32 = 8;
const PICTURE: u32 = 1;
const NAME: u32 = 2;
const BAR: u32 = 3;
const GAP_ABOVE_NAME: u32 = 4;
const GAP_ABOVE_BAR: u32 = 5;
/// Where the identifiers of the rows and the room around them start, clear
/// of every card's.
const FRAME_IDS: u32 = 1_000;

/// The one pixel the bar is drawn from. The renderer fills the bar's
/// rectangle with it, so the bar is ink edge to edge with no grey in it.
const INK: [u8; 1] = [kobo_ui::tone::INK];

/// The one pixel a bar that is not there is drawn from, and the inside of a
/// card whose application has drawn nothing. Paper on paper, so it shows as
/// nothing, and is still a picture: a handle with nothing behind it is what
/// the renderer reports as an application's mistake.
const PAPER: [u8; 1] = [kobo_ui::tone::PAPER];

/// The thickness of the bar under the selected name, in tenths of a
/// millimetre. A millimetre of ink is found at once from the far side of a
/// desk, which is where somebody typing at a reader on a stand is sitting.
const BAR_TENTH_MM: i32 = 10;

/// The room under a card that is not picture: the name, the bar and the gaps
/// that hold them apart. Only used to decide how tall a card may be, where a
/// millimetre either way changes nothing.
const CAPTION_TENTH_MM: i32 = 140;

/// A small picture of what an application last had on the panel.
///
/// Grey, upright in the application's own orientation, and never drawn
/// larger than it was taken.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Preview {
    width: u32,
    height: u32,
    grey: Vec<u8>,
}

impl Preview {
    /// Takes the picture from the surface as it stands on the panel.
    ///
    /// `orientation` and `turn` are those of the application whose image the
    /// surface holds. A sideways application was rotated onto the panel, so
    /// its picture is rotated back: a card shows a page the way its reader
    /// saw it, not the way the panel is mounted.
    ///
    /// Each pixel of the picture is the mean of a block of the panel's.
    /// Taking one pixel in sixteen instead would turn a page of text into
    /// noise, and the blocks cost one pass over the surface either way.
    #[must_use]
    pub fn of(surface: &Surface, orientation: Orientation, turn: LandscapeTurn) -> Self {
        let width = surface.width / SHRINK;
        let height = surface.height / SHRINK;
        let mut grey = vec![0_u8; width * height];
        let mut sums = vec![0_u16; width];
        let block = u16::try_from(SHRINK * SHRINK).unwrap_or(u16::MAX);
        for (row, out) in grey.chunks_exact_mut(width.max(1)).enumerate() {
            sums.fill(0);
            for line in 0..SHRINK {
                let start = (row * SHRINK + line) * surface.width;
                let Some(source) = surface.pixels.get(start..start + width * SHRINK) else {
                    continue;
                };
                for (sum, pixels) in sums.iter_mut().zip(source.chunks_exact(SHRINK)) {
                    *sum += pixels.iter().map(|pixel| u16::from(*pixel)).sum::<u16>();
                }
            }
            for (pixel, sum) in out.iter_mut().zip(&sums) {
                *pixel = u8::try_from(sum / block).unwrap_or(u8::MAX);
            }
        }
        match orientation {
            Orientation::Portrait => Self::sized(width, height, grey),
            Orientation::Landscape => {
                // The inverse of the rotation the renderer applied, on the
                // small picture rather than the panel.
                let mut turned = vec![0_u8; width * height];
                for (y, row) in turned.chunks_exact_mut(height.max(1)).enumerate() {
                    for (x, pixel) in row.iter_mut().enumerate() {
                        let (from_x, from_y) = match turn {
                            LandscapeTurn::Clockwise => (width - 1 - y, x),
                            LandscapeTurn::CounterClockwise => (y, height - 1 - x),
                        };
                        *pixel = grey[from_y * width + from_x];
                    }
                }
                Self::sized(height, width, turned)
            }
        }
    }

    fn sized(width: usize, height: usize, grey: Vec<u8>) -> Self {
        Self {
            width: u32::try_from(width).unwrap_or(0),
            height: u32::try_from(height).unwrap_or(0),
            grey,
        }
    }

    /// The picture's size in pixels, across and down.
    #[must_use]
    pub const fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The picture, a byte of grey a pixel, row by row from the top.
    #[must_use]
    pub fn grey(&self) -> &[u8] {
        &self.grey
    }
}

/// One application a host is running, as it describes it to
/// [`Switcher::open`].
#[derive(Clone, Debug)]
pub struct Running<T> {
    pub id: u64,
    /// The name to set under the card. See [`title`].
    pub title: String,
    /// When the application was last on the panel, in whatever the host
    /// counts with. Only compared.
    pub used: T,
    /// Whether this is the launcher.
    pub home: bool,
    /// What it last had on the panel, if it has drawn anything.
    pub preview: Option<Arc<Preview>>,
}

/// The name set under an application's card.
///
/// `name` is the application's identity, `known` the display name its host
/// found for it, from a signed manifest or a catalog, and `screen` what it
/// last drew. The applications that ship with the runtime are named here
/// because nothing else names them: they have no manifest, and the list the
/// launcher draws them from is the launcher's own. An application nothing
/// vouches for is called what its own top bar calls it, and failing that by
/// its identity, which is at least what its owner installed.
#[must_use]
pub fn title(name: &str, known: Option<&str>, screen: Option<&Screen>) -> String {
    let built_in = match name {
        "launcher" => Some(HOME),
        "books" => Some("Books"),
        "settings" => Some("Settings"),
        "store" => Some("Store"),
        "terminal" => Some("Terminal"),
        _ => None,
    };
    let on_its_bar = || {
        screen
            .and_then(|screen| screen.top_bar.as_ref())
            .map(|bar| bar.title.trim())
    };
    built_in
        .or(known.map(str::trim))
        .filter(|title| !title.is_empty())
        .or_else(on_its_bar)
        .filter(|title| !title.is_empty())
        .unwrap_or(name)
        .to_owned()
}

/// A key the runtime answers wherever it is pressed, before any application
/// or text field is offered it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Shortcut {
    /// Open the list of applications, or go straight to the one used before
    /// this one. `back` starts from the far end of the list.
    Switch { back: bool },
    /// Go to the launcher.
    Home,
}

/// The shortcut `press` is, if it is one.
///
/// Tab with Alt or with a keyboard's Command key, because keyboards are sold
/// with either and somebody's hands already know one of them. Command with H
/// for the launcher, which is where that key takes a writer on the computer
/// the keyboard was bought for.
#[must_use]
pub const fn shortcut(press: KeyPress) -> Option<Shortcut> {
    let held = press.modifiers;
    match press.key {
        Key::Tab if (held.alt || held.command) && !press.repeat => {
            Some(Shortcut::Switch { back: held.shift })
        }
        Key::Character('h' | 'H') if held.command && !held.alt && !held.control => {
            Some(Shortcut::Home)
        }
        _ => None,
    }
}

/// What a key means to an application that never asked for keys.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unclaimed {
    /// The same as a tap on the runtime's way back.
    Back,
    /// The same as a press of a page-turn button.
    Page { forward: bool },
}

/// What `press` does on a screen whose application is not listening for
/// keys and has no text field open.
///
/// A book, a shelf or a list was drawn for a finger, and a reader on a stand
/// with a keyboard in front of it is out of a finger's reach. The keys every
/// reading program gives to paging are given to the page-turn buttons' own
/// path, and Escape to the way back, so such a screen can be read and left
/// without the application knowing a keyboard exists. An application that
/// asked for keys is sent all of these instead and never arrives here.
#[must_use]
pub const fn unclaimed(press: KeyPress) -> Option<Unclaimed> {
    // A key held down repeats faster than the panel turns a page, and the
    // turns would still be arriving after the key was let go. A held Escape
    // would leave one screen and then the next.
    if press.modifiers.is_shortcut() || press.repeat {
        return None;
    }
    match press.key {
        Key::Escape => Some(Unclaimed::Back),
        Key::Right | Key::PageDown | Key::Character(' ') => Some(Unclaimed::Page { forward: true }),
        Key::Left | Key::PageUp => Some(Unclaimed::Page { forward: false }),
        _ => None,
    }
}

/// Where Escape takes a screen, which is where a tap on its way back would.
///
/// `layout` is the screen as it was drawn with `chrome`. `None` when there
/// is no way back on the panel to tap: the launcher's first screen, or a
/// question that has to be answered and has no control that closes it. A
/// key must not be a way round a screen that a finger has no way round.
///
/// A way back that is only out of sight, on a page whose bar hides while it
/// is read, still counts. The bar comes back for a finger at the top of the
/// page, and somebody at a keyboard should not have to reach for the panel
/// to be allowed to leave a book.
#[must_use]
pub fn escape(screen: &Screen, layout: &Layout, chrome: &Chrome) -> Option<BackRoute> {
    let reachable = if screen.overlay.is_some() {
        layout.nodes.iter().any(|node| {
            matches!(
                node.kind,
                LayoutKind::OverlayClose | LayoutKind::Scrim { dismisses: true }
            )
        })
    } else {
        chrome.back
    };
    reachable.then(|| crate::navigation::route(true, screen.owns_back, screen.overlay.is_some()))
}

/// What the host has to do about something the switcher was told.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// Nothing on the panel changes.
    Nothing,
    /// Draw the list, or draw it again with the selection where it now is.
    Draw,
    /// Put the list away and bring this application to the front. It may be
    /// the one already there.
    Switch(u64),
    /// Put the list away and stay where the owner was.
    PutAway,
}

/// One card of the list.
#[derive(Clone, Debug)]
struct Entry {
    id: u64,
    title: String,
    preview: Option<Arc<Preview>>,
}

/// The switcher, from the press that opened it until it is put away.
///
/// It exists before anything is drawn. Until the grace has run out it is
/// only a selection, and the application in front stays on the panel.
#[derive(Clone, Debug)]
pub struct Switcher {
    entries: Vec<Entry>,
    selected: usize,
    /// When the shortcut was pressed, on the host's own clock.
    opened: u64,
    drawn: bool,
}

impl Switcher {
    /// Opens the switcher over the application `front`, at `now` on the
    /// host's millisecond clock.
    ///
    /// The list is the application in front, then the others from the one
    /// used most recently, then the launcher, which is always a known place
    /// to find at the end. The selection starts on the second card: the
    /// application used before this one is what the shortcut is nearly
    /// always pressed for, so it is one press away and the rest are further.
    /// Opened backwards, it starts on the last.
    ///
    /// `None` when there is nothing to move to, which a host answers by
    /// doing nothing at all.
    #[must_use]
    pub fn open<T: Ord + Copy>(
        mut running: Vec<Running<T>>,
        front: u64,
        back: bool,
        now: u64,
    ) -> Option<Self> {
        if running.len() < 2 || !running.iter().any(|app| app.id == front) {
            return None;
        }
        running.sort_by_key(|app| {
            let place = if app.id == front {
                0
            } else if app.home {
                2
            } else {
                1
            };
            (place, Reverse(app.used))
        });
        while running.len() > MAX_ENTRIES {
            let last = running.len() - 1;
            running.remove(if running[last].home { last - 1 } else { last });
        }
        let entries = running
            .into_iter()
            .map(|app| Entry {
                id: app.id,
                title: app.title,
                preview: app.preview,
            })
            .collect::<Vec<_>>();
        Some(Self {
            selected: if back { entries.len() - 1 } else { 1 },
            entries,
            opened: now,
            drawn: false,
        })
    }

    /// The application the switcher was opened over.
    #[must_use]
    pub fn front(&self) -> u64 {
        self.entries[0].id
    }

    /// The application the selection is on.
    #[must_use]
    pub fn selected(&self) -> u64 {
        self.entries[self.selected].id
    }

    /// The applications in the list, in the order of their cards.
    pub fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.entries.iter().map(|entry| entry.id)
    }

    /// Whether the list is on the panel, in place of the application in
    /// front.
    #[must_use]
    pub const fn drawn(&self) -> bool {
        self.drawn
    }

    /// Gives the list the picture of one of its applications, taken after
    /// it was opened. The application in front has none until the list is
    /// about to cover it.
    pub fn picture(&mut self, id: u64, preview: Arc<Preview>) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
            entry.preview = Some(preview);
        }
    }

    /// How long until the list is owed to the panel, for a host to wait no
    /// longer than. `None` once it is drawn.
    #[must_use]
    pub fn due(&self, now: u64) -> Option<Duration> {
        (!self.drawn).then(|| {
            Duration::from_millis(GRACE_MILLIS.saturating_sub(now.saturating_sub(self.opened)))
        })
    }

    /// Tells the switcher the time. Answers [`Outcome::Draw`] once, when the
    /// modifier has been held past the grace.
    ///
    /// `quiet` is whether the host found nothing waiting to be read when it
    /// last looked. A host that was busy while the grace ran out, painting
    /// say, may be holding the release of the modifier unread, and drawing
    /// the list ahead of reading it would spend the refresh a quick press is
    /// promised it will not cost. So the list waits for the host to have read
    /// everything it was sent. It does not wait for ever: keys and touches
    /// that have nothing to do with it can keep a host from finding its
    /// queue empty, and after one more grace the list is drawn regardless.
    pub fn tick(&mut self, now: u64, quiet: bool) -> Outcome {
        let waited = now.saturating_sub(self.opened);
        if self.drawn || waited < GRACE_MILLIS || (!quiet && waited < 2 * GRACE_MILLIS) {
            return Outcome::Nothing;
        }
        self.drawn = true;
        Outcome::Draw
    }

    /// Applies one key pressed while the switcher is open. Every key is the
    /// switcher's until it is put away, so none reaches an application.
    ///
    /// A key the keyboard is repeating moves nothing. The panel cannot keep
    /// up with a keyboard's repeat rate, and a selection that was still
    /// travelling after the key was let go would land somewhere nobody
    /// chose.
    ///
    /// `metrics` are those the list is drawn for, because Up and Down move
    /// between its rows and how many cards stand in a row is the panel's to
    /// say.
    pub fn key(&mut self, press: KeyPress, metrics: &DisplayMetrics) -> Outcome {
        if press.repeat {
            return Outcome::Nothing;
        }
        match press.key {
            Key::Tab if press.modifiers.shift => self.step(false),
            Key::Tab | Key::Right => self.step(true),
            Key::Left => self.step(false),
            Key::Down => self.row(true, metrics),
            Key::Up => self.row(false, metrics),
            Key::Enter => Outcome::Switch(self.selected()),
            Key::Escape => Outcome::PutAway,
            _ => Outcome::Nothing,
        }
    }

    /// Tells the switcher which modifiers are held now.
    ///
    /// Letting go of the last of Alt and Command is the choice being made.
    /// Shift coming up, or one of the two while the other is still down, is
    /// not. A host that learns late what is held, after events were lost,
    /// tells it the same way and gets the same answer.
    pub fn held(&mut self, modifiers: KeyModifiers) -> Outcome {
        if modifiers.alt || modifiers.command {
            Outcome::Nothing
        } else {
            Outcome::Switch(self.selected())
        }
    }

    /// Applies a finger lifted at a point of `layout`, which is the layout
    /// of [`Self::screen`] as it was drawn.
    ///
    /// A card is its picture, its name and the bar's place under it, so a
    /// finger does not have to find the picture. Anywhere else is the owner
    /// reaching for what was there before the list covered it.
    #[must_use]
    pub fn touch(&self, layout: &Layout, x: i32, y: i32) -> Outcome {
        if !self.drawn {
            return Outcome::PutAway;
        }
        self.entries
            .iter()
            .zip(0_u32..)
            .find(|(_, index)| card_rect(layout, *index).is_some_and(|rect| rect.contains(x, y)))
            .map_or(Outcome::PutAway, |(entry, _)| Outcome::Switch(entry.id))
    }

    /// Whether carrying out `outcome`, the answer to a key or to what is
    /// held, puts a different screen on the panel: the list coming off it,
    /// or another application coming forward.
    ///
    /// A finger that was already down when that happens was aimed at the
    /// screen that has gone, so a host drops the rest of its gesture rather
    /// than let it land on whatever is there when it lifts. Moving along the
    /// list is not a different screen, and nor is putting away a list that
    /// was never drawn.
    #[must_use]
    pub fn replaces_screen(&self, outcome: Outcome) -> bool {
        match outcome {
            Outcome::Nothing | Outcome::Draw => false,
            Outcome::Switch(wanted) => self.drawn || wanted != self.front(),
            Outcome::PutAway => self.drawn,
        }
    }

    fn step(&mut self, forward: bool) -> Outcome {
        let count = self.entries.len();
        self.select(if forward {
            (self.selected + 1) % count
        } else {
            (self.selected + count - 1) % count
        })
    }

    /// Moves to the card under or over the selected one, where the list is
    /// laid out in rows. Unlike moving along the list this does not wrap:
    /// Down on the bottom row going to the top would be a card nobody was
    /// pointing at. A short last row has nothing under the end of the row
    /// above it, and Down from there goes to the last card, which is the
    /// nearest thing below.
    fn row(&mut self, down: bool, metrics: &DisplayMetrics) -> Outcome {
        let count = self.entries.len();
        let across = Plan::fit(count, metrics).across;
        let last_row = (count - 1) / across;
        let wanted = if down {
            if self.selected / across == last_row {
                return Outcome::Nothing;
            }
            (self.selected + across).min(count - 1)
        } else {
            let Some(above) = self.selected.checked_sub(across) else {
                return Outcome::Nothing;
            };
            above
        };
        self.select(wanted)
    }

    fn select(&mut self, wanted: usize) -> Outcome {
        self.selected = wanted;
        if self.drawn {
            Outcome::Draw
        } else {
            Outcome::Nothing
        }
    }

    /// The list as a screen, for a panel of `metrics` held the way the
    /// application in front is held.
    ///
    /// The same screen whichever card is selected. See the module's own
    /// account of why.
    #[must_use]
    pub fn screen(&self, metrics: &DisplayMetrics) -> Screen {
        let plan = Plan::fit(self.entries.len(), metrics);
        let mut frame = FRAME_IDS;
        let mut id = || {
            frame += 1;
            NodeId(frame)
        };
        let cards = self
            .entries
            .iter()
            .zip(0_u32..)
            .map(|(entry, index)| card(entry, index, &plan, metrics))
            .collect::<Vec<_>>();
        // Two fills, one above and one below, set the rows in the middle of
        // the page rather than hanging them from the status band.
        let mut nodes = vec![Node::Flex { id: id() }];
        let mut rows = cards.chunks(plan.across).peekable();
        while let Some(row) = rows.next() {
            nodes.push(Node::Band {
                id: id(),
                align: BandAlign::Bottom,
                slots: vec![
                    BandSlot::fixed(plan.side(row.len(), metrics), Vec::new()),
                    BandSlot::fill(vec![beside(row, &mut id)]),
                    BandSlot::fixed(plan.side(row.len(), metrics), Vec::new()),
                ],
            });
            if rows.peek().is_some() {
                nodes.push(Node::Spacer {
                    id: id(),
                    space: Space::Large,
                });
            }
        }
        nodes.push(Node::Flex { id: id() });
        Screen::new(kobo_ui::ActionId::from_name(SCREEN_NAME).0, nodes)
    }
}

/// Found at paint time rather than carried in the screen, which is what
/// lets the selection move without the screen changing: the bar of the
/// selected card is a picture of ink and every other card's one of paper.
impl Pictures for Switcher {
    fn get(&self, handle: PictureHandle) -> Option<PicturePixels<'_>> {
        let index = usize::try_from(handle.0 / CARD_IDS).ok()?;
        let entry = self.entries.get(index)?;
        let flat = |grey: &'static [u8; 1]| PicturePixels {
            width: 1,
            height: 1,
            grey,
            colour: None,
        };
        match handle.0 % CARD_IDS {
            PICTURE => Some(
                entry
                    .preview
                    .as_ref()
                    .map_or(flat(&PAPER), |preview| PicturePixels {
                        width: preview.width,
                        height: preview.height,
                        grey: &preview.grey,
                        colour: None,
                    }),
            ),
            BAR => Some(flat(if index == self.selected { &INK } else { &PAPER })),
            _ => None,
        }
    }
}

/// Where the cards go on one panel.
struct Plan {
    /// How many cards stand beside each other.
    across: usize,
    /// A card's width in pixels.
    card: i32,
    /// The width the rows are given: the widest a control may be.
    row: i32,
    gap: i32,
    /// The size of a card whose application has drawn nothing: the shape of
    /// the page it will draw on.
    blank: (u32, u32),
}

impl Plan {
    /// A card is as wide as a picture was taken, so a picture is drawn
    /// pixel for pixel wherever the panel has room for that, and smaller
    /// only where it does not. As many stand beside each other as fit at
    /// that width, and a list longer than that is split into rows as evenly
    /// as it divides.
    fn fit(count: usize, metrics: &DisplayMetrics) -> Self {
        let gap = metrics.space(Space::Small);
        let row = metrics.control_width();
        let short = metrics.width.min(metrics.height);
        let long = metrics.width.max(metrics.height);
        let taken = short / i32::try_from(SHRINK).unwrap_or(1);
        let fits = usize::try_from((row - gap) / (taken + gap).max(1))
            .unwrap_or(1)
            .max(1);
        let rows = count.div_ceil(fits).max(1);
        let across = count.div_ceil(rows).max(1);
        let beside = i32::try_from(across).unwrap_or(1);
        let down = i32::try_from(rows).unwrap_or(1);
        // The two outer slots each cost a gap whether or not they are wide,
        // so a card is never wider than what is left between them.
        let widest = (row - gap * (beside + 1)) / beside;
        // An upright page is the tallest thing a card can hold.
        let room = metrics.height
            - metrics.status_band_height()
            - 2 * metrics.screen_margin()
            - metrics.space(Space::Large) * (down - 1);
        let tallest = room / down - metrics.tenth_mm(CAPTION_TENTH_MM);
        let wanted = taken.min(widest).min(tallest * short / long.max(1)).max(1);
        let mut plan = Self {
            across,
            card: wanted,
            row,
            gap,
            blank: (
                u32::try_from(metrics.width).unwrap_or(1),
                u32::try_from(metrics.height).unwrap_or(1),
            ),
        };
        // A row is centred by an empty slot on each side, and a slot's
        // width is said in tenths of a millimetre, which on a dense panel
        // cannot say every number of pixels. Where the number a row needs is
        // one of those, its cards would come out a pixel or two wider than
        // their pictures and the gaps between them uneven. A card a few
        // pixels narrower always has a number that can be said.
        let last = count - across * (rows - 1);
        if let Some(exact) = (wanted.saturating_sub(4).max(1)..=wanted)
            .rev()
            .find(|card| {
                plan.card = *card;
                plan.exact_side(across, metrics).is_some()
                    && plan.exact_side(last, metrics).is_some()
            })
        {
            plan.card = exact;
        } else {
            plan.card = wanted;
        }
        plan
    }

    /// The pixels left on each side of a row of `cards`.
    fn beside(&self, cards: usize) -> i32 {
        let cards = i32::try_from(cards).unwrap_or(1);
        ((self.row - self.card * cards - self.gap * (cards + 1)) / 2).max(0)
    }

    /// The width in tenths of a millimetre that the renderer turns into
    /// exactly the pixels a row of `cards` leaves on each side, if there is
    /// one.
    fn exact_side(&self, cards: usize, metrics: &DisplayMetrics) -> Option<u16> {
        let pixels = self.beside(cards);
        let tenths = pixels * 254 / metrics.pixels_per_inch.max(1);
        [tenths, tenths + 1]
            .into_iter()
            .find(|tenths| metrics.tenth_mm(*tenths) == pixels)
            .and_then(|tenths| u16::try_from(tenths).ok())
    }

    /// The width of the empty slot on each side of a row of `cards`, which
    /// centres the row.
    ///
    /// Rounded down where no width is exact, so the cards' slots come out a
    /// pixel wide rather than a pixel narrow and a picture is never squeezed
    /// by the rounding.
    fn side(&self, cards: usize, metrics: &DisplayMetrics) -> u16 {
        self.exact_side(cards, metrics).unwrap_or_else(|| {
            u16::try_from(self.beside(cards) * 254 / metrics.pixels_per_inch.max(1)).unwrap_or(0)
        })
    }
}

/// A row of cards as one node. A band holds three slots, so four cards are
/// two pairs, which sets the same gap between every card as three do.
fn beside(cards: &[Vec<Node>], id: &mut impl FnMut() -> NodeId) -> Node {
    let slots = if cards.len() > kobo_ui::MAX_BAND_SLOTS {
        cards
            .chunks(cards.len().div_ceil(2))
            .map(|half| BandSlot::fill(vec![beside(half, id)]))
            .collect()
    } else {
        cards.iter().cloned().map(BandSlot::fill).collect()
    };
    Node::Band {
        id: id(),
        align: BandAlign::Bottom,
        slots,
    }
}

/// One card: the picture, the name under it, and the place the bar is drawn
/// when the card is selected.
///
/// The name is ranged left under the picture's own edge, as everything on
/// this system is, and kept to one line: a second would push one card's bar
/// below its neighbours'. The bar keeps its place when the card is not
/// selected, so nothing moves when it is.
fn card(entry: &Entry, index: u32, plan: &Plan, metrics: &DisplayMetrics) -> Vec<Node> {
    let base = index * CARD_IDS;
    let size = entry.preview.as_ref().map_or(plan.blank, |preview| {
        (preview.width.max(1), preview.height.max(1))
    });
    let name = kobo_ui::with_text_scale(metrics.text_scale, || {
        kobo_ui::one_line(&entry.title, plan.card, FontSize::Body)
    });
    vec![
        Node::Picture {
            id: NodeId(base + PICTURE),
            handle: PictureHandle(base + PICTURE),
            source: wide_as(size, plan.card),
            max_height_tenths_mm: u16::MAX,
            framed: true,
            bleed: false,
            links: Vec::new(),
        },
        Node::Spacer {
            id: NodeId(base + GAP_ABOVE_NAME),
            space: Space::Tight,
        },
        Node::Text {
            id: NodeId(base + NAME),
            text: name,
            links: Vec::new(),
        },
        Node::Spacer {
            id: NodeId(base + GAP_ABOVE_BAR),
            space: Space::Small,
        },
        Node::Picture {
            id: NodeId(base + BAR),
            handle: PictureHandle(base + BAR),
            source: (
                u32::try_from(plan.card).unwrap_or(1),
                u32::try_from(metrics.tenth_mm(BAR_TENTH_MM).max(2)).unwrap_or(2),
            ),
            max_height_tenths_mm: u16::MAX,
            framed: false,
            bleed: false,
            links: Vec::new(),
        },
    ]
}

/// The size a picture of `size` is asked to be drawn at: its own shape, at
/// the card's width. The renderer fits a picture inside the room it has and
/// never enlarges one, so asking for the card's width is what makes a blank
/// card, and a picture taken on a different panel, as wide as the rest.
fn wide_as(size: (u32, u32), card: i32) -> (u32, u32) {
    let card = u32::try_from(card).unwrap_or(1);
    let height = u64::from(card) * u64::from(size.1) / u64::from(size.0.max(1));
    (card, u32::try_from(height).unwrap_or(u32::MAX).max(1))
}

/// Where a card was laid out: from the top of its picture to the foot of
/// its bar.
fn card_rect(layout: &Layout, index: u32) -> Option<Rect> {
    let base = index * CARD_IDS;
    let of = |part: u32| {
        layout
            .nodes
            .iter()
            .find(|node| node.id == NodeId(base + part))
            .map(|node| node.rect)
    };
    let (picture, bar) = (of(PICTURE)?, of(BAR)?);
    Some(Rect {
        x: picture.x.min(bar.x),
        y: picture.y,
        width: picture.width.max(bar.width),
        height: bar.y + bar.height - picture.y,
    })
}

#[cfg(test)]
mod tests;
