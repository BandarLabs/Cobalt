//! Colour, for the panels that have it, as a rendering of the grey design.
//!
//! Cobalt was drawn in grey first and every screen still is. The grey plane is
//! what a Clara BW shows, what an application measures against, and what the
//! frame planner reasons about. A colour panel does not get a different
//! design; it gets the same screen with a handful of its roles painted in a
//! colour whose luminance stands in for the grey they would otherwise have
//! been. Nothing here moves a pixel: layout never sees colour, so a page an
//! application paginated on its own is the same page on both kinds of panel.
//!
//! The panels in question are Kaleido 3, which is what every colour Kobo
//! carries: sixteen greys under a printed colour filter, 4096 colours, and
//! colour at half the resolution of the greys. Three things follow and shape
//! everything in this module. Colours are pale, because the filter sits over
//! ink that is never brighter than paper, so a palette tuned for a phone comes
//! out dull; every shade below is one of the 4096 the panel can resolve, so
//! what is sent is what is drawn rather than what a controller rounds it to.
//! Colour is coarse, so it goes on bands and fills a few millimetres across
//! and never on text, whose tone is always decided by what it sits on. And
//! colour is never the only signal: a banner keeps its mark and a selection
//! keeps its bar, because a reader who cannot tell red from green, or whose
//! panel has faded, loses nothing.

use crate::{tone, BannerLevel, Percent, Signal};

/// The charge at or below which the battery mark turns red on a colour
/// panel. A fifth is where every phone platform draws the line, and it is
/// the point at which a reader who has not looked at the number all day
/// should find out before the panel goes dark mid-chapter.
pub const LOW_BATTERY_PERCENT: u8 = 20;

/// How the panel in front of the painter shows the roles a screen is drawn in.
///
/// Runtime-owned, like the rest of [`crate::Chrome`], and never on the wire:
/// an application does not know, and does not need to know, which panel it is
/// drawn on. The default is grey so that every caller that measures or paints
/// without saying otherwise gets exactly the frame it got before colour
/// existed, byte for byte, with no colour plane allocated.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Appearance {
    /// Every role in the grey it has always been drawn in.
    #[default]
    Grey,
    /// Roles that carry a colour are drawn in it. The grey plane keeps each
    /// colour's luminance, so a greyscale reading of the frame is the grey
    /// design and the planner's grey arithmetic still holds.
    Colour,
}

/// A colour an application may ask for, by name and never by value.
///
/// Closed, like the glyph set, and for the same reason: an application that
/// could send a colour could send an illegible one, and nothing short of
/// drawing every screen on every panel would catch it. Each name carries two
/// shades chosen here, once, against the panel: a tint for a band that carries
/// ink text, and a strong shade for a fill that carries paper text, each with
/// at least seven to one contrast against its text before the filter takes
/// its share.
///
/// An accent is the application's own colour, the way Hacker News is orange,
/// and it is one decision rather than several: the top bar, the primary
/// control and every selected state follow it together, so the Store's
/// applications read as one platform rather than a set of themes. A screen
/// that names none is drawn in the platform's own [`Accent::Cobalt`], with
/// its bar left on paper. A greyscale panel ignores the accent entirely.
///
/// The wire value is the discriminant, from one; zero on the wire means no
/// accent. A runtime that reads a value it has no name for draws grey rather
/// than refusing the screen, because grey is the right answer to every accent
/// and an application should not stop opening over the colour of its bar.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[repr(u8)]
pub enum Accent {
    /// The platform's own blue, from the logo. What every screen is drawn in
    /// when its application has no colour of its own.
    Cobalt = 1,
    Red = 2,
    Orange = 3,
    Amber = 4,
    Green = 5,
    Teal = 6,
    Blue = 7,
    Purple = 8,
    Brown = 9,
}

/// What a screen has said about its colour.
///
/// Three answers rather than an optional accent, because two of them look
/// the same on the wire and mean different things to the SDK: a screen that
/// said nothing takes its application's accent, and a screen that said
/// "none" keeps a paper bar however orange the application is, which is what
/// a reader's page or a photograph wants. The runtime is only ever sent a
/// decided answer; it draws [`Self::Plain`] and [`Self::Inherit`] alike.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum ScreenAccent {
    /// Left to the application. The SDK's runner replaces this with the
    /// application's accent, or with [`Self::Plain`], before the screen is
    /// sent.
    #[default]
    Inherit,
    /// None, on purpose: a paper bar and the platform's own controls.
    Plain,
    /// A colour of this screen's own.
    Own(Accent),
}

impl ScreenAccent {
    /// The accent the painter draws, if any.
    #[must_use]
    pub const fn chosen(self) -> Option<Accent> {
        match self {
            Self::Own(accent) => Some(accent),
            Self::Inherit | Self::Plain => None,
        }
    }

    /// A decided answer from an optional accent: `Some` is a colour of the
    /// screen's own and `None` is plain, never inherited.
    #[must_use]
    pub const fn decided(accent: Option<Accent>) -> Self {
        match accent {
            Some(accent) => Self::Own(accent),
            None => Self::Plain,
        }
    }
}

/// What a terminal is drawn on, as the owner chose it.
///
/// Closed, like [`Accent`], and for the same reason: an application names a
/// look and the renderer owns its shades, so no terminal can ask for grey
/// characters on a grey field. Every look has paper or ink characters on
/// every panel; colour only ever goes on the field.
///
/// The wire value is the discriminant.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
#[repr(u8)]
pub enum TerminalLook {
    /// Ink on paper, like every other screen.
    #[default]
    Paper = 0,
    /// Paper characters on ink, the way a computer draws a terminal. A deep
    /// navy on a colour panel.
    Dark = 1,
    /// Ink on a warm sand, the light theme programmers know from their
    /// editors. Worth offering only on a colour panel: a grey one draws it
    /// as [`Self::Paper`].
    Sand = 2,
    /// Paper characters on a bottle green, after the green screens terminals
    /// began on. Worth offering only on a colour panel: a grey one draws it
    /// as [`Self::Dark`].
    Green = 3,
}

impl TerminalLook {
    /// Every look, in wire order.
    pub const ALL: [Self; 4] = [Self::Paper, Self::Dark, Self::Sand, Self::Green];

    /// The look a wire value names, or `None` for one this build does not
    /// know.
    #[must_use]
    pub const fn from_wire(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Paper),
            1 => Some(Self::Dark),
            2 => Some(Self::Sand),
            3 => Some(Self::Green),
            _ => None,
        }
    }

    /// Whether a greyscale panel draws this look as one of the others.
    #[must_use]
    pub const fn needs_colour(self) -> bool {
        matches!(self, Self::Sand | Self::Green)
    }
}

/// The navy under a dark terminal on a colour panel: so deep it keeps paper
/// characters at the contrast they have on black, and still the dark blue of
/// a desktop terminal.
pub const TERMINAL_NAVY: [u8; 3] = [0x11, 0x22, 0x44];
/// The sand under a sand terminal on a colour panel. Stronger than an
/// editor's cream, which a reflective panel renders as paper; light enough
/// that ink characters keep the contrast they have on paper.
pub const TERMINAL_SAND: [u8; 3] = [0xEE, 0xDD, 0xAA];
/// The bottle green under a green terminal on a colour panel.
pub const TERMINAL_GREEN: [u8; 3] = [0x00, 0x44, 0x22];

const _: () = assert!(
    on_panel(TERMINAL_NAVY) && on_panel(TERMINAL_SAND) && on_panel(TERMINAL_GREEN),
    "a terminal's field must be one of the panel's 4096 colours"
);

/// The two shades every accent is made of.
///
/// Two and not one, because one colour cannot carry both ink and paper text at
/// a contrast a reflective panel needs. The tint is light enough for ink and
/// the strong shade dark enough for paper, and the painter never puts either
/// under the other kind of text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shades {
    /// For a band with ink text on it: the top bar, a banner.
    pub tint: [u8; 3],
    /// For a fill with paper text on it, and for marks: the primary control,
    /// a selected destination, a switch that is on.
    pub strong: [u8; 3],
}

/// The sixteen levels a Kaleido 3 panel resolves in each channel, as the
/// 8-bit values that land exactly on them.
///
/// A channel value that is not one of these is rounded by the controller to
/// the nearest that is, so a shade built from any other values is not the
/// shade that reaches the panel. Every shade in this module is checked
/// against this at compile time.
pub const PANEL_LEVEL: u8 = 17;

/// The grey of a dark chess or draughts square on a greyscale panel: the
/// thirteenth of the sixteen levels, two short of paper.
const SQUARE_DARK_GREY: u8 = PANEL_LEVEL * 13;

const fn on_panel(colour: [u8; 3]) -> bool {
    colour[0] % PANEL_LEVEL == 0 && colour[1] % PANEL_LEVEL == 0 && colour[2] % PANEL_LEVEL == 0
}

const fn shades(tint: [u8; 3], strong: [u8; 3]) -> Shades {
    assert!(
        on_panel(tint),
        "a tint must be one of the panel's 4096 colours"
    );
    assert!(
        on_panel(strong),
        "a strong shade must be one of the panel's 4096 colours"
    );
    Shades { tint, strong }
}

const fn wash(colour: [u8; 3]) -> [u8; 3] {
    assert!(
        on_panel(colour),
        "a wash must be one of the panel's 4096 colours"
    );
    colour
}

impl Accent {
    /// Every accent, in wire order, so a test can hold a rule over all of them.
    pub const ALL: [Self; 9] = [
        Self::Cobalt,
        Self::Red,
        Self::Orange,
        Self::Amber,
        Self::Green,
        Self::Teal,
        Self::Blue,
        Self::Purple,
        Self::Brown,
    ];

    /// The accent a wire byte names, or `None` for zero and for any value this
    /// build has no name for. See the type's note on why unknown is not an
    /// error.
    #[must_use]
    pub const fn from_wire(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::Cobalt),
            2 => Some(Self::Red),
            3 => Some(Self::Orange),
            4 => Some(Self::Amber),
            5 => Some(Self::Green),
            6 => Some(Self::Teal),
            7 => Some(Self::Blue),
            8 => Some(Self::Purple),
            9 => Some(Self::Brown),
            _ => None,
        }
    }

    #[must_use]
    pub const fn wire_value(self) -> u8 {
        self as u8
    }

    /// The name an accent is written under in a manifest or a diagnostic.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Cobalt => "cobalt",
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Amber => "amber",
            Self::Green => "green",
            Self::Teal => "teal",
            Self::Blue => "blue",
            Self::Purple => "purple",
            Self::Brown => "brown",
        }
    }

    /// The accent's two shades.
    ///
    /// The tints sit between a fifth and a half of the way down from paper and
    /// the strong shades in the bottom third, which is where the contrast
    /// rules in the tests put them. Hues were chosen to stay apart from one
    /// another after the filter has flattened them: a warm red, an orange that
    /// is not a red, an amber that is not an orange, and a blue kept away from
    /// the platform's cobalt.
    #[must_use]
    pub const fn shades(self) -> Shades {
        match self {
            Self::Cobalt => shades([0x66, 0x99, 0xDD], [0x11, 0x44, 0xAA]),
            Self::Red => shades([0xFF, 0x77, 0x66], [0x99, 0x11, 0x11]),
            Self::Orange => shades([0xFF, 0x88, 0x33], [0x99, 0x33, 0x00]),
            Self::Amber => shades([0xFF, 0xCC, 0x33], [0x77, 0x44, 0x00]),
            Self::Green => shades([0x88, 0xDD, 0x88], [0x11, 0x66, 0x22]),
            Self::Teal => shades([0x77, 0xDD, 0xDD], [0x00, 0x55, 0x55]),
            Self::Blue => shades([0x88, 0xBB, 0xFF], [0x11, 0x33, 0x88]),
            Self::Purple => shades([0xBB, 0x99, 0xEE], [0x44, 0x22, 0x88]),
            Self::Brown => shades([0xDD, 0xBB, 0x99], [0x55, 0x33, 0x11]),
        }
    }

    /// The accent's lightest shade: the wash behind words a reader marked.
    ///
    /// A third shade rather than the tint, because the tint was made for a
    /// bar with a few heavy words on it and a highlight lies behind body type
    /// for lines at a time. Each wash is about as light as the grey one a
    /// greyscale panel draws, so marked words read as easily in colour as
    /// they do in grey, and far enough from its neighbours in hue that two
    /// highlights on one page are told apart after the filter has flattened
    /// them. On a dark screen the frame's reversal turns each into a deep
    /// shade of the same hue under paper-coloured type.
    #[must_use]
    pub const fn wash(self) -> [u8; 3] {
        match self {
            Self::Cobalt => wash([0xBB, 0xCC, 0xEE]),
            Self::Red => wash([0xFF, 0xBB, 0xBB]),
            Self::Orange => wash([0xFF, 0xCC, 0x99]),
            Self::Amber => wash([0xFF, 0xEE, 0x88]),
            Self::Green => wash([0xBB, 0xEE, 0xBB]),
            Self::Teal => wash([0xAA, 0xEE, 0xEE]),
            Self::Blue => wash([0xBB, 0xDD, 0xFF]),
            Self::Purple => wash([0xDD, 0xCC, 0xFF]),
            Self::Brown => wash([0xEE, 0xDD, 0xCC]),
        }
    }
}

/// What one role is painted with: a grey, or a colour.
///
/// A colour paint carries its own luminance into the grey plane, so a frame
/// is one picture whichever plane is read. Greys convert from the tone
/// constants, so every painter call that still names a tone is unchanged.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Paint {
    Grey(u8),
    Colour([u8; 3]),
}

impl From<u8> for Paint {
    fn from(tone: u8) -> Self {
        Self::Grey(tone)
    }
}

impl Paint {
    /// The grey this paint lands in the grey plane as.
    #[must_use]
    pub const fn luma(self) -> u8 {
        match self {
            Self::Grey(value) => value,
            Self::Colour(colour) => crate::luma(colour),
        }
    }
}

/// The roles of one screen resolved for one panel.
///
/// Built once per paint from the chrome's appearance and the screen's accent,
/// so every arm of the painter asks for a role and none of them decides for
/// itself whether the panel has colour. On a grey panel every role answers
/// with the tone it has always been, which is what keeps the greyscale frame
/// identical to the one drawn before this type existed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Palette {
    appearance: Appearance,
    /// The screen's own accent, or `None` for the platform's.
    accent: Option<Accent>,
}

impl Palette {
    #[must_use]
    pub const fn new(appearance: Appearance, accent: Option<Accent>) -> Self {
        Self { appearance, accent }
    }

    /// Every role in grey, whatever the screen asked for.
    #[must_use]
    pub const fn grey() -> Self {
        Self::new(Appearance::Grey, None)
    }

    pub(crate) const fn colour(self) -> bool {
        matches!(self.appearance, Appearance::Colour)
    }

    const fn shades(self) -> Shades {
        match self.accent {
            Some(accent) => accent.shades(),
            None => Accent::Cobalt.shades(),
        }
    }

    /// The top bar's field: paper, on every panel.
    ///
    /// It wore the accent's tint for a while, a band of the application's
    /// colour across the top of every screen. A reflective colour panel
    /// renders a tint as a dull wash, and a wash ten millimetres tall under a
    /// white status band was the heaviest thing on the screen and said the
    /// least. The stock reader on the same panel keeps its bars on paper and
    /// spends its one colour on the thing that is current; this does the
    /// same, and the accent moved to the line under the bar
    /// ([`Self::bar_rule`]).
    #[must_use]
    pub const fn bar(self) -> Paint {
        Paint::Grey(tone::PAPER)
    }

    /// The line that closes the top bar, when it is drawn in colour.
    ///
    /// The accent's strong shade on a colour panel, for a screen that named
    /// one, and `None` everywhere else, which draws the grey rule every
    /// screen has always had. A line of a strong shade keeps its colour on
    /// the panel where a tint loses it, and it carries the application's
    /// colour the way a newspaper carries a section's: a rule under the
    /// running head, not a banner.
    #[must_use]
    pub const fn bar_rule(self) -> Option<Paint> {
        match self.accent {
            Some(accent) if self.colour() => Some(Paint::Colour(accent.shades().strong)),
            _ => None,
        }
    }

    /// The field under a terminal drawn in `look`.
    ///
    /// A grey panel has two answers, ink for the dark looks and paper for the
    /// light ones, so sand on a Clara BW is paper and bottle green is ink. A
    /// colour panel draws each in its own shade rather than the accent: the
    /// field covers most of the screen, and at that size an application's
    /// colour would be a wash.
    #[must_use]
    pub const fn terminal_field(self, look: TerminalLook) -> Paint {
        match (look, self.colour()) {
            (TerminalLook::Paper, _) | (TerminalLook::Sand, false) => Paint::Grey(tone::PAPER),
            (TerminalLook::Dark | TerminalLook::Green, false) => Paint::Grey(tone::INK),
            (TerminalLook::Dark, true) => Paint::Colour(TERMINAL_NAVY),
            (TerminalLook::Sand, true) => Paint::Colour(TERMINAL_SAND),
            (TerminalLook::Green, true) => Paint::Colour(TERMINAL_GREEN),
        }
    }

    /// Whether the characters on a terminal in `look` are paper rather than
    /// ink. Every look is one or the other on every panel, so the grid is
    /// never coloured text: colour on this panel is half the resolution of
    /// grey, and a coloured glyph comes out fringed.
    #[must_use]
    pub const fn terminal_field_is_dark(self, look: TerminalLook) -> bool {
        matches!(look, TerminalLook::Dark | TerminalLook::Green)
    }

    /// The one loud thing on the screen, and the marks that say "this one":
    /// the primary control's fill, the selected destination's bar, a chip
    /// that is on, a switch that is on, a ticked box, a chosen option, the
    /// filled part of a progress bar, the steps already taken.
    ///
    /// Ink on a grey panel. The accent's strong shade on a colour panel, and
    /// the platform's cobalt when the screen has no accent, so that a control
    /// is the same control in every application.
    #[must_use]
    pub const fn emphasis(self) -> Paint {
        if self.colour() {
            Paint::Colour(self.shades().strong)
        } else {
            Paint::Grey(tone::INK)
        }
    }

    /// A banner's field, by what it is telling the reader.
    ///
    /// These are the platform's colours rather than the application's, for
    /// the same reason every phone draws its own red for an error: a reader
    /// learns them once. A neutral banner stays on the quiet surface it has
    /// always sat on, and on a grey panel so do all of them.
    #[must_use]
    pub const fn banner(self, level: BannerLevel) -> Paint {
        if !self.colour() {
            return Paint::Grey(tone::SURFACE);
        }
        match level {
            BannerLevel::Info => Paint::Grey(tone::SURFACE),
            BannerLevel::Attention => Paint::Colour(Accent::Amber.shades().tint),
            BannerLevel::Success => Paint::Colour(Accent::Green.shades().tint),
            BannerLevel::Error => Paint::Colour(Accent::Red.shades().tint),
        }
    }

    /// The heavy bar down an attention banner's leading edge. Ink on a grey
    /// panel; amber's strong shade on a colour one, so the edge and the field
    /// are one colour at two weights rather than a black bar on yellow.
    #[must_use]
    pub const fn banner_edge(self) -> Paint {
        if self.colour() {
            Paint::Colour(Accent::Amber.shades().strong)
        } else {
            Paint::Grey(tone::INK)
        }
    }

    /// Where the reader is working: the word a crossword is solving, the
    /// square a finger is on, a cell picked out of a grid.
    ///
    /// The quiet surface grey on a greyscale panel, as it always was, and the
    /// accent's tint on a colour one. A tint rather than the strong shade
    /// because the marks on these cells are letters and digits that stay in
    /// ink, and ink wants a light field under it.
    #[must_use]
    pub const fn selection_field(self) -> Paint {
        if self.colour() {
            Paint::Colour(self.shades().tint)
        } else {
            Paint::Grey(tone::SURFACE)
        }
    }

    /// The wash behind words the reader marked.
    ///
    /// The quiet surface grey on a greyscale panel, whatever the highlight
    /// asked for, which is the wash every highlight had before one could name
    /// a colour. On a colour panel a highlight that names an accent takes that
    /// accent's wash, and one that names none stays grey: the colour is the
    /// highlight's own, never the screen's, so two on one page can differ.
    #[must_use]
    pub const fn highlight(self, tint: Option<Accent>) -> Paint {
        match tint {
            Some(accent) if self.colour() => Paint::Colour(accent.wash()),
            _ => Paint::Grey(tone::SURFACE),
        }
    }

    /// The dark squares of a board, and the shaded points of a backgammon
    /// table.
    ///
    /// Brown rather than the application's accent, whatever the accent is,
    /// because a board is a board: chess has been played on light and dark
    /// wood for as long as it has been played, and a reader opening a game on
    /// this panel should see the board they know rather than the application's
    /// colour. Surface grey on a greyscale panel.
    #[must_use]
    pub const fn board_dark(self) -> Paint {
        if self.colour() {
            Paint::Colour(Accent::Brown.shades().tint)
        } else {
            Paint::Grey(tone::SURFACE)
        }
    }

    /// The dark squares of a chess or draughts board.
    ///
    /// The same brown as [`Self::board_dark`] on a colour panel. On a
    /// greyscale panel it is a step deeper than the surface grey, because
    /// these squares meet with no rule between them and the difference in
    /// tone is all that draws the board. The surface grey sits one level off
    /// paper on a sixteen-level panel, and without rules the board faded to a
    /// sheet of paper with pieces on it. Two levels off is still light enough
    /// that a black piece and the outline of a white one both stand out.
    #[must_use]
    pub const fn square_dark(self) -> Paint {
        if self.colour() {
            self.board_dark()
        } else {
            Paint::Grey(SQUARE_DARK_GREY)
        }
    }

    /// The field under a light chess or draughts square that is marked.
    ///
    /// The accent's tint on a colour panel. Paper on a greyscale one, because
    /// the grey that marks a selected cell elsewhere is near enough the dark
    /// squares' grey that a marked light square read as a dark one and the
    /// board seemed to lose its pattern. The heavy outline is the mark there.
    #[must_use]
    pub const fn square_selected(self) -> Paint {
        if self.colour() {
            self.selection_field()
        } else {
            Paint::Grey(tone::PAPER)
        }
    }

    /// The field under a text entry whose value was refused.
    ///
    /// The platform's red tint on a colour panel, so the field itself says
    /// what the note under it says in words. Paper on a greyscale panel, which
    /// is what the inside of a field has always been, so painting it changes
    /// nothing there.
    #[must_use]
    pub const fn field_error(self) -> Paint {
        if self.colour() {
            Paint::Colour(Accent::Red.shades().tint)
        } else {
            Paint::Grey(tone::PAPER)
        }
    }

    /// The battery mark in the status band.
    ///
    /// Red at [`LOW_BATTERY_PERCENT`] and below, green while charging, and
    /// ink the rest of the time, which is most of the time: the colour is for
    /// the two states that mean something is happening to the reader, not a
    /// gauge. Ink on a greyscale panel, where the number beside the mark
    /// carries the whole message, as it always has.
    #[must_use]
    pub const fn battery(self, level: Percent, charging: bool) -> Paint {
        if !self.colour() {
            return Paint::Grey(tone::INK);
        }
        if charging {
            Paint::Colour(Accent::Green.shades().strong)
        } else if level.get() <= LOW_BATTERY_PERCENT {
            Paint::Colour(Accent::Red.shades().strong)
        } else {
            Paint::Grey(tone::INK)
        }
    }

    /// The radio mark in the status band.
    ///
    /// Amber when the radio is on and nothing gets through, which is the one
    /// state a reader has to act on and the one that is otherwise easiest to
    /// mistake for a working connection. Off is drawn struck through and
    /// stays ink: it is a choice, not a fault. Every working strength is ink.
    #[must_use]
    pub const fn signal(self, signal: Signal) -> Paint {
        if self.colour() && matches!(signal, Signal::Disconnected) {
            Paint::Colour(Accent::Amber.shades().strong)
        } else {
            Paint::Grey(tone::INK)
        }
    }
}
