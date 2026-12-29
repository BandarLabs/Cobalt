//! What the layout has to know of the styles of a box, as numbers and words
//! that need no more reading.

use std::cell::OnceCell;
use std::rc::Rc;

/// Names of lines and areas of a grid.
pub type Ident = std::sync::Arc<str>;

/// A length as it was asked for.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Len {
    /// Also stands for `none` and `normal`.
    #[default]
    Auto,
    Px(f32),
    /// A share of a whole: 0.5 for `50%`.
    Part(f32),
    /// A sum that mixes both, kept by the flow under this number.
    Math(u32),
    MinContent,
    MaxContent,
    FitContent,
    Stretch,
}
impl Len {
    pub const ZERO: Len = Len::Px(0.0);
    pub fn is_auto(self) -> bool {
        self == Len::Auto
    }
    /// One that has a number, be it a share of something.
    pub fn is_number(self) -> bool {
        matches!(self, Len::Px(_) | Len::Part(_) | Len::Math(_))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Display {
    #[default]
    Inline,
    InlineBlock,
    Block,
    /// A block that keeps floats in.
    FlowRoot,
    ListItem,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    Table,
    InlineTable,
    /// `thead`, `tbody` and `tfoot`, by where they go.
    HeadGroup,
    RowGroup,
    FootGroup,
    Row,
    Cell,
    ColumnGroup,
    Column,
    Caption,
    /// Small text that stands above what comes before it in the same line.
    RubyText,
}
impl Display {
    pub fn is_inline(self) -> bool {
        use Display::*;
        matches!(
            self,
            Inline | InlineBlock | InlineFlex | InlineGrid | InlineTable
        )
    }
    pub fn is_table(self) -> bool {
        matches!(self, Display::Table | Display::InlineTable)
    }
    pub fn is_flex(self) -> bool {
        matches!(self, Display::Flex | Display::InlineFlex)
    }
    pub fn is_grid(self) -> bool {
        matches!(self, Display::Grid | Display::InlineGrid)
    }
    /// A part of a table that is nothing outside of one.
    pub fn is_table_part(self) -> bool {
        use Display::*;
        self.is_group() || matches!(self, Row | Cell | ColumnGroup | Column | Caption)
    }
    pub fn is_group(self) -> bool {
        matches!(
            self,
            Display::HeadGroup | Display::RowGroup | Display::FootGroup
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Position {
    #[default]
    Static,
    Relative,
    Absolute,
    Fixed,
    Sticky,
}
impl Position {
    /// Taken out of the flow.
    pub fn is_out(self) -> bool {
        matches!(self, Position::Absolute | Position::Fixed)
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Float {
    #[default]
    None,
    Left,
    Right,
}
/// A height on a line that a block may begin or end at.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    /// As high or as low as any letter of the font goes.
    Letters,
    Capital,
    Small,
    /// What the letters stand on.
    Line,
}
/// Which floats a box goes below: those at the left, those at the right.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Clear {
    pub left: bool,
    pub right: bool,
}
impl Clear {
    pub fn is_any(self) -> bool {
        self.left || self.right
    }
    pub fn add(&mut self, side: Float) {
        self.left |= side == Float::Left;
        self.right |= side == Float::Right;
    }
    /// Whether some side is in both.
    pub fn meets(self, other: Clear) -> bool {
        (self.left && other.left) || (self.right && other.right)
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Overflow {
    #[default]
    Visible,
    /// Cut off, and not even a script can scroll it.
    Clip,
    Hidden,
    /// `auto` and `scroll`.
    Scroll,
}
impl Overflow {
    pub fn scrolls(self) -> bool {
        matches!(self, Overflow::Hidden | Overflow::Scroll)
    }
}

/// `text-justify`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Justify {
    /// Between words, and between letters of scripts without spaces.
    #[default]
    Usual,
    None,
    Words,
    Letters,
}

/// Where a box ends that does not show all that is in it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Clamp {
    /// After so many lines.
    pub lines: Option<u16>,
    /// Where it is as high as it may be.
    pub fits: bool,
    /// What stands at the end of the last line then.
    pub mark: Option<Rc<str>>,
    /// A word that has no room beside the mark may be cut.
    pub cuts: bool,
    /// By the old rules any word may be, and margins at the end do not count.
    pub is_old: bool,
}
/// Which way lines follow each other and letters go.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Mode {
    /// Lines run from top to bottom.
    pub vertical: bool,
    /// The first line is at the right, for vertical ones.
    pub from_right: bool,
    /// Lines begin at the right, or at the bottom for vertical ones.
    pub reversed: bool,
}
impl Mode {
    /// The axis along lines: 0 for the horizontal one.
    pub fn line(self) -> usize {
        usize::from(self.vertical)
    }
    pub fn block(self) -> usize {
        usize::from(!self.vertical)
    }
    /// The side of a box that its first line is at, of top, right, bottom and
    /// left.
    pub fn side_before(self) -> usize {
        self.sides([0, 1, 2, 3]).before
    }
    /// Something for the direction of the lines, and something for the other.
    pub fn of<T>(self, line: T, block: T) -> [T; 2] {
        match self.vertical {
            true => [block, line],
            false => [line, block],
        }
    }
    /// Sides given as top, right, bottom, left as those before and after a
    /// block, and at the start and the end of a line.
    pub fn sides<T: Copy>(self, [top, right, bottom, left]: [T; 4]) -> Sides<T> {
        let (before, after) = match (self.vertical, self.from_right) {
            (false, _) => (top, bottom),
            (true, true) => (right, left),
            (true, false) => (left, right),
        };
        let (start, end) = if self.vertical {
            (top, bottom)
        } else {
            (left, right)
        };
        let (start, end) = if self.reversed {
            (end, start)
        } else {
            (start, end)
        };
        Sides {
            before,
            after,
            start,
            end,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Sides<T> {
    pub before: T,
    pub after: T,
    pub start: T,
    pub end: T,
}
impl Sides<f32> {
    pub fn along(&self) -> f32 {
        self.start + self.end
    }
    pub fn across(&self) -> f32 {
        self.before + self.after
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TextAlign {
    /// Room is left between letters of the scripts that have no spaces, and
    /// half as much at either end.
    Around,
    /// The same, with nothing left at either end. A single letter stands in
    /// the middle.
    Between,
    #[default]
    Start,
    End,
    Center,
    Left,
    Right,
    Justify,
}
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum VerticalAlign {
    #[default]
    Baseline,
    Sub,
    Super,
    Middle,
    /// The middle of it stands on the line.
    MiddleOnLine,
    TextTop,
    TextBottom,
    Top,
    Bottom,
    /// Above the baseline, as a length or a share of the height of the line.
    Raise(Len),
}
/// How far an annotation can project beyond its base text.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RubyOverhang {
    #[default]
    Auto,
    None,
    Spaces,
}
/// What becomes of white space.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Space {
    /// Runs of it become one.
    pub collapse: bool,
    /// Ends of lines in the text stay.
    pub keep_breaks: bool,
    /// Each preserved space takes room, even at the end of a line, and
    /// offers a break after it.
    pub break_spaces: bool,
    pub wrap: bool,
}
impl Default for Space {
    fn default() -> Self {
        Space {
            collapse: true,
            keep_breaks: false,
            break_spaces: false,
            wrap: true,
        }
    }
}
/// How strictly lines keep signs of Chinese and Japanese off their beginning.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Strict {
    #[default]
    Usual,
    /// Small letters do not stand there either.
    Yes,
    /// Marks of repetition and others do, as in narrow columns.
    No,
}
/// Where lines may break beside the usual places.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Breaks {
    #[default]
    Usual,
    /// Between any two letters, but not where signs hold on to them.
    All,
    /// Between any two letters and signs.
    Anywhere,
    /// Only between phrases, in the languages whose phrases can be told.
    Phrases,
    /// Not even between letters that usually allow it.
    Keep,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Font {
    /// The families asked for, in small letters, with commas between them.
    pub family: Rc<str>,
    pub size: f32,
    pub weight: f32,
    pub italic: bool,
    /// How wide the letters are drawn, in percent.
    pub stretch: f32,
    /// More room after each letter, and after each word.
    pub letter: f32,
    pub word: f32,
    /// What few styles say. Nothing here is the usual.
    pub details: Option<Rc<FontDetails>>,
}
/// What the letters of a font are asked to do beyond the usual.
#[derive(Clone, PartialEq, Debug)]
pub struct FontDetails {
    /// Features by their names of four letters, as `tnum`, and how much of
    /// each. The high level properties say the same: `font-kerning: none` is
    /// `kern` 0.
    pub features: Vec<([u8; 4], u32)>,
    /// The axes of `font-variation-settings`.
    pub axes: Vec<([u8; 4], f32)>,
    /// `font-optical-sizing: auto`.
    pub optical: bool,
    /// Whether a missing heavier or slanted face may be made up, which
    /// `font-synthesis` forbids.
    pub fake_bold: bool,
    pub fake_italic: bool,
    /// `font-size-adjust`: letters of every face are to be as high as this
    /// share of the size, or as those of the first one if it is not told.
    pub adjust: Option<(Letters, Option<f32>)>,
    /// How letters stand on lines that run downwards.
    pub turned: Turned,
    /// `text-spacing-trim: space-all`: signs that fill only half of their room
    /// keep the other half, whatever is beside them.
    pub keeps_halves: bool,
    /// `text-autospace`.
    pub apart: Apart,
    /// `font-variant-emoji`.
    pub pictured: Pictured,
}
/// Which of the signs that may be a letter or a picture are shown as pictures,
/// where the text does not say so itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pictured {
    /// Those that Unicode says are pictures by themselves.
    #[default]
    Usual,
    Never,
    Always,
}
/// What gets some room between it and letters of Chinese and Japanese.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Apart {
    pub letters: bool,
    pub numbers: bool,
}
impl Apart {
    pub fn is_any(self) -> bool {
        self.letters || self.numbers
    }
}
/// `text-orientation` and `text-combine-upright`, for text that is written
/// from top to bottom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Turned {
    /// Those of Chinese and Japanese stand, and the others lie on their side.
    #[default]
    Mixed,
    /// All of them lie on their right side.
    Sideways,
    /// All of them lie on their left side, and lines run upwards.
    Upward,
    /// Each of them stands.
    Upright,
    /// They stand side by side in the room of one.
    Together,
}
/// Which letters it is that are to be so high.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Letters {
    Small,
    Capital,
}
impl Default for FontDetails {
    fn default() -> Self {
        FontDetails {
            features: Vec::new(),
            axes: Vec::new(),
            optical: true,
            fake_bold: true,
            fake_italic: true,
            adjust: None,
            turned: Turned::Mixed,
            keeps_halves: false,
            apart: Apart::default(),
            pictured: Pictured::Usual,
        }
    }
}
impl Font {
    pub fn turned(&self) -> Turned {
        self.details.as_ref().map_or(Turned::Mixed, |d| d.turned)
    }
    pub fn keeps_halves(&self) -> bool {
        self.details.as_ref().is_some_and(|d| d.keeps_halves)
    }
    pub fn apart(&self) -> Apart {
        self.details.as_ref().map_or(Apart::default(), |d| d.apart)
    }
}
impl Default for Font {
    fn default() -> Self {
        Font {
            family: "serif".into(),
            size: 16.0,
            weight: 400.0,
            italic: false,
            stretch: 100.0,
            letter: 0.0,
            word: 0.0,
            details: None,
        }
    }
}

/// Where an item stands in the room it has.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AlignItems {
    Start,
    End,
    /// The side at which the lines or the blocks in the item itself begin.
    SelfStart,
    SelfEnd,
    /// Sides of the page, which only count along the way from one to the other.
    Left,
    Right,
    /// The side its line begins at, whichever that is.
    FlexStart,
    FlexEnd,
    Center,
    Baseline,
    LastBaseline,
    Stretch,
    /// As is usual for its kind, whatever the box around it says of all its
    /// items.
    Normal,
}
impl AlignItems {
    /// What goes for an item of what it says itself and what is said of all of
    /// them.
    pub(crate) fn of(own: Option<Self>, all: Option<Self>) -> Option<Self> {
        own.or(all).filter(|a| *a != AlignItems::Normal)
    }
    /// The same where things go the other way than the lines and blocks do.
    pub(crate) fn the_other_way(self) -> Self {
        match self {
            AlignItems::FlexStart => AlignItems::FlexEnd,
            AlignItems::FlexEnd => AlignItems::FlexStart,
            s => s,
        }
    }
    /// The same for one that has no others beside it which it could stand on a
    /// line with.
    pub(crate) fn alone(side: Option<Self>) -> Option<Self> {
        side.map(|a| match a {
            AlignItems::Baseline => AlignItems::Start,
            AlignItems::LastBaseline => AlignItems::End,
            a => a,
        })
    }
}
/// What is done with room that is left between and around things.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AlignContent {
    Start,
    End,
    Left,
    Right,
    FlexStart,
    FlexEnd,
    Center,
    Stretch,
    SpaceBetween,
    SpaceEvenly,
    SpaceAround,
}
impl AlignContent {
    /// The same where things go the other way than the lines and blocks do.
    pub(crate) fn the_other_way(self) -> Self {
        match self {
            AlignContent::FlexStart => AlignContent::FlexEnd,
            AlignContent::FlexEnd => AlignContent::FlexStart,
            s => s,
        }
    }
}
/// Which of the ways to stand are `safe`: what is larger than its room begins
/// where that does, and does not go out where nobody can scroll to. Along lines
/// comes before across them.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Safe {
    pub items: [bool; 2],
    pub own: [bool; 2],
    pub content: [bool; 2],
    /// Those that are said to go out wherever it takes them, for the item
    /// itself and for its contents across lines. Where neither is said, some
    /// boxes hold back.
    pub own_unsafe: [bool; 2],
    pub content_unsafe: bool,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FlexDirection {
    #[default]
    Row,
    Column,
    RowReverse,
    ColumnReverse,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FlexWrap {
    #[default]
    NoWrap,
    Wrap,
    WrapReverse,
}

/// The most that a track of a grid may take.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Most {
    Is(Len),
    /// A part of what the others leave, `fr`.
    Part(f32),
    /// What its contents want, up to this.
    Fit(Len),
}
/// A row or a column of a grid.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Track {
    pub least: Len,
    pub most: Most,
}
impl Track {
    pub const AUTO: Track = Track {
        least: Len::Auto,
        most: Most::Is(Len::Auto),
    };
}
/// Tracks and the names of the lines around them, of which there is one more.
#[derive(Clone, PartialEq, Debug)]
pub struct List {
    pub tracks: Vec<Track>,
    pub names: Vec<Vec<Ident>>,
}
impl Default for List {
    fn default() -> Self {
        List {
            tracks: Vec::new(),
            names: vec![Vec::new()],
        }
    }
}
impl List {
    /// Puts another list after this one. Where they meet is one line.
    pub fn join(&mut self, other: &List) {
        self.tracks.extend_from_slice(&other.tracks);
        let mut names = other.names.iter().cloned();
        if let (Some(last), Some(first)) = (self.names.last_mut(), names.next()) {
            last.extend(first);
        }
        self.names.extend(names);
    }
}
/// Tracks that come as often as there is room for them.
#[derive(Clone, PartialEq, Debug)]
pub struct Again {
    pub list: List,
    /// Those nothing stands in take no room.
    pub fits: bool,
}
/// The rows or the columns that were asked for.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Template {
    pub before: List,
    pub again: Option<Again>,
    pub after: List,
    /// They are those of the grid it is in. The lists only name lines then.
    pub follows: bool,
}
/// A named area, from the first row and column, counted from zero, up to the
/// one after the last.
#[derive(Clone, PartialEq, Debug)]
pub struct Area {
    pub name: Ident,
    pub rows: [u16; 2],
    pub columns: [u16; 2],
}
/// Where an item begins or ends.
#[derive(Clone, PartialEq, Debug, Default)]
pub enum Spot {
    #[default]
    Auto,
    /// From one, or from the end with -1.
    Line(i32),
    /// The line of an area, or the one with this name that has this number.
    Named(Ident, Option<i32>),
    Span(u16),
    SpanTo(Ident, u16),
}

/// How the items of a grid with lanes find their places.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Lanes {
    /// The lanes are rows, and items follow each other along the columns.
    pub rows: bool,
    /// How much further in an item may stand than it has to, so that it comes
    /// after the one before it. Nothing stands for any distance.
    pub slack: Option<Len>,
    /// Later items may go back to where there is room.
    pub dense: bool,
    /// The last lane is filled first, and then the one before it.
    pub tracks_back: bool,
    /// Items follow each other from the end of their lanes to the start.
    pub fills_back: bool,
}

/// Which of its lines counts for where a box stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Baseline {
    /// The last one of a block, and the first one of anything else.
    #[default]
    Usual,
    First,
    Last,
}

/// What flexible boxes and grids ask for, about the box and what is in it.
#[derive(Clone, PartialEq, Debug)]
pub struct Tracks {
    /// A grid that has tracks one way only.
    pub lanes: Option<Lanes>,
    pub direction: FlexDirection,
    pub wrap: FlexWrap,
    /// The lines of a flexible box are to be as long as each other, and there
    /// are to be at least so many of them.
    pub balances: bool,
    pub line_count: u32,
    pub grow: f32,
    pub shrink: f32,
    pub basis: Len,
    /// Whether that basis is what the box makes of itself, its shape included,
    /// whatever size its style names.
    pub by_content: bool,
    pub order: i32,
    pub align_items: Option<AlignItems>,
    pub align_self: Option<AlignItems>,
    pub justify_items: Option<AlignItems>,
    pub justify_self: Option<AlignItems>,
    pub align_content: Option<AlignContent>,
    pub justify_content: Option<AlignContent>,
    pub safe: Safe,
    pub rows: Template,
    pub columns: Template,
    pub auto_rows: Vec<Track>,
    pub auto_columns: Vec<Track>,
    /// Items fill one column after the other.
    pub by_column: bool,
    /// Later items may go back to where there is room.
    pub dense: bool,
    pub areas: Vec<Area>,
    pub row: [Spot; 2],
    pub column: [Spot; 2],
}
impl Default for Tracks {
    fn default() -> Self {
        Tracks {
            lanes: None,
            direction: FlexDirection::Row,
            wrap: FlexWrap::NoWrap,
            balances: false,
            line_count: 1,
            grow: 0.0,
            shrink: 1.0,
            basis: Len::Auto,
            by_content: false,
            order: 0,
            align_items: None,
            align_self: None,
            justify_items: None,
            justify_self: None,
            align_content: None,
            justify_content: None,
            safe: Safe::default(),
            rows: Template::default(),
            columns: Template::default(),
            auto_rows: Vec::new(),
            auto_columns: Vec::new(),
            by_column: false,
            dense: false,
            areas: Vec::new(),
            row: [Spot::Auto, Spot::Auto],
            column: [Spot::Auto, Spot::Auto],
        }
    }
}

/// How the direction of a box within lines counts for the text around it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Bidi {
    /// Not at all.
    #[default]
    Normal,
    Embed,
    Isolate,
    Override,
    IsolateOverride,
    /// It goes as its first letter does.
    Plaintext,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Style {
    pub display: Display,
    pub position: Position,
    /// Down to where its first line is cut off, and up to where its last.
    pub trim: [Option<Edge>; 2],
    /// It would stand along a line if it had not been taken out of the page.
    pub was_inline: bool,
    /// Boxes placed by hand inside of it are measured from it, as with a
    /// `transform`. The second is for those that are `fixed`.
    pub holds: bool,
    pub holds_fixed: bool,
    /// Nothing outside stands on its lines.
    pub apart: bool,
    pub float: Float,
    pub clear: Clear,
    /// Width and height, `Auto` in the largest ones for `none`.
    pub size: [Len; 2],
    pub min: [Len; 2],
    pub max: [Len; 2],
    /// The size holds with padding and borders.
    pub border_box: bool,
    /// Width by height, and whether a natural one goes first.
    pub ratio: Option<(f32, bool)>,
    /// Sides go top, right, bottom, left.
    pub margin: [Len; 4],
    /// What comes first in it has no margin above, and what comes last none
    /// below, as far as those touch its own edges.
    pub trims: [bool; 2],
    pub padding: [Len; 4],
    pub border: [f32; 4],
    pub inset: [Len; 4],
    pub overflow: [Overflow; 2],
    pub mode: Mode,
    pub font: Rc<Font>,
    /// `None` for what the font asks for.
    pub line_height: Option<f32>,
    pub align: TextAlign,
    /// Blocks that are narrower than their room go where lines go.
    pub align_blocks: bool,
    /// The same for lines that a paragraph or a break ends, if it is another.
    pub align_last: Option<TextAlign>,
    pub indent: Len,
    /// It is for all lines but those it is for otherwise.
    pub indent_hangs: bool,
    /// Lines after a break count as first ones for it.
    pub indent_each: bool,
    pub space: Space,
    pub ruby_overhang: RubyOverhang,
    /// Where small text stands above words that are wider, and those under
    /// small text that is wider than they are.
    pub ruby_align: TextAlign,
    /// Small text stands below the words.
    pub ruby_under: bool,
    /// It holds the words that small text stands above.
    pub ruby_base: bool,
    /// How far apart the stops of tabs are: so much, and so many spaces.
    pub tab: [f32; 2],
    pub ends: Ends,
    /// How words are parted at the end of a line, where that is not as usual.
    pub parting: Option<Rc<Parting>>,
    /// Sizes that are worked out from those that the other fields name.
    pub resize: Option<Rc<Resize>>,
    /// Only a part of it is shown, and what comes after that is not.
    pub clamp: Option<Rc<Clamp>>,
    pub breaks: Breaks,
    pub strict: Strict,
    /// A word that is too long for a line may be cut anywhere. The second is
    /// for `anywhere`, which counts for the narrowest width too.
    pub cut_words: (bool, bool),
    pub bidi: Bidi,
    /// Where room goes on lines that are made as long as each other.
    pub justify: Justify,
    /// How much room the marks over and under each letter take.
    pub marks: [f32; 2],
    pub vertical_align: VerticalAlign,
    pub collapse_borders: bool,
    /// Borders whose style is `hidden`: where cells share theirs, nothing is
    /// there then, whatever the others ask for.
    pub hushed: [bool; 4],
    /// A row or a column that is put away: it still counts for how large the
    /// others are, and then takes no room.
    pub folded: bool,
    /// Each piece of a box that goes over several lines has all its sides.
    pub clones: bool,
    pub spacing: [f32; 2],
    pub fixed_table: bool,
    pub caption_below: bool,
    /// Columns of text: how many, and how wide.
    pub columns: Option<(Option<u16>, Option<f32>)>,
    pub column_span_all: bool,
    /// Floats and margins stay in it, although it is laid out as a block that
    /// has a mark.
    pub closed: bool,
    /// There are lines in the gaps between what is in it.
    pub has_lines: bool,
    /// Forced column boundaries before and after the box.
    pub column_breaks: [bool; 2],
    /// Prefer using the room left in the preceding column to moving
    /// the whole box to the next one.
    pub avoid_column_before: bool,
    /// The same for what comes after it.
    pub avoid_column_after: bool,
    /// What lines go around in place of the box of a float.
    pub around: Option<Rc<Around>>,
    /// It is not divided between columns.
    pub unbroken: bool,
    /// So many lines of a paragraph are at least at the end of a column, and at
    /// the start of the next. 0 is for what is said around it, which is 2 if
    /// nothing is.
    pub kept: [u16; 2],
    /// Columns of a height that is told are filled one after the other.
    pub fills: bool,
    /// A definite height allows several rows of columns.
    pub column_height: Option<f32>,
    pub column_wrap: Option<bool>,
    /// Between rows, and between columns.
    pub gap: [Len; 2],
    pub tracks: Option<Rc<Tracks>>,
    /// It is as large as if there were nothing in it, along either axis.
    pub ignores_contents: [bool; 2],
    /// How large what is in it is taken to be then.
    pub instead: [f32; 2],
    /// Nothing is said of that, and it is a field which even then is as large
    /// as an empty one.
    pub keeps_natural: [bool; 2],
    /// What is in it is not laid out at all.
    pub skips_contents: bool,
    /// What is in it is laid out, but nobody sees it.
    pub unseen: bool,
    /// Something may be written in it, so there is room for a line even while
    /// nothing is.
    pub keeps_line: bool,
    /// Where something with a size of its own stands in a line.
    pub stands: Stands,
    /// Which of the lines in it stands on the one it is in.
    pub baseline: Baseline,
    /// Its first title stands on its upper border, as in a `fieldset`.
    pub framed: bool,
    /// It is such a title.
    pub title: bool,
    /// Its margins above and below are those that such boxes have by
    /// themselves, which cells of old documents do not show at their ends.
    pub soft: [bool; 2],
    /// It is such a cell, or the body of such a document.
    pub sheds: bool,
}
/// `shape-outside`. Lengths are so many pixels and a share of the whole.
#[derive(Clone, PartialEq, Debug)]
pub struct Around {
    pub shape: AroundShape,
    /// The box it is in: that with the margin, the border, the padding or
    /// nothing around it, from 0 to 3.
    pub within: usize,
    pub margin: f32,
    /// How round the corners of a box are, from the upper left one on: across
    /// and down, as shares of the box inside its border's outer edge or, of
    /// one that is set in, as shares of that which it is set into.
    pub round: Option<[[[f32; 2]; 2]; 4]>,
}
#[derive(Clone, PartialEq, Debug)]
pub enum AroundShape {
    Box,
    /// So far from the top, the right, the bottom and the left.
    Inset([[f32; 2]; 4]),
    /// The radii, `None` for as far as the nearest side, and the middle.
    Ellipse([Option<[f32; 2]>; 2], [[f32; 2]; 2], bool),
    Polygon(Vec<[[f32; 2]; 2]>),
}
impl Around {
    /// Where its corners are for a box that is that large with its margin.
    pub(crate) fn form(&self, whole: [f32; 2], edges: [[f32; 4]; 3]) -> crate::floats::Form {
        let mut inner = [0.0; 4];
        for e in &edges[..self.within.min(3)] {
            for (i, x) in inner.iter_mut().enumerate() {
                *x += e[i];
            }
        }
        let [x, y] = [inner[3], inner[0]];
        let w = (whole[0] - inner[1] - inner[3]).max(0.0);
        let h = (whole[1] - inner[0] - inner[2]).max(0.0);
        let of = |l: &[f32; 2], whole: f32| l[0] + l[1] * whole;
        let is_box = self.shape == AroundShape::Box;
        let square = |[t, r, b, l]: [f32; 4]| {
            let (r, b) = ((w - r).max(l), (h - b).max(t));
            let Some(round) = &self.round else {
                return vec![[l, t], [r, t], [r, b], [l, b]];
            };
            let m = &edges[0];
            let size = match is_box {
                true => [whole[0] - m[1] - m[3], whole[1] - m[0] - m[2]],
                false => [r - l, b - t],
            };
            let share = if is_box { size } else { [w, h] };
            let mut radii = round.map(|c| [0, 1].map(|i| of(&c[i], share[i]).max(0.0)));
            // Those that do not go beside each other all shrink alike.
            let beside = [(0, 1, 0), (1, 2, 1), (2, 3, 0), (3, 0, 1)];
            let fits = |(a, b, i): (usize, usize, usize)| {
                size[i].max(0.0) / (radii[a][i] + radii[b][i]).max(size[i]).max(0.001)
            };
            let by = beside.map(fits).into_iter().fold(1.0, f32::min);
            let sides = [[3, 0], [1, 0], [1, 2], [3, 2]];
            for (r, sides) in radii.iter_mut().zip(sides) {
                for i in 0..2 {
                    r[i] *= by;
                    if !is_box {
                        continue;
                    }
                    let more = m[sides[i]];
                    r[i] = match self.within {
                        // Outside of a sharp corner stands a sharp one.
                        0 if r[i] >= more => r[i] + more,
                        0 => r[i] + more * (1.0 + (r[i] / more - 1.0).powi(3)),
                        _ => {
                            let less = edges[1..self.within.min(3)].iter();
                            (r[i] - less.map(|e| e[sides[i]]).sum::<f32>()).max(0.0)
                        }
                    };
                }
            }
            // So many parts of a corner look round to lines of text.
            const PARTS: usize = 8;
            let turns = [[1.0, 1.0], [-1.0, 1.0], [-1.0, -1.0], [1.0, -1.0]];
            let ends = [[l, t], [r, t], [r, b], [l, b]];
            let mut out = Vec::with_capacity(4 * PARTS + 4);
            for i in 0..4 {
                for n in 0..=PARTS {
                    let a = n as f32 / PARTS as f32 * std::f32::consts::FRAC_PI_2;
                    let a = if i % 2 == 0 {
                        a
                    } else {
                        std::f32::consts::FRAC_PI_2 - a
                    };
                    let from = [1.0 - a.cos(), 1.0 - a.sin()];
                    out.push([0, 1].map(|k| ends[i][k] + turns[i][k] * radii[i][k] * from[k]));
                }
            }
            out
        };
        let mut corners = match &self.shape {
            AroundShape::Box => square([0.0; 4]),
            AroundShape::Inset(s) => {
                square([of(&s[0], h), of(&s[1], w), of(&s[2], h), of(&s[3], w)])
            }
            AroundShape::Polygon(p) => p.iter().map(|p| [of(&p[0], w), of(&p[1], h)]).collect(),
            AroundShape::Ellipse(radii, at, is_circle) => {
                let c = [of(&at[0], w), of(&at[1], h)];
                let near = [c[0].min(w - c[0]).abs(), c[1].min(h - c[1]).abs()];
                let both = w.hypot(h) / std::f32::consts::SQRT_2;
                let r: [f32; 2] = match is_circle {
                    true => [radii[0].map_or(near[0].min(near[1]), |r| of(&r, both)); 2],
                    false => [0, 1].map(|i| radii[i].map_or(near[i], |r| of(&r, [w, h][i]))),
                };
                // So many corners look round to lines of text.
                const CORNERS: usize = 32;
                let one = |i: usize| {
                    let (s, k) = (i as f32 * std::f32::consts::TAU / CORNERS as f32).sin_cos();
                    [c[0] + r[0] * k, c[1] + r[1] * s]
                };
                (0..CORNERS).map(one).collect()
            }
        };
        for c in &mut corners {
            *c = [c[0] + x, c[1] + y];
        }
        crate::floats::Form {
            corners,
            margin: self.margin,
        }
    }
}
/// Where lines end, among the places where they may.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Ends {
    /// As much goes into each as fits.
    #[default]
    Full,
    /// All lines of a few are about as long.
    Balanced,
    /// No single word is left for the last line.
    Pretty,
}
/// What of a box without lines stands on the line it is in.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Stands {
    /// The lower edge with its margin, or something as far above that.
    #[default]
    Edge,
    Above(f32),
    /// The lower edge of its border.
    Border,
    /// The lower edge of what is in it.
    Contents,
    /// A line of text in the middle of it.
    Middle,
    /// A line of text at the top of it, in room as high as it is by itself.
    Top,
}
impl Default for Style {
    fn default() -> Self {
        Style {
            display: Display::Inline,
            position: Position::Static,
            trim: [None; 2],
            was_inline: false,
            holds: false,
            holds_fixed: false,
            apart: false,
            float: Float::None,
            clear: Clear::default(),
            size: [Len::Auto; 2],
            min: [Len::Auto; 2],
            max: [Len::Auto; 2],
            border_box: false,
            ratio: None,
            margin: [Len::ZERO; 4],
            trims: [false; 2],
            padding: [Len::ZERO; 4],
            border: [0.0; 4],
            inset: [Len::Auto; 4],
            overflow: [Overflow::Visible; 2],
            mode: Mode::default(),
            font: Rc::default(),
            line_height: None,
            align: TextAlign::Start,
            align_blocks: false,
            indent: Len::ZERO,
            indent_hangs: false,
            indent_each: false,
            align_last: None,
            space: Space::default(),
            ruby_overhang: RubyOverhang::default(),
            ruby_align: TextAlign::Around,
            ruby_under: false,
            ruby_base: false,
            tab: [0.0, 8.0],
            ends: Ends::default(),
            parting: None,
            resize: None,
            clamp: None,
            breaks: Breaks::Usual,
            strict: Strict::Usual,
            cut_words: (false, false),
            bidi: Bidi::Normal,
            justify: Justify::Usual,
            marks: [0.0; 2],
            vertical_align: VerticalAlign::Baseline,
            collapse_borders: false,
            hushed: [false; 4],
            folded: false,
            clones: false,
            spacing: [0.0; 2],
            fixed_table: false,
            caption_below: false,
            columns: None,
            column_span_all: false,
            closed: false,
            has_lines: false,
            column_breaks: [false; 2],
            avoid_column_before: false,
            avoid_column_after: false,
            unbroken: false,
            kept: [0; 2],
            fills: false,
            column_height: None,
            column_wrap: None,
            around: None,
            gap: [Len::Auto; 2],
            tracks: None,
            ignores_contents: [false; 2],
            instead: [0.0; 2],
            keeps_natural: [false; 2],
            skips_contents: false,
            unseen: false,
            keeps_line: false,
            stands: Stands::Edge,
            baseline: Baseline::Usual,
            framed: false,
            title: false,
            soft: [false; 2],
            sheds: false,
        }
    }
}
/// Which of the sizes of a box is meant.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Which {
    Own,
    Least,
    Most,
    /// What an item of a flexible box begins with, whichever way it goes.
    Basis,
}
/// Numbers of the sums that say what comes of a size once the layout knows it,
/// as [`crate::Flow::resizing`] gave them. The size itself is where it is for
/// every box, so that all goes on as if it was the only one until then.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Resize {
    /// One for each [`Which`], across and down.
    pub by: [[Option<u32>; 2]; 4],
}
impl Style {
    /// Notes that a size is only what another one is worked out from.
    pub fn resizes(&mut self, which: Which, axis: usize, by: Option<u32>) {
        if by.is_none() && self.resize.is_none() {
            return;
        }
        let r = Rc::make_mut(self.resize.get_or_insert_with(Rc::default));
        r.by[which as usize][axis] = by;
        if *r == Resize::default() {
            self.resize = None;
        }
    }
    pub(crate) fn resized_by(&self, which: Which, axis: usize) -> Option<u32> {
        self.resize.as_ref()?.by[which as usize][match which {
            Which::Basis => 0,
            _ => axis,
        }]
    }
    pub(crate) fn is_resized(&self, which: Which, axis: usize) -> bool {
        self.resized_by(which, axis).is_some()
    }
    /// Whether shares of a box with this style in place of another may be of
    /// something else.
    pub(crate) fn hands_down_another(&self, new: &Style) -> bool {
        self.size != new.size
            || self.min != new.min
            || self.max != new.max
            || self.border_box != new.border_box
            || self.padding != new.padding
            || self.border != new.border
            || self.margin != new.margin
            || self.display != new.display
            || self.mode != new.mode
            || self.tracks != new.tracks
            || self.resize != new.resize
    }
}
/// How words are parted at the end of a line.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Parting {
    /// Lines may end at soft hyphens.
    pub at_soft: bool,
    /// They may end where the words of the language can be parted.
    pub by_language: bool,
    /// The language of the text as the page names it, empty for none.
    pub language: Rc<str>,
    /// What a line ends with then.
    pub hyphen: Rc<str>,
    /// How many letters a word has at least that is parted by its language,
    /// and how many of them stay before and after.
    pub least: [u8; 3],
}
impl Default for Parting {
    fn default() -> Parting {
        Parting {
            at_soft: true,
            by_language: false,
            language: "".into(),
            hyphen: "-".into(),
            least: [5, 2, 2],
        }
    }
}

impl Style {
    /// What a line ends with that ends within a word.
    pub fn hyphen(&self) -> &str {
        self.parting.as_ref().map_or("-", |p| &p.hyphen)
    }
    /// Where it stands along and across the room it has, if it says so itself.
    pub(crate) fn stands_at(&self) -> [Option<AlignItems>; 2] {
        let t = self.tracks.as_ref();
        t.map_or([None; 2], |t| [t.justify_self, t.align_self])
    }
    /// For a box that no element asked for: what is taken over from outside,
    /// and nothing else.
    pub fn anonymous(&self, display: Display) -> Style {
        Style {
            display,
            mode: self.mode,
            font: self.font.clone(),
            line_height: self.line_height,
            align: self.align,
            align_last: self.align_last,
            align_blocks: self.align_blocks,
            indent: self.indent,
            indent_hangs: self.indent_hangs,
            indent_each: self.indent_each,
            space: self.space,
            ruby_overhang: self.ruby_overhang,
            ruby_align: self.ruby_align,
            ruby_under: self.ruby_under,
            tab: self.tab,
            ends: self.ends,
            parting: self.parting.clone(),
            breaks: self.breaks,
            strict: self.strict,
            cut_words: self.cut_words,
            justify: self.justify,
            marks: self.marks,
            collapse_borders: self.collapse_borders,
            clones: false,
            caption_below: self.caption_below,
            spacing: self.spacing,
            // Lines that a block has beside other blocks are its own lines.
            bidi: match (display, self.display) {
                (Display::Block, Display::Inline) => Bidi::Normal,
                (Display::Block, _) => self.bidi,
                _ => Bidi::Normal,
            },
            ..Style::default()
        }
    }
    /// Whether a line begins further in: the first one of a block, or one that
    /// comes after a break.
    pub(crate) fn indents(&self, is_first: bool, is_broken: bool) -> bool {
        (is_first || self.indent_each && is_broken) != self.indent_hangs
    }
    pub fn is_positioned(&self) -> bool {
        self.position != Position::Static
    }
    /// Boxes with `absolute` in it are measured from it.
    pub fn holds_absolute(&self) -> bool {
        self.is_positioned() || self.holds || self.holds_fixed
    }
    pub fn is_out(&self) -> bool {
        self.position.is_out()
    }
    pub fn floats(&self) -> bool {
        self.float != Float::None && !self.is_out()
    }
}

/// A style that many boxes share, with what has been worked out from it.
#[derive(Debug, Default)]
pub struct Look {
    pub style: Style,
    pub(crate) metrics: OnceCell<crate::text::Metrics>,
    /// Boxes without an element inside of it: a block, a row and so on.
    pub(crate) anonymous: OnceCell<Rc<Look>>,
}
/// Two are the same if their styles are.
impl PartialEq for Look {
    fn eq(&self, o: &Look) -> bool {
        self.style == o.style
    }
}
impl Look {
    pub fn new(style: Style) -> Rc<Look> {
        Rc::new(Look {
            style,
            ..Look::default()
        })
    }
    pub(crate) fn anonymous_block(&self) -> Rc<Look> {
        self.anonymous
            .get_or_init(|| Look::new(self.style.anonymous(Display::Block)))
            .clone()
    }
}
impl std::ops::Deref for Look {
    type Target = Style;
    fn deref(&self) -> &Style {
        &self.style
    }
}
