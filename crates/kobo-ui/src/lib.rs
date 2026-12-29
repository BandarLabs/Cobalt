#![forbid(unsafe_code)]
#![allow(
    clippy::assigning_clones,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::match_same_arms,
    clippy::only_used_in_recursion,
    clippy::too_many_lines
)]

//! A small retained UI tree and grayscale rasterizer for the Kobo display.

mod board;
mod browser_controls;
mod landscape;
mod loading;
mod notice;
mod restart;
pub use loading::{draw_loading, draw_loading_version, LOADING_DOTS};
pub use notice::notice_rect;
pub use restart::{draw_restart, draw_restart_with_appearance};
pub use wallpaper::{
    draw_chosen, draw_chosen_noted, draw_sleeping, draw_sleeping_noted, ChosenPicture, DeskData,
    LogoPlace, NewsEdition, Place as DeskPlace, SleepMoment, SleepScene, Weather as DeskWeather,
    SLEEPING,
};
pub mod keyboard;
mod pencil;
mod wallpaper;
pub use board::{BoardCell, BoardClue, BoardMark, BoardSurface};
pub use pencil::{PencilBoard, PencilEdge, PencilMark, PencilMarkKind};

use std::cmp::{max, min};
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub const DISPLAY_WIDTH: i32 = 1072;
pub const DISPLAY_HEIGHT: i32 = 1448;
const MAX_LAYOUT_NODES: usize = 512;
const MAX_LAYOUT_DEPTH: usize = 16;
const MAX_TEXT_HITS: usize = 1024;
/// Beyond a handful of options a list stops being a choice and becomes a menu,
/// which is what [`Node::PagedList`] is for.
pub const MAX_CHOICE_OPTIONS: usize = 6;

/// The shortest hairline a [`Node::Section`] will draw, in tenths of a
/// millimetre.
///
/// A rule two millimetres long between a long title and its count does not
/// read as a rule, it reads as a typographic accident, so the title is clamped
/// until the line has room to be one. Five millimetres is about a thumbnail's
/// width and is the point at which it stops looking like a stray mark.
pub const MIN_SECTION_RULE_TENTH_MM: i32 = 50;
/// How close under the top bar's rule a [`Node::Section`] may begin and still
/// count as the one opening the page, whose own hairline is then left out.
/// The room below the bar and a section's lead together are five millimetres;
/// six leaves a little over without reaching a section that follows content.
pub const SECTION_UNDER_BAR_TENTH_MM: i32 = 60;
/// Folio's physical composition scale.  Components use [`Space`] for their
/// existing rhythm; these named values are available to new compositions that
/// need to state their physical intent without inventing pixel gaps.
pub const SPACE_2MM_TENTH_MM: i32 = 20;
pub const SPACE_4MM_TENTH_MM: i32 = 40;
pub const SPACE_8MM_TENTH_MM: i32 = 80;
pub const SPACE_12MM_TENTH_MM: i32 = 120;
/// Horizontal paper around a content-width button label.
pub const BUTTON_HORIZONTAL_PADDING_TENTH_MM: i32 = SPACE_4MM_TENTH_MM;

/// The most slots one [`Node::Band`] will place beside each other.
///
/// Three, and the cap is the point of the node. A general horizontal box with
/// no limit is a flexbox, and a flexbox is how a layout becomes something an
/// application can get wrong: four columns on a 122 millimetre panel is four
/// columns of two words. Everything this platform actually needs beside
/// something else -- a cover and its metadata, a label and its value, a title
/// and its count -- is two things, occasionally three.
pub const MAX_BAND_SLOTS: usize = 3;

/// The most label and value pairs one [`Node::Facts`] will set.
///
/// Twelve. Past that a definition list has stopped being the facts about a
/// thing and become a database dump, and the reader scrolling a thirteenth
/// line is no longer reading, they are searching -- which is a list with a
/// filter, not a block of metadata.
pub const MAX_FACTS: usize = 12;

/// The most of a panel a facts label column may take, in eighths.
///
/// Three eighths. The label column is measured from the longest label, and one
/// long label would otherwise squeeze every value on the screen into a
/// two-word gutter: the column is there to serve the values, so it is capped
/// against them.
const FACTS_LABEL_LIMIT_EIGHTHS: i32 = 3;

/// The narrowest a band slot may be before the band gives up and stacks, in
/// tenths of a millimetre.
///
/// Twelve millimetres holds roughly one short word at caption size. Below that
/// a column is not narrow, it is broken: every line wraps after a syllable and
/// the reader gets a vertical ladder of fragments. Stacking is always the
/// better answer, which is why it is automatic rather than something the
/// application is asked to arrange.
pub const MIN_BAND_SLOT_TENTH_MM: i32 = 120;

/// The narrowest a table column is allowed to be before the table stacks.
///
/// Twelve millimetres holds about four characters of body text at the default
/// size. A column narrower than that wraps every cell to one word a line and
/// turns a three column table into a tall grey block nobody can read across.
pub const MIN_TABLE_COLUMN_TENTH_MM: i32 = 120;

/// How wide each column of a table is drawn, and whether it stacks instead.
///
/// `wants` is how wide each column's widest cell would like to be, `usable`
/// the room left for columns once the gaps between them are taken out, and
/// `minimum` the narrowest a column of prose may be squeezed to.
///
/// Every column is first given the least it can live with, which is what it
/// asked for or `minimum`, whichever is smaller: a column whose widest cell
/// is four characters wide is not broken at five characters of room, it is
/// finished. Whatever room is left over is then shared out in proportion to
/// how much more each column wanted, so a sentence takes the slack and the
/// numbers beside it keep their digits.
///
/// Squeezing every column in proportion instead, as this once did, starved
/// the narrow ones: a table of eight short numbers had each of them squeezed
/// under the width of the number itself, so the whole table was declared
/// unfittable and stacked into a ladder of a hundred figures with nothing to
/// say which column any of them came from. Every one of them fitted.
///
/// The table stacks only when the columns cannot hold even that least width.
///
/// Both the layout that draws a table and the pagination that measures one
/// ask this, because the two must agree on whether a table stacked before
/// either can say how tall a row is.
/// Whether a table's first row names its columns rather than holding data.
///
/// `LaTeXML`, which is what renders a paper on arXiv, writes every cell as a
/// `<td>` and marks none of them as a heading, so a table's own header row
/// arrives looking exactly like its data. The row that names columns is
/// words; the rows underneath are numbers. A table whose top row is already
/// figures is left alone rather than having its first measurement turned
/// into a set of labels for the rest.
#[must_use]
pub fn row_names_the_columns(cells: &[String]) -> bool {
    let named = cells
        .iter()
        .filter(|cell| cell.chars().any(char::is_alphabetic))
        .count();
    let filled = cells.iter().filter(|cell| !cell.trim().is_empty()).count();
    filled > 1 && named * 2 > filled
}

#[cfg(test)]
mod folio_tests;

#[cfg(test)]
mod fine_type_tests;
#[cfg(test)]
mod link_target_tests;
#[cfg(test)]
mod quiet_tests;

#[cfg(test)]
mod balance_tests;
#[cfg(test)]
mod notice_tests;
#[cfg(test)]
mod responsive_profile_tests;

/// A stacked cell written with the heading its column was under.
///
/// A table's meaning is entirely in which value sits under which heading, so
/// a stacked table that kept every figure and dropped the headings kept
/// nothing: a page of a paper's results read as a ladder of eighty bare
/// numbers. Returns `None` for the header row itself, which is read as
/// written, and for a cell whose own column has no name.
#[must_use]
pub fn stacked_cell(labels: &[String], row: usize, column: usize, cell: &str) -> Option<String> {
    if row == 0 {
        return None;
    }
    let label = labels.get(column)?.trim();
    if label.is_empty() || cell.trim().is_empty() {
        return None;
    }
    Some(format!("{label}: {cell}"))
}

#[must_use]
pub fn table_column_widths(wants: &[i32], usable: i32, minimum: i32) -> (Vec<i32>, bool) {
    if wants.is_empty() {
        return (Vec::new(), true);
    }
    let floors: Vec<i32> = wants
        .iter()
        .map(|want| minimum.min((*want).max(1)))
        .collect();
    let total: i32 = wants.iter().copied().fold(0, i32::saturating_add);
    if total <= usable {
        return (wants.to_vec(), false);
    }
    let base: i32 = floors.iter().copied().fold(0, i32::saturating_add);
    if base > usable {
        return (floors, true);
    }
    let spare = usable - base;
    let slack: i32 = wants
        .iter()
        .zip(&floors)
        .map(|(want, floor)| (want - floor).max(0))
        .fold(0, i32::saturating_add);
    if slack <= 0 {
        return (floors, false);
    }
    let widths = wants
        .iter()
        .zip(&floors)
        .map(|(want, floor)| floor + (want - floor).max(0).saturating_mul(spare) / slack)
        .collect();
    (widths, false)
}

/// The most rows one [`Node::Table`] will draw.
///
/// A page holds a few dozen lines and a table row is at least one of them, so
/// a table longer than this cannot be on one page anyway. The reader splits a
/// long table across pages before it reaches here.
pub const MAX_TABLE_ROWS: usize = 64;

/// The most columns one [`Node::Table`] will draw.
pub const MAX_TABLE_COLUMNS: usize = 12;

/// What a paragraph of a threaded discussion is for.
///
/// A comment is two different things printed one above the other: a line
/// saying who wrote it and when, and the thing they actually wrote. Drawn at
/// one size in one tone they read as a single block of prose whose first
/// sentence happens to be a username, which is what a real thread on a real
/// panel looked like before this existed. The byline is metadata and is set
/// like metadata.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum QuoteRole {
    /// What was said.
    #[default]
    Body,
    /// Who said it, and when. Smaller, and in the muted tone.
    Byline,
    /// Something the owner types on a computer, exactly as written.
    ///
    /// Setup screens told the owner what to run with a quotation: a rule at
    /// the left and the words in the interface face, which is how a reply to
    /// a comment is drawn. A command is not a reply. It is set in the
    /// fixed-pitch face on a grey panel the width of the column, with no rule
    /// and no indent, which is how every manual and terminal the owner has
    /// seen sets one. Protocol 17; an earlier runtime draws it as a
    /// quotation.
    Command,
}

impl QuoteRole {
    /// The size this paragraph is measured and drawn at.
    ///
    /// One place, because wrapping at one size and drawing at another is what
    /// puts a line past the margin it was fitted to.
    #[must_use]
    pub const fn size(self) -> FontSize {
        match self {
            Self::Body | Self::Command => FontSize::Body,
            Self::Byline => FontSize::Caption,
        }
    }

    /// The tone it is drawn in.
    #[must_use]
    pub const fn tone(self) -> u8 {
        match self {
            Self::Body | Self::Command => tone::INK,
            Self::Byline => tone::MUTED,
        }
    }

    /// The face it is measured and drawn in, inside a column set in `prose`.
    #[must_use]
    pub fn face(self, prose: Face) -> Face {
        match self {
            Self::Body | Self::Byline => prose,
            Self::Command => Face::Mono,
        }
    }
}

/// How much of the panel one control is allowed to claim.
///
/// Reserve the fill for the main action. Other actions sit on paper with
/// a line under their words, or share the rule of a pinned action bar.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Emphasis {
    /// Centred text with a full-sized touch target.
    #[default]
    Normal,
    /// Filled. At most one per screen, and the layout does not enforce that,
    /// an author who fills everything is back where this started.
    Primary,
    /// An underlined text action, aligned with the start of the column.
    Inline,
    /// A filled primary action sized to its words.
    CompactPrimary,
    /// A thin boundary for a peer choice or an explicit alternative.
    Outlined,
}

/// The deepest a [`Node::Quote`] is drawn.
///
/// Measured rather than picked: one indent step is one small space, and this
/// panel's text column is 91 mm wide. Past three steps a reply has lost a
/// quarter of its measure, and a discussion that nests forty deep (which real
/// ones do) would otherwise end up one word per line. Deeper replies keep
/// their true depth in their byline and share the deepest indent.
pub const MAX_QUOTE_DEPTH: u8 = 3;

/// The most rows one list may declare.
///
/// A bound exists so a screen cannot become unboundedly tall from data; a list
/// longer than this wants paging, which is a different primitive.
pub const MAX_ROWS: usize = 32;

/// The most rows a [`Node::Terminal`] may carry.
///
/// Sized from the panel this was built for rather than chosen round: the
/// smallest text on a 1448-pixel-tall screen gives about 37 rows, so 64 leaves
/// room for a taller panel without letting a screen become unboundedly large
/// from data.
pub const MAX_TERMINAL_ROWS: usize = 64;

/// The most characters one terminal row may carry.
///
/// The measured font and physical panel width determine the visible columns.
/// This upper bound limits each row; anything past the grid is clipped, never wrapped.
pub const MAX_TERMINAL_COLUMNS: usize = 160;

/// The character grid that fits in a region of the given pixel size.
///
/// Both the layout engine and the application that is feeding a terminal have
/// to agree on this exactly, or the pseudo-terminal is told one width and the
/// panel shows another, and every line wraps in the wrong place. Deriving both
/// from one function is what makes that impossible rather than unlikely.
#[must_use]
pub fn terminal_grid(width: i32, height: i32) -> (u16, u16) {
    let (cell_width, cell_height) = mono_cell(TERMINAL_SIZE);
    let columns = (max(0, width) / max(1, cell_width)).clamp(0, MAX_TERMINAL_COLUMNS as i32);
    let rows = (max(0, height) / max(1, cell_height)).clamp(0, MAX_TERMINAL_ROWS as i32);
    (columns as u16, rows as u16)
}

/// The cell a terminal on the screen being laid out or drawn is set in.
///
/// A terminal's type follows the size its screen chose, the way a book's does,
/// and not the size of the interface around it. An app that offers its own
/// type size sets it on the screen, and the bar, the keys and the menus stay
/// at the size the owner set for the whole reader. Without a size of its own
/// the screen's terminal follows the interface, as it always has.
fn terminal_cell() -> (i32, i32) {
    with_text_scale(reading_scale(), || mono_cell(TERMINAL_SIZE))
}

fn terminal_row_prefix(row: &str, columns: usize) -> String {
    let mut used = 0_usize;
    let mut clipped = String::new();
    for character in row.chars() {
        let width = UnicodeWidthChar::width(character).unwrap_or(0);
        if width == 0 {
            if !clipped.is_empty() {
                clipped.push(character);
            }
            continue;
        }
        if used.saturating_add(width) > columns {
            break;
        }
        clipped.push(character);
        used = used.saturating_add(width);
    }
    clipped
}

/// The characters of `row` from column `start` for `length` columns, with a
/// wide character cut at either end replaced by spaces.
fn terminal_columns(row: &str, start: usize, length: usize) -> String {
    let end = start.saturating_add(length);
    let mut used = 0_usize;
    let mut text = String::new();
    for character in row.chars() {
        let width = UnicodeWidthChar::width(character).unwrap_or(0);
        if width == 0 {
            if used > start && used <= end && !text.is_empty() {
                text.push(character);
            }
            continue;
        }
        let next = used.saturating_add(width);
        if used >= start && next <= end {
            text.push(character);
        } else if next > start && used < end {
            for _ in used.max(start)..next.min(end) {
                text.push(' ');
            }
        }
        used = next;
        if used >= end {
            break;
        }
    }
    text
}

/// `row` with the columns of `runs` that are drawn in a style of their own
/// turned to spaces, so the grid leaves those cells to their runs.
fn terminal_blank_runs(row: &str, runs: &[TerminalRun]) -> String {
    let styled = |column: usize| {
        runs.iter().any(|run| {
            !run.style.is_plain()
                && column >= usize::from(run.start)
                && column < usize::from(run.start).saturating_add(usize::from(run.length))
        })
    };
    if !runs.iter().any(|run| !run.style.is_plain()) {
        return row.to_owned();
    }
    let mut used = 0_usize;
    let mut text = String::new();
    for character in row.chars() {
        let width = UnicodeWidthChar::width(character).unwrap_or(0);
        if width == 0 {
            if !styled(used.saturating_sub(1)) {
                text.push(character);
            }
            continue;
        }
        if (used..used.saturating_add(width)).any(styled) {
            for _ in 0..width {
                text.push(' ');
            }
        } else {
            text.push(character);
        }
        used = used.saturating_add(width);
    }
    text
}

fn terminal_cell_at(row: &str, column: usize) -> (char, usize) {
    let mut used = 0_usize;
    for character in row.chars() {
        let width = UnicodeWidthChar::width(character).unwrap_or(0);
        if width == 0 {
            continue;
        }
        if column == used {
            return (character, width);
        }
        if column < used.saturating_add(width) {
            return (' ', 1);
        }
        used = used.saturating_add(width);
    }
    (' ', 1)
}

/// Terminal text is set at the smallest size, because a terminal's value is in
/// how much of it can be seen at once and a shell's output is read in glances
/// rather than at length.
const TERMINAL_SIZE: FontSize = FontSize::Terminal;

/// The physical characteristics of a panel the UI is being laid out for.
///
/// Sizes throughout this crate are derived from millimetre measurements rather
/// than pixel counts, because a pixel constant silently means a different
/// physical size on every panel. Kobo resolutions and densities vary widely:
/// roughly 212 to 300 pixels per inch, and 758x1024 up to 1440x1920. A number
/// that is correct on one is wrong on the rest.
///
/// This is a rendering concern only. It does not loosen device support: the
/// hardware profile gate stays exact, and unknown hardware is still rejected
/// rather than mapped onto a similar model.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct DisplayMetrics {
    pub width: i32,
    pub height: i32,
    /// The density the interface is laid out at.
    ///
    /// The panel's own on a six inch reader, and a little above it on a
    /// larger one, so that a millimetre asked for here is drawn larger than
    /// life where the panel is read from further away. Build it with
    /// [`Self::for_panel`] rather than from a profile's figure directly.
    pub pixels_per_inch: i32,
    /// The reader's preferred text size, supplied by the runtime.
    pub text_scale: TextScale,
}

/// An application's logical panel direction.
///
/// Landscape is a software rotation: the physical panel remains portrait and
/// the runtime rotates the completed logical surface clockwise for display.
/// Portrait is the zero-copy compatibility default.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
#[repr(u8)]
pub enum Orientation {
    #[default]
    Portrait = 0,
    Landscape = 1,
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum LandscapeTurn {
    #[default]
    Clockwise,
    CounterClockwise,
}

impl Orientation {
    #[must_use]
    pub const fn from_wire(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Portrait),
            1 => Some(Self::Landscape),
            _ => None,
        }
    }
}

/// A small, deliberate accessibility scale rather than an arbitrary zoom.
///
/// Applications continue to ask for semantic sizes such as [`FontSize::Body`].
/// The runtime applies this preference to every face, so pagination performed
/// in an application and rendering performed on the device remain identical.
///
/// The steps are close enough together that a reader who finds one size a
/// little too small has somewhere to go: three sizes meant the only move from
/// "slightly too small" was a fifth larger, which is a different book. The
/// wire values of the original three are unchanged, because they are written
/// into every reading position already saved on every device.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
#[repr(u8)]
pub enum TextScale {
    Smallest = 3,
    Smaller = 4,
    #[default]
    Default = 0,
    Medium = 5,
    Large = 1,
    Larger = 6,
    ExtraLarge = 2,
    Huge = 7,
    Largest = 8,
}

impl TextScale {
    /// Every step, smallest first, which is the order a stepper walks.
    pub const STEPS: [Self; 9] = [
        Self::Smallest,
        Self::Smaller,
        Self::Default,
        Self::Medium,
        Self::Large,
        Self::Larger,
        Self::ExtraLarge,
        Self::Huge,
        Self::Largest,
    ];

    /// Percentage applied to the physical type size.
    #[must_use]
    pub const fn percent(self) -> i32 {
        match self {
            Self::Smallest => 80,
            Self::Smaller => 90,
            Self::Default => 100,
            Self::Medium => 110,
            Self::Large => 120,
            Self::Larger => 130,
            Self::ExtraLarge => 140,
            Self::Huge => 155,
            Self::Largest => 170,
        }
    }

    /// Where this size sits among [`Self::STEPS`].
    #[must_use]
    pub fn step(self) -> usize {
        Self::STEPS
            .iter()
            .position(|scale| *scale == self)
            .unwrap_or(2)
    }

    /// The next size up, or `None` at the top of the range.
    #[must_use]
    pub fn larger(self) -> Option<Self> {
        Self::STEPS.get(self.step().saturating_add(1)).copied()
    }

    /// The next size down, or `None` at the bottom of the range.
    #[must_use]
    pub fn smaller(self) -> Option<Self> {
        self.step()
            .checked_sub(1)
            .and_then(|step| Self::STEPS.get(step).copied())
    }

    /// A stable wire representation used by `kobo-protocol`.
    #[must_use]
    pub const fn wire_value(self) -> u8 {
        self as u8
    }

    /// Decodes the stable wire representation.
    #[must_use]
    pub const fn from_wire(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Default),
            1 => Some(Self::Large),
            2 => Some(Self::ExtraLarge),
            3 => Some(Self::Smallest),
            4 => Some(Self::Smaller),
            5 => Some(Self::Medium),
            6 => Some(Self::Larger),
            7 => Some(Self::Huge),
            8 => Some(Self::Largest),
            _ => None,
        }
    }

    /// Parses values accepted by the runtime's `KOBO_TEXT_SCALE` setting.
    ///
    /// A bare percentage is matched against the steps rather than rounded to
    /// one, so a setting naming a size that no longer exists is refused and
    /// falls back to the default instead of silently becoming a neighbour.
    #[must_use]
    pub fn from_name(value: &str) -> Option<Self> {
        let value = value.trim().to_ascii_lowercase();
        match value.as_str() {
            "default" | "standard" => return Some(Self::Default),
            "large" => return Some(Self::Large),
            "extra-large" | "extra_large" | "xl" => return Some(Self::ExtraLarge),
            _ => {}
        }
        let digits = value.strip_suffix('%').unwrap_or(&value);
        let percent = digits.parse::<i32>().ok()?;
        Self::STEPS
            .into_iter()
            .find(|step| step.percent() == percent)
    }
}

/// Default Clara BW metrics used by host-side helpers and the simulator.
pub const CLARA_BW_METRICS: DisplayMetrics = DisplayMetrics {
    width: 1072,
    height: 1448,
    pixels_per_inch: 300,
    text_scale: TextScale::Default,
};

/// Returns the default Clara BW metrics with the process-level text scale.
#[must_use]
pub fn display_metrics_from_env() -> DisplayMetrics {
    let mut metrics = CLARA_BW_METRICS;
    if let Ok(value) = std::env::var("KOBO_TEXT_SCALE") {
        if let Some(scale) = TextScale::from_name(&value) {
            metrics.text_scale = scale;
        }
    }
    metrics
}

impl Default for DisplayMetrics {
    fn default() -> Self {
        CLARA_BW_METRICS
    }
}

/// How much larger than life the interface is drawn on a panel, in percent.
///
/// Every size in this crate is a physical one, and for a long time that was
/// the whole rule: a button ten millimetres tall on a six inch Clara was ten
/// millimetres tall on a ten inch Elipsa. It is the right rule for a finger
/// and the wrong one for an eye. A larger reader is held further away, in two
/// hands or propped on a table, so the same ten millimetres reads smaller on
/// it, and the bars that are a comfortable ninth of a Clara were a thin strip
/// across the top of an Elipsa with small type under it.
///
/// So the interface grows with the panel, by about four per cent for each
/// centimetre the panel is wider than a six inch one: nothing on a Clara or a
/// Nia, six per cent on a seven inch Libra, eleven on an eight inch Sage, a
/// quarter on the Elipsa. That is well short of proportional, which would
/// draw a ten inch reader's controls for somebody across the room, and it
/// lands the Elipsa where a tablet sits against a phone. It never goes below
/// life size, because a target smaller than a finger is wrong at any
/// distance, and it stops at 130 per cent.
///
/// The short side is the measure, so the answer is the same whichever way up
/// the panel is described.
#[must_use]
pub const fn interface_scale_percent(width: i32, height: i32, pixels_per_inch: i32) -> i32 {
    if pixels_per_inch <= 0 {
        return 100;
    }
    let short = if width < height { width } else { height };
    let short_tenth_mm = short * 254 / pixels_per_inch;
    let over = short_tenth_mm - SIX_INCH_SHORT_SIDE_TENTH_MM;
    if over <= 0 {
        return 100;
    }
    let percent = 100 + over * 38 / 1000;
    if percent > 130 {
        130
    } else {
        percent
    }
}

/// The short side of a six inch three-by-four panel, with the half
/// millimetre the 212 and 300 pixel per inch ones differ by.
const SIX_INCH_SHORT_SIDE_TENTH_MM: i32 = 910;

impl DisplayMetrics {
    /// The metrics a panel is laid out with, from what the panel is.
    ///
    /// `pixels_per_inch` here is the panel's own. The density that comes back
    /// in [`Self::pixels_per_inch`] is that raised by
    /// [`interface_scale_percent`], which is how the interface grows on a
    /// larger reader: every measure in this crate goes through the density, so
    /// type, spacing, bars and targets all grow together and keep their
    /// proportions. The runtime sends an application these same numbers, so an
    /// application that measures a page for itself measures the page the
    /// runtime draws, whichever release of this crate it was built against.
    #[must_use]
    pub const fn for_panel(
        width: i32,
        height: i32,
        pixels_per_inch: i32,
        text_scale: TextScale,
    ) -> Self {
        let percent = interface_scale_percent(width, height, pixels_per_inch);
        Self {
            width,
            height,
            pixels_per_inch: (pixels_per_inch * percent + 50) / 100,
            text_scale,
        }
    }

    /// The logical viewport for this orientation.
    #[must_use]
    pub const fn oriented(mut self, orientation: Orientation) -> Self {
        if matches!(orientation, Orientation::Landscape) {
            (self.width, self.height) = (self.height, self.width);
        }
        self
    }

    /// Converts a tenth of a millimetre to whole pixels, rounding to nearest.
    ///
    /// Tenths because whole millimetres are too coarse for a type scale, and
    /// integers because layout has to produce identical results on the host
    /// and the device.
    #[must_use]
    pub const fn tenth_mm(&self, tenths: i32) -> i32 {
        // pixels = tenths / 10 / 25.4 * dpi, rearranged to stay in integers.
        (tenths * self.pixels_per_inch + 127) / 254
    }

    /// Converts a semantic type measurement to pixels with the user's text
    /// preference applied. Spacing and touch targets intentionally do not use
    /// this path: larger type needs more room, not larger fingers.
    #[must_use]
    pub const fn scaled_type_tenth_mm(&self, tenths: i32) -> i32 {
        self.tenth_mm((tenths * self.text_scale.percent() + 50) / 100)
    }

    /// Physical width in tenths of a millimetre.
    #[must_use]
    pub const fn width_tenth_mm(&self) -> i32 {
        (self.width * 254) / self.pixels_per_inch
    }

    /// The width inside the bezel margins.
    #[must_use]
    pub const fn content_width(&self) -> i32 {
        let width = self.width - 2 * self.screen_margin();
        if width < 0 {
            0
        } else {
            width
        }
    }

    /// The widest comfortable measure for interface prose.
    ///
    /// Wide readers should add columns or leave paper rather than turn one
    /// paragraph into a line the eye has to track across the whole panel.
    #[must_use]
    pub const fn readable_width(&self) -> i32 {
        let physical_limit = self.tenth_mm(1_050);
        let content = self.content_width();
        if content < physical_limit {
            content
        } else {
            physical_limit
        }
    }

    /// The widest ordinary control should become while retaining its target.
    #[must_use]
    pub const fn control_width(&self) -> i32 {
        let physical_limit = self.tenth_mm(1_200);
        let content = self.content_width();
        if content < physical_limit {
            content
        } else {
            physical_limit
        }
    }

    /// The smallest target a finger can reliably hit, seven millimetres.
    ///
    /// A widely copied guideline is 44 units, which is seven millimetres only
    /// at the 163 pixels per inch it was written for. Taken as 44 pixels on a
    /// 300 pixel per inch panel it is 3.7 millimetres, about half the intended
    /// size, and on a 212 pixel per inch panel it is 5.3.
    #[must_use]
    pub const fn touch_target_minimum(&self) -> i32 {
        self.tenth_mm(70)
    }

    /// The comfortable default for a control, ten millimetres.
    #[must_use]
    pub const fn touch_target_default(&self) -> i32 {
        self.tenth_mm(100)
    }

    /// The margin between screen content and the bezel.
    #[must_use]
    pub const fn screen_margin(&self) -> i32 {
        self.tenth_mm(40)
    }

    /// Printed pages have a wider fore-edge than lists. Keep both sides
    /// equal, even on a landscape panel where the line length is capped.
    fn page_gutter(&self, face: Face) -> i32 {
        let edge = self.screen_margin();
        if face != Face::Reading || legacy_typography() {
            return edge;
        }
        let inset = self.tenth_mm(60).min(self.width / 14).max(edge);
        inset.max((self.width - self.readable_width()) / 2)
    }

    // Keep a little paper between the text and bezel. On wide screens
    // centre the same capped measure as the other reading views.
    fn book_margin(&self) -> i32 {
        self.tenth_mm(45)
            .max((self.width - self.readable_width()) / 2)
    }

    /// A rule has to be thick enough to read as a line. One pixel is about
    /// 0.08 millimetres at 300 pixels per inch, which disappears.
    #[must_use]
    pub const fn rule_thickness(&self) -> i32 {
        self.tenth_mm(3)
    }

    /// A finer line for short affordances and edges inside a control.
    /// Round up to keep a visible stroke on lower resolution readers.
    const fn hairline(&self) -> i32 {
        (self.rule_thickness() + 1) / 2
    }

    /// The stroke for marks such as radio rings, checks and selected keys.
    #[must_use]
    pub const fn button_border(&self) -> i32 {
        self.rule_thickness()
    }

    /// The height of the fixed bar that carries the title and the way back.
    ///
    /// The running head stays above the seven millimetre touch minimum.
    /// Keep the extra room for large accessibility settings.
    #[must_use]
    pub const fn top_bar_height(&self) -> i32 {
        self.tenth_mm(
            if self.text_scale.percent() > 100 || self.pixels_per_inch < 250 {
                85
            } else {
                75
            },
        )
    }

    #[must_use]
    pub const fn nav_bar_height(&self) -> i32 {
        self.tenth_mm(120)
    }

    /// The strip carrying the clock, the radio and the battery.
    ///
    /// Tall enough for caption type with air around it, and
    /// small enough that giving up four per cent of a 122 millimetre panel to
    /// something nobody reads on purpose is defensible. Nothing in it is
    /// tappable, so it is deliberately below [`Self::touch_target_minimum`], a
    /// strip the size of a control invites a finger that has nowhere to go.
    #[must_use]
    pub const fn status_band_height(&self) -> i32 {
        self.tenth_mm(if self.text_scale.percent() > 100 {
            50
        } else {
            45
        })
    }

    /// How many columns this panel can carry without the text becoming
    /// unreadable, derived from physical width rather than assumed.
    ///
    /// A column narrower than about 45 millimetres cannot hold a sensible line
    /// of text, so a 91 millimetre six inch panel gets two and a 157 millimetre
    /// ten inch one gets three.
    #[must_use]
    pub const fn max_grid_columns(&self) -> usize {
        let columns = (self.width_tenth_mm() / 450) as usize;
        if columns < 1 {
            1
        } else if columns > 4 {
            4
        } else {
            columns
        }
    }

    /// How many columns a grid of this tile shape gets.
    ///
    /// Deliberately not [`Self::max_grid_columns`], which answers a different
    /// question. That one asks how narrow a column of *text* may be, and 45
    /// millimetres is the honest answer. A tile carries a mark and a one-line
    /// label, so the binding constraint is a finger and a recognisable icon,
    /// not a line of prose, holding tiles to the text figure gave a Clara two
    /// 41 millimetre squares per row, which is a grid of four enormous buttons
    /// where a phone would show nine.
    ///
    /// A portrait shelf fits three covers on a Clara and four on a Libra.
    #[must_use]
    pub const fn grid_columns(&self, shape: TileShape) -> usize {
        let minimum = shape.minimum_cell_tenth_mm();
        let usable = self.width_tenth_mm() - 80;
        let columns = (usable / minimum) as usize;
        if columns < 1 {
            1
        } else if columns > 5 {
            5
        } else {
            columns
        }
    }

    /// How many tile columns fit inside an actual allocated region.
    ///
    /// Tile grids can sit inside bands and dialogs, where the panel width is
    /// not the width they receive. Using the whole panel there produces tiny
    /// cells and overlapping labels on wide devices.
    #[must_use]
    pub const fn grid_columns_for_width(&self, shape: TileShape, width: i32) -> usize {
        let minimum = shape.minimum_cell_tenth_mm();
        let width = if width < 0 { 0 } else { width };
        let usable_tenth_mm = (width * 254) / self.pixels_per_inch;
        let columns = (usable_tenth_mm / minimum) as usize;
        if columns < 1 {
            1
        } else if columns > 5 {
            5
        } else {
            columns
        }
    }

    /// A bar with one destination is not navigation, and targets narrower than
    /// a finger are not usable, so the ceiling follows physical width too.
    #[must_use]
    pub const fn max_nav_destinations(&self) -> usize {
        let usable = self.width - 2 * self.screen_margin();
        let fits = (usable / self.touch_target_minimum()) as usize;
        if fits < MIN_NAV_DESTINATIONS {
            MIN_NAV_DESTINATIONS
        } else if fits > 5 {
            5
        } else {
            fits
        }
    }

    /// Can a navigation row show every label with its normal padding,
    /// without shrinking any touch target below seven millimetres?
    #[must_use]
    pub fn nav_labels_fit(&self, labels: &[&str]) -> bool {
        if labels.len() > self.max_nav_destinations() {
            return false;
        }
        with_text_scale(self.text_scale, || {
            let padding = 2 * self.space(Space::Small);
            let mut remaining = self.width;
            for label in labels {
                let width = measure_text(label, FontSize::Caption)
                    .0
                    .saturating_add(padding);
                remaining = remaining.saturating_sub(width.max(self.touch_target_minimum()));
            }
            remaining >= 0
        })
    }

    /// The spacing scale in pixels. The base step is one millimetre.
    #[must_use]
    pub const fn space(&self, space: Space) -> i32 {
        self.tenth_mm(match space {
            Space::Tight => 10,
            Space::Small => 20,
            Space::Medium => 40,
            Space::Large => 60,
        })
    }
}

/// A bar with fewer destinations than this is not navigation.
pub const MIN_NAV_DESTINATIONS: usize = 2;

/// How many of the five inks one screen may spend.
///
/// Four, not five. The tones are separated by less contrast on electrophoretic
/// paper than they appear to have on the LCD they are designed on, so a screen
/// that reaches for all five is a screen where two of them are the same grey
/// and the distinction the fifth was carrying is invisible.
pub const MAX_TONES_PER_SCREEN: usize = 4;

/// The shortest bar marking the current destination of a [`NavBar`], in
/// tenths of a millimetre. It is otherwise as wide as the destination's name.
pub const NAV_SELECTION_MIN_TENTH_MM: i32 = 80;

/// The most verbs an action bar will draw. See [`BarStyle::Actions`].
pub const MAX_ACTION_BAR_ACTIONS: usize = 3;

mod balance;
mod colour;
mod environment;
mod from_right;
mod hyphenate;
mod kept;
pub use from_right::{reads_from_right, FROM_RIGHT};
pub use hyphenate::Hyphenation;
mod deck_icons;
mod scheme;
mod sweep;
mod terminal_cells;
pub mod vector;

pub use terminal_cells::{indexed_rgb, TerminalColour, TerminalRun, TerminalStyle};

pub use colour::{
    Accent, Appearance, Paint, Palette, ScreenAccent, Shades, TerminalLook, LOW_BATTERY_PERCENT,
    PANEL_LEVEL,
};
pub use scheme::Scheme;
pub use sweep::{nearest_word, washed_spans, SelectionHandles, TextSweep, Wash};

/// Grayscale values used by the built-in monochrome design system.
///
/// A GC16 refresh resolves sixteen levels and the middle ones ghost, so the
/// palette is deliberately tiny. Paper is pure white because that is the
/// panel's rest state.
pub mod tone {
    pub const PAPER: u8 = 255;
    pub const SURFACE: u8 = 232;
    pub const INK: u8 = 0;
    pub const MUTED: u8 = 96;
    pub const RULE: u8 = 160;
    /// The weaker of the two hairlines, for separating rows of a list from one
    /// another.
    ///
    /// This is the one place the palette carries the same role at two
    /// strengths, and it is deliberate rather than an oversight of the rule
    /// above. A line that divides a section from the next section and a line
    /// that divides one row from the row below it are not doing the same job,
    /// and drawn at the same weight the screen has no structure at all: a list
    /// of six entries under a top bar came out as seven identical rules and
    /// read as ruled notebook paper. Both platforms make the same split, iOS
    /// with `separator` against `opaqueSeparator` and Material with
    /// `outlineVariant` against `outline`.
    ///
    /// It does not count against [`MAX_TONES_PER_SCREEN`], because that limit
    /// is about how many *meanings* a screen asks the reader to tell apart, and
    /// these two mean the same thing.
    pub const RULE_LIGHT: u8 = 200;
    pub const FOCUS: u8 = 0;
}

// Same weight, no hierarchy: the line closing the top bar has to read as
// structural and the ones between entries as incidental. Asserted at compile
// time because both are constants and a test could only restate them.
const _: () = assert!(tone::RULE_LIGHT > tone::RULE);
const _: () = assert!(tone::RULE_LIGHT < tone::PAPER);

// Selection marks must remain legible at the panel's rule weight.
const _: () = assert!(CLARA_BW_METRICS.button_border() >= CLARA_BW_METRICS.rule_thickness());

/// A whole percentage, clamped to a possible value on construction.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Percent(u8);

impl Percent {
    #[must_use]
    pub const fn new(value: u8) -> Self {
        Self(if value > 100 { 100 } else { value })
    }

    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }

    /// Snaps to the nearest five percent.
    ///
    /// Progress that updates every percent would ask the panel for a hundred
    /// refreshes over the life of one download. At five percent steps the bar
    /// still reads as moving, costs twenty refreshes, and each step is a
    /// visible change rather than a sub-pixel one.
    #[must_use]
    pub const fn coarse(self) -> Self {
        Self((self.0 + 2) / 5 * 5)
    }
}

impl std::fmt::Display for Percent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

/// The spacing a screen may ask for.
///
/// Deliberately an enum rather than a number. A free integer lets an author
/// invent spacing that does not belong to the scale, and a signed one lets them
/// write a negative gap that overlaps the nodes around it.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Space {
    Tight,
    #[default]
    Small,
    Medium,
    Large,
}

impl Space {
    /// Pixels using the default Clara BW metrics.
    ///
    /// Prefer [`DisplayMetrics::space`] wherever the target panel is known.
    #[must_use]
    pub const fn pixels(self) -> i32 {
        CLARA_BW_METRICS.space(self)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct NodeId(pub u32);

#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ActionId(pub u32);

impl ActionId {
    /// Stable action identity shared by app builders and simulator tooling.
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        let mut hash = 0x811c_9dc5_u32;
        for byte in name.bytes() {
            hash ^= u32::from(byte);
            hash = hash.wrapping_mul(0x0100_0193);
        }
        Self(hash.max(1))
    }

    /// Opt in on a full-size picture link to receive the release position
    /// relative to its drawn rectangle. Both coordinates fit in 12 bits.
    pub const PICTURE_POINT: Self = Self(0x6dff_ffff);

    #[must_use]
    pub const fn picture_point(self) -> Option<(u32, u32)> {
        if self.0 >> 24 == 0x6d && self.0 != Self::PICTURE_POINT.0 {
            Some(((self.0 >> 12) & 4095, self.0 & 4095))
        } else {
            None
        }
    }

    /// Fraction of the document chosen on the browser scrollbar, from
    /// zero at the top to `u16::MAX` at the bottom.
    #[must_use]
    pub fn browser_scroll(self) -> Option<u16> {
        u16::try_from(self.0.checked_sub(Self::BROWSER_SCROLL_BASE)?).ok()
    }

    const BROWSER_SCROLL_BASE: u32 = 0x7ffc_0000;

    /// A zoom gesture on a picture that opted into point events.
    #[must_use]
    pub const fn picture_pinch(self) -> Option<(u32, u32, bool)> {
        let tag = self.0 >> 24;
        if tag == 0x6e || tag == 0x6f {
            Some(((self.0 >> 12) & 4095, self.0 & 4095, tag == 0x6e))
        } else {
            None
        }
    }

    /// The reserved identifier for going back.
    ///
    /// Back is owned by the runtime's navigation stack rather than by the
    /// application, so no application can decline to offer it or wire it to
    /// something else. Nickel's own browser has exactly that defect, and
    /// `NickelMenu` ships a workaround for it.
    pub const BACK: Self = Self(u32::MAX);

    /// The reserved identifier for a tap on the runtime's notice card.
    ///
    /// The runtime answers it itself and never forwards it: the card is the
    /// runtime's, drawn over whatever the application drew, and what it
    /// opens is the runtime's to decide. See [`Chrome::notice`].
    pub const NOTICE: Self = Self(u32::MAX - 1);

    /// Whether this identifier belongs to the runtime rather than an app.
    #[must_use]
    pub const fn is_reserved(self) -> bool {
        self.0 == Self::BACK.0 || self.0 == Self::NOTICE.0
    }
}

/// Runtime-owned decoration that an application cannot describe for itself.
///
/// This is deliberately not part of [`Screen`], is not carried on the wire, and
/// has no builder method. The runtime supplies it at render time from the
/// navigation stack, which is the only way to guarantee that an application
/// cannot trap the reader on a screen with no way out.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Chrome {
    pub back: bool,
    /// What the runtime knows about the device, drawn above the top bar.
    ///
    /// `None` while reading and on any screen that has claimed the panel, so
    /// a book is a book and not a book with a clock on it.
    pub status: Option<Status>,
    /// Whether the panel being painted can show colour.
    ///
    /// Known to the runtime from the device profile and to nothing else, so it
    /// lives here with the rest of what an application cannot say about the
    /// screen it is drawn on. Grey by default: a caller that does not know, or
    /// is only measuring, gets the frame the grey design has always produced.
    pub appearance: Appearance,
    /// Whether the screen is shown as drawn or reversed, as the owner chose.
    ///
    /// Light by default, for the same reason the panel is grey by default: a
    /// caller that does not know gets the frame every test and every
    /// measurement has always had.
    pub scheme: Scheme,
    /// A notice the runtime is showing over this screen for a few seconds.
    ///
    /// Laid out last, so it is drawn over everything and hit-tested first,
    /// as [`ActionId::NOTICE`]. It takes nothing else: every tap outside it
    /// reaches the screen underneath exactly as it would have, so an
    /// application never measures for it and never has to know it is there.
    pub notice: Option<NoticeCard>,
}

/// What the runtime's notice card says. See [`Chrome::notice`].
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct NoticeCard {
    /// The mark of the application the notice belongs to.
    pub glyph: Glyph,
    /// What happened: "Article arrived", "3 articles arrived".
    pub heading: String,
    /// What it happened to, on one line. Ellipsised to fit; may be empty.
    pub line: String,
}

impl Chrome {
    /// Composes shell decoration for the screen that will be displayed.
    #[must_use]
    pub fn for_screen(screen: &Screen, at_home: bool, status: Option<Status>) -> Self {
        Self {
            back: !at_home || screen.owns_back,
            status: if screen.reading { None } else { status },
            appearance: Appearance::Grey,
            scheme: Scheme::Light,
            notice: None,
        }
    }

    #[must_use]
    pub const fn with_back(back: bool) -> Self {
        Self {
            back,
            status: None,
            appearance: Appearance::Grey,
            scheme: Scheme::Light,
            notice: None,
        }
    }

    /// The same, with the runtime's notice card over it.
    #[must_use]
    pub fn with_notice(mut self, notice: Option<NoticeCard>) -> Self {
        self.notice = notice;
        self
    }

    #[must_use]
    pub fn with_status(mut self, status: Status) -> Self {
        self.status = Some(status);
        self
    }

    /// Says which kind of panel this chrome will be painted on.
    #[must_use]
    pub const fn with_appearance(mut self, appearance: Appearance) -> Self {
        self.appearance = appearance;
        self
    }

    /// Says whether the screen is shown as drawn or reversed.
    #[must_use]
    pub const fn with_scheme(mut self, scheme: Scheme) -> Self {
        self.scheme = scheme;
        self
    }

    /// The chrome to measure against when the real one is not known.
    ///
    /// An application is never told the clock, the signal or the battery, so
    /// a screen it measures for itself gets measured without them -- and the
    /// status band is laid out above everything else, so measuring without it
    /// hands the page a band of room that will not be there when it is drawn.
    /// Every application that paginates for itself made this mistake, and the
    /// symptom is always the same: a page that fits in the measurement and
    /// runs off the panel on the device.
    ///
    /// The values are representative rather than real. Only the height of the
    /// band matters, and that does not depend on what it says.
    #[must_use]
    pub fn measuring(back: bool) -> Self {
        Self {
            back,
            notice: None,
            // The busiest strip, so nothing measured against this comes out
            // narrower than the panel it will be drawn on.
            status: Some(Status::standard(
                "00:00",
                Some(Percent::new(50)),
                false,
                Signal::Strong,
                true,
            )),
            appearance: Appearance::Grey,
            scheme: Scheme::Light,
        }
    }
}

/// How much radio there is.
///
/// Four states rather than a percentage. A number would invite an application
/// to draw its own bar, and the reader cannot act on the difference between
/// sixty and sixty-five percent, only on whether a page is going to load.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Signal {
    /// The radio is switched off or has no interface. Drawn struck through,
    /// because an empty mark reads as a weak signal.
    #[default]
    Off,
    /// The radio is on but cannot load a page: still searching, refused, or
    /// associated with no route yet. Drawn as the outline of the full mark,
    /// so it reads as "Wi-Fi, nothing through it" rather than as "Wi-Fi off",
    /// which would send somebody to the switch that is already on.
    Disconnected,
    Weak,
    Fair,
    Strong,
}

impl Signal {
    /// The strength a link of this quality reports.
    ///
    /// The thresholds are the ones the stock reader uses, which matters
    /// because a reader who has learned what two arcs means on this device
    /// should not have to learn it again.
    #[must_use]
    pub const fn from_dbm(dbm: i32) -> Self {
        if dbm >= -60 {
            Self::Strong
        } else if dbm >= -70 {
            Self::Fair
        } else {
            Self::Weak
        }
    }
}

/// What the runtime knows about the device at the moment a screen is drawn.
///
/// Assembled by the daemon, never by an application: an application cannot
/// read the battery, cannot read the radio, and should not be able to claim a
/// stronger signal than there is. This is the same reasoning that makes the
/// way back the runtime's to draw.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct Status {
    /// Already formatted, because what a time looks like is a question about
    /// the reader's locale and the layer that knows the answer is the one that
    /// read the clock. Empty means the device has no time worth showing.
    pub clock: String,
    /// The marks at the trailing edge, outermost first.
    ///
    /// Also the order they give way in: when the band is too narrow for all of
    /// them, the innermost are dropped first, so the first mark in the list is
    /// the last one standing. Put what a reader most needs to see first.
    pub marks: Vec<StatusMark>,
}

impl Status {
    /// The band every screen shows: battery outermost, then the radio, then
    /// Bluetooth while something is connected.
    ///
    /// One constructor, so the daemon, the simulator and every test lay the
    /// marks out in the same order rather than each choosing its own.
    #[must_use]
    pub fn standard(
        clock: impl Into<String>,
        battery: Option<Percent>,
        charging: bool,
        signal: Signal,
        bluetooth: bool,
    ) -> Self {
        let mut marks = vec![
            StatusMark::Battery {
                level: battery,
                charging,
            },
            StatusMark::Signal(signal),
        ];
        if bluetooth {
            marks.push(StatusMark::Bluetooth);
        }
        Self {
            clock: clock.into(),
            marks,
        }
    }

    /// Adds the tailnet mark while the reader is connected to one.
    ///
    /// Innermost, so it is the first to give way on a narrow band: the
    /// battery and the radio are what somebody needs on every screen, and
    /// this one says something only its owner switched on.
    #[must_use]
    pub fn with_tailnet(mut self, connected: bool) -> Self {
        if connected {
            self.marks.push(StatusMark::Tailnet);
        }
        self
    }

    /// Adds the developer mark while the reader can be driven from a
    /// computer.
    ///
    /// Inside every other mark, for the reason the tailnet mark is inside
    /// the radio: it says something only its owner switched on. It is on
    /// every screen while that is so, because a reader that will take taps
    /// from somewhere else should never look like one that will not.
    #[must_use]
    pub fn with_developer(mut self, on: bool) -> Self {
        if on {
            self.marks.push(StatusMark::Developer);
        }
        self
    }
}

/// One mark in the status band.
///
/// The band lays out whatever list of these it is given, so a new mark is a
/// variant here, its width in [`StatusMark::width`], and its drawing in
/// [`draw_status_mark`]. Nothing else about the band changes.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum StatusMark {
    /// The level as a number beside a battery, and whether it is on a cable.
    ///
    /// `None` when the gauge could not be read, which draws nothing at all
    /// rather than an empty battery: an empty battery and an unreadable one
    /// look the same and mean opposite things. The room is still taken, so
    /// the marks beside it do not shuffle when a reading fails once.
    Battery {
        level: Option<Percent>,
        charging: bool,
    },
    /// The radio, at the state the runtime measured.
    Signal(Signal),
    /// Something is connected over Bluetooth right now, not merely powered.
    /// Drawn as headphones, so that "where is the sound going" is answered
    /// on every screen.
    Bluetooth,
    /// The reader is on its owner's tailnet right now, so a computer that is
    /// not on the same Wi-Fi can reach it. Drawn as the globe the Tailscale
    /// app wears on the launcher, so the mark and the switch that put it
    /// there are recognisably the same thing.
    Tailnet,
    /// Developer mode is on, so a computer signed in to the reader can tap
    /// it and read its screen. Drawn as the prompt the terminal wears on
    /// the launcher, which is where such a computer is sitting.
    Developer,
}

impl StatusMark {
    /// How wide the mark is, given the height of a square mark.
    ///
    /// The battery's number is given the width of "100%" whatever it says, so
    /// the radio beside it does not step sideways as the charge falls through
    /// ten percent.
    fn width(self, mark: i32, metrics: &DisplayMetrics) -> i32 {
        match self {
            Self::Battery { .. } => {
                battery_glyph_width(mark)
                    + metrics.space(Space::Tight)
                    + figures_width("100%", FontSize::Caption, Face::Text)
            }
            Self::Signal(_) | Self::Bluetooth | Self::Tailnet | Self::Developer => mark,
        }
    }
}

/// Wider than tall: the design box is square, so a battery drawn into a
/// square would come out about three millimetres across and read as a dot.
const fn battery_glyph_width(mark: i32) -> i32 {
    mark * 2
}

/// Gives a screen a top bar to put the way back in, when it has none.
///
/// The way back is drawn in the top bar, so an application that did not ask
/// for one would otherwise trap the reader. The runtime supplies the bar
/// rather than trusting every application to remember, titled with the
/// application's own name so nothing is invented.
///
/// Here rather than in the daemon because the daemon has two renderers (the
/// panel and the host simulation) and only one of them was doing this. A
/// preview drawn without the way back is a preview of a screen that will never
/// exist, and it hides the one defect that leaves somebody stuck.
#[must_use]
pub fn ensure_way_back(screen: Screen, chrome: &Chrome, name: &str) -> Screen {
    ensure_way_back_revealed(screen, chrome, name, TopBarState::Shown)
}

/// Whether the shell is currently showing an auto-hiding top bar.
///
/// Held by the shell, never by the application, and never persisted: a screen
/// is first drawn with its bar hidden, and every way of leaving the screen
/// starts it hidden again.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TopBarState {
    /// Out of sight, waiting for a touch on the band it would occupy.
    #[default]
    Hidden,
    /// Drawn, and the reader can leave from it.
    Shown,
}

/// [`ensure_way_back`], for a shell that can hide the bar it guarantees.
///
/// A screen that asked to auto-hide and is not currently shown loses its bar
/// entirely, including one the application drew itself: a half-hidden bar is
/// furniture with no purpose. Every other screen is untouched, so the
/// guarantee that nothing is ever drawn without a way back is unchanged for
/// everything that did not opt in.
#[must_use]
pub fn ensure_way_back_revealed(
    mut screen: Screen,
    chrome: &Chrome,
    name: &str,
    state: TopBarState,
) -> Screen {
    // Never while the shell is drawing its status band. The band sits above
    // the bar and shifts it down, so hiding underneath one would put the way
    // back somewhere other than where the reader is told to reach for it.
    // Full-bleed art is a reading screen, and a reading screen has no band.
    if screen.auto_hide_top_bar
        && state == TopBarState::Hidden
        && chrome.status.is_none()
        && !bar_holds_open_panel(&screen)
    {
        screen.top_bar = None;
        return screen;
    }
    if chrome.back && screen.top_bar.is_none() {
        screen = screen.with_top_bar(TopBar::new(NodeId(0), name));
    }
    screen
}

/// Whether a panel hangs from one of the top bar's own controls.
///
/// Such a bar stays drawn while the panel is open, over the page as a
/// called-back bar is: a panel pointing at a control that is out of sight
/// points at nothing, and a bar pushed into the page while it is open moves
/// the words the reader opened it to adjust.
#[must_use]
pub fn bar_holds_open_panel(screen: &Screen) -> bool {
    let Some(OverlayKind::Popover { anchor }) = screen.overlay.as_ref().map(|overlay| overlay.kind)
    else {
        return false;
    };
    screen
        .top_bar
        .as_ref()
        .is_some_and(|bar| bar.actions.iter().any(|action| action.action == anchor))
}

/// What a touch at `y` means for an auto-hiding top bar, if anything.
///
/// With no visible target, allow a finger to land just below the bar.
/// Once shown, only the bar itself owns that space. Tapping below it
/// dismisses it and tapping Back still reaches the control.
#[must_use]
pub fn top_bar_touch(
    screen: &Screen,
    metrics: &DisplayMetrics,
    chrome: &Chrome,
    state: TopBarState,
    y: i32,
) -> Option<TopBarState> {
    // The same condition the drawing side uses, so the band is only ever
    // claimed on a screen whose bar really is at the top of the panel.
    if !screen.auto_hide_top_bar
        || chrome.status.is_some()
        || bar_holds_open_panel(screen)
        || (screen.sweep && screen.overlay.is_some())
    {
        return None;
    }
    let height = match state {
        // 13.5 mm is about 160 pixels on a 300 ppi reader.
        TopBarState::Hidden => metrics.top_bar_height().max(metrics.tenth_mm(135)),
        TopBarState::Shown => metrics.top_bar_height(),
    };
    let within_band = (0..height).contains(&y);
    match (state, within_band) {
        // Asking for it back.
        (TopBarState::Hidden, true) => Some(TopBarState::Shown),
        // Anywhere else puts it away again, the way a reader dismisses it by
        // carrying on reading.
        (TopBarState::Shown, false) => Some(TopBarState::Hidden),
        _ => None,
    }
}

/// A single tappable label in a bar.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BarAction {
    pub action: ActionId,
    pub label: String,
    /// Drawn instead of the label, when the thing it does has a picture
    /// everyone already knows.
    ///
    /// The label is still required and still carried: it is what the control
    /// is called, it is what a test or a preview reports, and a glyph nobody
    /// recognises with no word anywhere near it is how a panel becomes a
    /// puzzle. Only the drawing changes.
    pub glyph: Option<Glyph>,
}

/// The field of a shaded tile. Mid-grey, an exact level of the panel's
/// sixteen, so it is neither mistaken for paper nor for the solid square, and
/// dark enough that ink letters on it stay the darkest thing in the square.
const TILE_SHADE: u8 = 170;

/// The letter on a faded tile. Light enough to step back from every letter in
/// ink and still be read without leaning in.
const TILE_FADED_INK: u8 = 136;

/// What a mine field square shows besides a count.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum FieldMark {
    Flag,
    Mine,
}

impl FieldMark {
    /// The character an application sends for this mark. The runtime draws
    /// its own picture in place of the character, because the typeface's
    /// flag came out a few pixels tall in the middle of a square.
    fn of(label: &str) -> Option<Self> {
        match label {
            "\u{2691}" => Some(Self::Flag),
            "\u{2739}" => Some(Self::Mine),
            _ => None,
        }
    }
}

/// Whether a square grid is a mine field: four to nine squares a side, each
/// one blank, a count from 1 to 8, a flag or a mine, at least one of them
/// still covered, and nothing else on it. Covered is the cell's selection.
fn is_mine_field(square: bool, columns: i32, cells: &[Cell]) -> bool {
    square
        && (4..=9).contains(&columns)
        && i32::try_from(cells.len()).is_ok_and(|count| count == columns * columns)
        && cells.iter().any(|cell| cell.selected)
        && cells.iter().all(|cell| {
            cell.glyph.is_none()
                && cell.corner.is_none()
                && cell.tone == CellTone::Plain
                && (cell.label.is_empty()
                    || FieldMark::of(&cell.label).is_some()
                    || matches!(cell.label.as_bytes(), [b'1'..=b'8']))
        })
}

/// What a grid cell is: part of a board, or a key.
///
/// A board is ruled squares, and the rules are the board. A keyboard is not:
/// forty-five outlined boxes is the noisiest thing on any screen that has one,
/// and none of the outlines carries information the position of the key does
/// not already give. A key is a quiet filled field instead, which is what both
/// phone platforms draw and what a printed keyboard looks like.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum CellStyle {
    /// Solid crossword block, never a letter square.
    CrosswordBlock,
    /// Joined white crossword square with a restrained active-word highlight.
    Crossword,
    /// A crossword square whose letter was checked and is wrong: drawn as
    /// [`Self::Crossword`] with [`CellTone::Struck`]'s stroke across it. A
    /// style of its own rather than a flag on that one, so every square
    /// without the mark describes itself exactly as it always has.
    CrosswordStruck,
    #[default]
    Board,
    /// A shaded playable square on a conventional draughts board.
    BoardDark,
    /// A light square on a chess or draughts board, where selection means
    /// the square in hand and is shown as a tinted field. Kept apart from
    /// [`Self::Board`] because a plain grid's selection means whatever its
    /// application says it means, Minesweeper's covered squares among them,
    /// and a field of colour under fifteen covered squares is not a mark.
    BoardLight,
    /// A point on a conventional backgammon board, broad at the panel edge.
    BackgammonTop,
    /// A point on a conventional backgammon board, broad at the panel edge.
    BackgammonBottom,
    /// A point on a backgammon board whose cells carry their numbers, which
    /// the runtime lays out whole: inside the page margins, in a frame, with
    /// a bar between its halves. Carries which way the point faces and
    /// whether it is one of the shaded points, counted along its own row,
    /// because its position on the panel no longer says.
    BackgammonPoint {
        from_top: bool,
        dark: bool,
    },
    Key,
    /// A cell that is nothing but the picture in it.
    ///
    /// For a row of actions everybody already knows by their drawing. A key
    /// needs its field because a keyboard is forty-five targets packed edge to
    /// edge and the eye has to be told where one ends; four icons with a
    /// finger's width of paper between them are already separate, and putting
    /// each on a grey slab turns a quiet row into four boxes.
    Plain,
    /// A recessed hardware pad: rounded square, thick ink bezel, paper face.
    ///
    /// Fifteen of these in three rows of five is a command deck. Empty pads
    /// stay as blank keys so the grid does not collapse into a list.
    Pad,
    /// A place where a pad could be, with nothing assigned to it.
    ///
    /// The same square in a hairline rather than the bezel. A deck of fifteen
    /// places with three assigned drew twelve boxes as heavy as the three
    /// that did something, which is a panel mostly made of controls that do
    /// nothing.
    EmptyPad,
    /// A pit of a sowing game: a round well with its count in it.
    Pit,
    /// A store at one end of a sowing game's board, as tall as both rows.
    Store,
    /// A square of a noughts and crosses board: it draws the rule on its
    /// right and below it where another square follows, so the board is the
    /// four rules of a # and nothing round it.
    Hash {
        right: bool,
        bottom: bool,
    },
    /// A square of a joined board ruled in grey, a reversi board's: it
    /// draws its top and left rules and the board draws the frame.
    Ruled,
    /// A square of a mine field. The squares meet and share their rules, as
    /// on a printed board, with a heavier frame round the field: drawn as
    /// separate tiles with paper between them, a field read as a keypad.
    /// A covered square is grey and an opened one is paper; `struck` is the
    /// mine that ended the game, set in ink so it is found at a glance. The
    /// four edges say which sides of the field this square is on.
    Field {
        top: bool,
        left: bool,
        right: bool,
        bottom: bool,
        struck: bool,
    },
    /// A board square carrying one of the word-game tones.
    Tile(CellTone),
    /// A keyboard key carrying the tone its letter has on the board.
    KeyTile(CellTone),
}

/// Whether a control can currently be activated.
///
/// Disabled is semantic state rather than a colour chosen by the application:
/// the renderer gives it a quiet, outlined treatment, it yields no action, and
/// it still absorbs the tap that lands on it rather than letting the page turn
/// underneath answer instead.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum ControlState {
    #[default]
    Enabled,
    Disabled,
}

impl ControlState {
    #[must_use]
    pub const fn is_enabled(self) -> bool {
        matches!(self, Self::Enabled)
    }
}

impl BarAction {
    #[must_use]
    pub fn new(action: ActionId, label: impl Into<String>) -> Self {
        Self {
            action,
            label: label.into(),
            glyph: None,
        }
    }

    /// Draws this control as a picture rather than as its label.
    #[must_use]
    pub const fn with_glyph(mut self, glyph: Glyph) -> Self {
        self.glyph = Some(glyph);
        self
    }
}

/// The fixed bar at the top of a screen.
///
/// Carries a title and at most [`MAX_BAR_ACTIONS`] actions. The cap is the
/// point: a bar that accepts a list of actions becomes a toolbar, and a
/// toolbar on a panel this size produces targets too small to hit. Back is not
/// a field here because it belongs to the runtime.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TopBar {
    pub id: NodeId,
    pub title: String,
    /// Right to left, in the order they were added. Capped rather than
    /// truncated silently at the far end: see [`Self::with_action`].
    pub actions: Vec<BarAction>,
}

/// How many controls a top bar may carry beside its title.
///
/// Two. One was too few the moment a reading screen wanted the type size and
/// the front light kept apart -- putting the light inside the type panel meant
/// a reader adjusting the brightness had the words they were judging it by
/// covered up. Three is a toolbar, and a toolbar leaves the title of a book
/// about forty pixels wide on this panel.
pub const MAX_BAR_ACTIONS: usize = 2;

impl TopBar {
    #[must_use]
    pub fn new(id: NodeId, title: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
            actions: Vec::new(),
        }
    }

    #[must_use]
    pub fn action(self, action: ActionId, label: impl Into<String>) -> Self {
        self.with_action(BarAction::new(action, label))
    }

    /// Adds a control, keeping the first [`MAX_BAR_ACTIONS`] of them.
    ///
    /// Dropped rather than refused, because the alternative to a bar missing
    /// its third control is a screen that does not draw at all, and the two
    /// that fit are the two the application asked for first.
    #[must_use]
    pub fn with_action(mut self, action: BarAction) -> Self {
        if self.actions.len() < MAX_BAR_ACTIONS {
            self.actions.push(action);
        }
        self
    }
}

/// A single control pinned to the bottom band, in place of navigation.
///
/// Structurally separate from [`NavBar`] rather than a bar of one destination,
/// because they are different things: a bar says where you are among places
/// you could be, and this says there is one way off this screen. A bar of one
/// is refused everywhere else in this layer for exactly that reason.
///
/// It can hold a second control beside the first, for a list whose two
/// controls belong together, such as what a list covers and the order it is
/// in. Two at most: the band is one row, and a third would leave none of them
/// wide enough to read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BottomAction {
    pub id: NodeId,
    pub action: BarAction,
    /// A second control, drawn to the right of the first at the same width.
    pub beside: Option<BarAction>,
}

impl BottomAction {
    #[must_use]
    pub const fn new(id: NodeId, action: BarAction) -> Self {
        Self {
            id,
            action,
            beside: None,
        }
    }

    /// The same band, with `action` beside the first control.
    #[must_use]
    pub fn with_beside(mut self, action: BarAction) -> Self {
        self.beside = Some(action);
        self
    }
}

/// A byline that can be tapped to hide or show what is underneath it.
///
/// # Why the count is carried and not written into the byline
///
/// "12 replies" only makes sense while the replies are hidden, so an
/// application that wrote it into the byline text would have to compose two
/// different strings and would end up with two different-length bylines
/// jumping as the reader folds and unfolds. The renderer knows which state it
/// is drawing, so it is the thing that should say so.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Fold {
    /// Sent when the byline is tapped.
    pub action: ActionId,
    /// Whether what is underneath is currently hidden.
    pub collapsed: bool,
    /// How many replies are hidden. Only shown while collapsed.
    pub hidden: u16,
}

/// Which way a caret points.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Side {
    /// The caret is on top of the popover, so the anchor is above it.
    Up,
    /// The caret is underneath, so the anchor is below it.
    Down,
    /// The menu sits to the right of the selection.
    Left,
    /// The menu sits to the left of the selection.
    Right,
}

/// Something drawn over a screen, which the screen keeps underneath.
///
/// # Why this is not just more nodes
///
/// A dialogue built out of ordinary nodes replaces the screen: the reader
/// loses sight of what they were deciding about, and the application has to
/// rebuild the whole thing to dismiss it. Every real reader -- the stock one
/// included -- keeps the page underneath and puts the question on top of it.
///
/// # Why nothing is dimmed
///
/// The usual way to focus attention on an overlay is to darken everything
/// else. On this panel that is the single most expensive thing that could be
/// asked for: shading the whole screen changes every pixel, which forces a
/// full refresh with its black flash, and undoing it forces a second one. So
/// an overlay is separated by its own heavy border and by the paper it sits
/// on, not by spoiling what is behind it -- and the panel repaints only the
/// rectangle the overlay occupies.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Overlay {
    pub id: NodeId,
    pub kind: OverlayKind,
    /// Shown at the top of the overlay. Empty for a popover that is a bare
    /// list of choices, where a title is a line of chrome nobody reads.
    pub title: String,
    pub nodes: Vec<Node>,
}

/// Which of the two kinds of overlay this is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OverlayKind {
    /// Attached to the control that opened it, with a caret pointing at it.
    ///
    /// For choices that belong to a control: what a "..." offers, what tapping
    /// a size stepper reveals. Tapping anywhere else dismisses it, because a
    /// popover asks nothing and losing it costs the reader nothing.
    Popover { anchor: ActionId },
    /// Centred, and dismissed only by answering.
    ///
    /// For a question with consequences -- deleting something, replacing
    /// something. A tap outside is ignored rather than taken as an answer,
    /// because "somewhere else" is not one of the choices and a reader who
    /// brushes the panel has not decided anything.
    Modal,
    /// A modal whose own button named `dismiss` is the way out, so the frame
    /// draws no cross of its own.
    ///
    /// A details sheet with a Close button, or a question with a Cancel, drew
    /// both that button and the frame's cross, two controls a few centimetres
    /// apart that do the same thing, and the reader has to wonder which one
    /// is the real way out. If no button in the dialogue acts on `dismiss`,
    /// the cross is drawn after all, because a dialogue with no way off it is
    /// the one thing an overlay must never be. Protocol 18; an older runtime
    /// is sent a plain modal.
    Dialog { dismiss: ActionId },
}

impl Overlay {
    /// A popover hanging off `anchor`.
    #[must_use]
    pub fn popover(id: NodeId, anchor: ActionId, nodes: Vec<Node>) -> Self {
        Self {
            id,
            kind: OverlayKind::Popover { anchor },
            title: String::new(),
            nodes,
        }
    }

    /// A modal whose button acting on `dismiss` is its way out, with no cross
    /// in its frame. See [`OverlayKind::Dialog`].
    #[must_use]
    pub fn dialog(
        id: NodeId,
        title: impl Into<String>,
        dismiss: ActionId,
        nodes: Vec<Node>,
    ) -> Self {
        Self {
            id,
            kind: OverlayKind::Dialog { dismiss },
            title: title.into(),
            nodes,
        }
    }

    /// Whether the frame needs a cross of its own to be left: always for a
    /// modal, never for a popover, and for a dialogue only when none of its
    /// buttons acts on the action it named as its way out.
    #[must_use]
    pub fn draws_a_cross(&self) -> bool {
        match self.kind {
            OverlayKind::Modal => true,
            OverlayKind::Popover { .. } => false,
            OverlayKind::Dialog { dismiss } => !offers(&self.nodes, dismiss),
        }
    }

    /// A question that has to be answered.
    #[must_use]
    pub fn modal(id: NodeId, title: impl Into<String>, nodes: Vec<Node>) -> Self {
        Self {
            id,
            kind: OverlayKind::Modal,
            title: title.into(),
            nodes,
        }
    }

    #[must_use]
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// Whether a tap that misses the overlay dismisses it.
    #[must_use]
    pub const fn dismissed_by_a_miss(&self) -> bool {
        matches!(self.kind, OverlayKind::Popover { .. })
    }
}

/// Whether a button among `nodes`, or in a band or a card among them, acts
/// on `action`.
fn offers(nodes: &[Node], action: ActionId) -> bool {
    nodes.iter().any(|node| match node {
        Node::Button {
            action: own,
            state: ControlState::Enabled,
            ..
        } => *own == action,
        Node::Card { children, .. } => offers(children, action),
        Node::Band { slots, .. } => slots.iter().any(|slot| offers(&slot.nodes, action)),
        _ => false,
    })
}

/// What a bottom bar is for.
///
/// Android draws the same distinction and for the same reason: `NavigationBar`
/// carries destinations and marks the one you are looking at, `BottomAppBar`
/// carries verbs belonging to the screen and marks nothing. Sharing one type
/// here is deliberate -- the band, its hairline and its touch targets are
/// identical, and duplicating all of that to change one underline is how a
/// vocabulary doubles in size without saying anything new.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum BarStyle {
    /// Places in the application. Exactly one of them is where you are, and
    /// the bar says which.
    #[default]
    Navigation,
    /// Verbs belonging to this screen. Nothing is marked, because none of them
    /// is a place you can be. Free to change from screen to screen, which
    /// destinations are not.
    Actions,
    /// The transport row of a browser: back, forward, reload, zoom, more.
    ///
    /// Each destination is drawn as its mark in an equal slot rather than as a
    /// word, because five words do not fit a panel at reading size and a
    /// browser's controls are learned as shapes. Nothing is marked: none of
    /// them is a place you are.
    BrowserCompact,
}

/// The fixed bar at the bottom of a screen, equivalent to the reader's own.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NavBar {
    pub id: NodeId,
    pub destinations: Vec<BarAction>,
    /// Which destination the reader is currently looking at, if any.
    ///
    /// `None` is a real answer rather than a missing one. A bar whose entries
    /// are *actions* (previous page, next page, the way out) has no current
    /// destination to mark, and marking one anyway tells the reader they are
    /// somewhere they are not. This used to be a plain `usize`, and the two
    /// screens that meant "none" said `usize::MAX`, which survived exactly as
    /// far as the wire: the byte saturated to 255 and the decoder clamped it
    /// to the last destination, so both screens shipped with the wrong entry
    /// underlined on the panel.
    pub selected: Option<usize>,
    /// Whether these are places or verbs. An action bar never marks a
    /// selection, whatever `selected` happens to say.
    pub style: BarStyle,
}

impl NavBar {
    #[must_use]
    pub fn new(id: NodeId, destinations: Vec<BarAction>, selected: Option<usize>) -> Self {
        Self {
            id,
            destinations,
            selected,
            style: BarStyle::Navigation,
        }
    }

    /// A bar of verbs rather than places.
    #[must_use]
    pub fn actions(id: NodeId, actions: Vec<BarAction>) -> Self {
        Self {
            id,
            destinations: actions,
            selected: None,
            style: BarStyle::Actions,
        }
    }

    /// The destinations that will actually be shown on a given panel.
    ///
    /// A bar with one destination is not navigation, and destinations narrower
    /// than a finger cannot be tapped, so the count is clamped to what the
    /// panel can physically carry rather than honoured blindly.
    #[must_use]
    pub fn visible(&self, metrics: &DisplayMetrics) -> &[BarAction] {
        let mut limit = min(self.destinations.len(), metrics.max_nav_destinations());
        if self.style == BarStyle::Actions {
            // Three verbs is the point at which a bar stops being read and
            // starts being searched. Beyond that the screen wants an overflow
            // menu, which the popover already provides.
            limit = min(limit, MAX_ACTION_BAR_ACTIONS);
        }
        &self.destinations[..limit]
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent thing a screen declares about itself, and folding them into one state would make screens that combine them unrepresentable"
)]
pub struct Screen {
    pub id: u32,
    /// Local SDK action metadata. Only the tapped URL leaves the process,
    /// in a launch request. Screen frames contain just the action IDs.
    pub web_links: Vec<(ActionId, String)>,
    /// Optional fixed top bar. Structurally outside the node list so a screen
    /// cannot carry two of them, bury one inside a card, or place one halfway
    /// down the page.
    pub top_bar: Option<TopBar>,
    /// Whether the shell may keep the top bar out of sight until the reader
    /// asks for it by touching the band it would occupy.
    ///
    /// A screen whose whole point is the picture on it says so here; the
    /// showing and hiding belong to the shell, never to the application,
    /// because a way out that an application can lose is not a way out. The
    /// shell repaints from the screen it already holds, so the band answers
    /// even when the application that drew it has stopped answering.
    pub auto_hide_top_bar: bool,
    pub nodes: Vec<Node>,
    /// Authored runs for nodes that carry them beside their text rather than
    /// inside it: a heading or a quote whose words are not all one style.
    ///
    /// The nodes keep their shape -- `Node::Heading` is still a level and a
    /// string, `Node::Quote` is still a role and a string -- so nothing that
    /// builds, matches or measures them had to learn about runs. A node whose
    /// id is absent here renders exactly as it did before this map existed,
    /// and the map is written by the same pass that writes the nodes, so a
    /// node cannot exist with its runs recorded somewhere else.
    pub runs: BTreeMap<NodeId, Vec<RichTextSpan>>,
    /// Optional fixed bottom bar, pinned to the panel rather than the flow.
    pub nav_bar: Option<NavBar>,
    /// A single control pinned to the bottom band, in place of a bar.
    ///
    /// A screen with one way off it (a launcher's way back to the reader, a
    /// dialogue's way out) has no navigation to draw, and a bar of one
    /// destination is refused precisely because it is not navigation. Placed
    /// in the flow instead, that control is the first thing a long page pushes
    /// off the bottom: the launcher shipped with its way back to the Kobo
    /// reader hanging five pixels past the edge of the panel, because the
    /// space reserved for a bar and the space a trailing rule and button
    /// actually need are not the same number and nothing was comparing them.
    /// Pinned, it occupies exactly the band that was already reserved, so the
    /// two cannot disagree.
    pub bottom_action: Option<BottomAction>,
    /// Turning the page by tapping the side of the panel.
    ///
    /// This is how every Kobo has always worked, and it is muscle memory for
    /// anyone holding one: the left edge goes back, the rest goes forward. A
    /// paged screen that made the reader find a small control at the bottom
    /// instead would be a worse reader than the one it replaced.
    ///
    /// It is deliberately a property of the screen rather than a node. The
    /// zones are whatever is left of the content area once every real control
    /// has been hit-tested, so a button, a row or a keyboard key always wins:
    /// a tap can never turn the page *and* press something.
    pub page_turns: Option<PageTurns>,
    /// Whether the application has somewhere of its own to go back to.
    ///
    /// The runtime still owns the control and still decides. This only says
    /// that the application would like first refusal on it: when set, the tap
    /// arrives as [`ActionId::BACK`] instead of leaving for the launcher, so a
    /// screen reached from inside an application returns to the screen it was
    /// reached from rather than out of the application altogether.
    ///
    /// It cannot be used to trap the reader. An application offered Back that
    /// does not then draw something new is left behind and the launcher shown
    /// anyway, so the worst this can do is delay the way out once.
    pub owns_back: bool,
    /// Whether this screen's text is a book rather than an interface.
    ///
    /// Sets prose in a serif drawn for continuous reading and opens the lines
    /// up to the measure books have always used. Off everywhere else, because
    /// the interface face is chosen so that a label glanced at once cannot be
    /// misread, which is a different job and a different answer.
    pub reading: bool,
    /// Use the narrower, equal margins of a reflowable book. Protocol 21.
    pub book_margins: bool,
    /// The type and spacing the application measured this screen against.
    /// Runtime-local compatibility state, decided from the protocol version a
    /// frame arrived in, never wire data. See [`Typography`].
    pub typography: Typography,

    /// A publisher font already held by the runtime for this application.
    ///
    /// Only reading prose uses it; chrome and controls remain in the system
    /// face so an EPUB cannot make the way out illegible. Missing handles fall
    /// back to the approved reading face without losing any text.
    pub reading_font: Option<FontHandle>,

    /// A text size this screen asks for, overriding the reader's own setting.
    ///
    /// `None` means inherit, which is what almost every screen should do: the
    /// scale is an accessibility preference and an application that overrides
    /// it is overruling someone who has already said how big they need type to
    /// be. The exception this exists for is a reader, where the size of the
    /// body text *is* the thing being adjusted and the adjustment belongs to
    /// the book rather than to the device.
    ///
    /// An application that sets this must paginate at the same scale, or the
    /// page it measured is not the page that gets drawn.
    pub text_scale: Option<TextScale>,

    /// What a finger held still on the content area asks for.
    ///
    /// A tap and a hold are different intents on the same pixels, and a reading
    /// page has nothing but pixels: there is no control to press without
    /// covering the words. Held, rather than dragged out with two handles:
    /// a caret placed by hand on E Ink redraws a third of a second behind the
    /// finger. A screen that wants more than the one word asks for
    /// [`Self::sweep`], which needs no caret.
    ///
    /// Like the page turns, this is a property of the screen and is whatever is
    /// left once every real control has been hit-tested, so holding a button
    /// still presses the button and holding under an overlay does nothing.
    pub hold: Option<ActionId>,
    /// Whether a hold on a word may be drawn out across more words.
    ///
    /// Off, a held word is reported when the finger lifts and nothing is
    /// drawn before then. On, the runtime washes the word as soon as the hold
    /// is one, follows the finger across the words it is drawn over, and
    /// reports the whole run when it lifts; see [`TextSweep`]. The runtime
    /// draws it because only the runtime can: an application hears about a
    /// finger once, when it has gone. Asks nothing of a screen without
    /// [`Self::hold`] or without selectable text.
    pub sweep: bool,
    /// The colour a sweep is washed in while the finger draws it: the colour
    /// the highlight it becomes will have, so a colour panel does not repaint
    /// the run when the finger lifts. `None` is grey, as on a greyscale panel
    /// whatever is named here. Means nothing without [`Self::sweep`].
    pub sweep_tint: Option<Accent>,
    /// Explicit two-finger bindings for this screen only.
    pub pinch: Option<PinchActions>,

    /// Something drawn over this screen, with the screen kept underneath.
    ///
    /// Outside the node list for the same reason the bars are: a screen cannot
    /// carry two overlays, cannot bury one inside a card, and cannot place one
    /// halfway down the page.
    pub overlay: Option<Box<Overlay>>,

    /// The screen's colour, when it has one. See [`Accent`] and
    /// [`ScreenAccent`].
    ///
    /// Carried by the screen rather than agreed once per session, so the
    /// runtime can draw a screen it is holding for a background application
    /// without remembering anything else about it, and so a reading page can
    /// leave its accent off while the list that opened it keeps one. On a
    /// greyscale panel it changes nothing at all. A screen made with
    /// [`Screen::new`] is plain; the SDK's builder leaves the choice to the
    /// application unless the screen makes one.
    pub accent: ScreenAccent,
}

/// What paging means on a laid-out screen right now.
///
/// The screen's own [`Screen::page_turns`] says what it declares; the overlay
/// says what is on top of it at this moment. Those two facts make four cases,
/// and collapsing them into an `Option` loses the one that matters:
///
/// | Declares turns | Overlay up | This is | What acts on it |
/// |---|---|---|---|
/// | no | no | `None` | nothing here; a physical press may reach the application raw |
/// | yes | no | `Declared` | a tap on a zone, or a press, sends the declared action |
/// | yes | yes | `SuppressedByOverlay` | the press is dropped: the dialog is what the reader is answering |
/// | no | yes | `SuppressedByOverlay` | likewise, and not the raw press either |
///
/// The last two used to be indistinguishable from the first, which meant a
/// press while a dialog was up fell through to the raw intent and an
/// application that handled it paged the content underneath.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PagingState {
    /// The screen declares no page turns and nothing is covering it.
    #[default]
    None,
    /// The screen declares these, and they are live.
    Declared(PageTurns),
    /// The screen is covered, so paging means nothing until it is not.
    SuppressedByOverlay,
}

impl PagingState {
    /// The live turns, if paging means anything at all here.
    #[must_use]
    pub const fn declared(self) -> Option<PageTurns> {
        match self {
            Self::Declared(turns) => Some(turns),
            Self::None | Self::SuppressedByOverlay => None,
        }
    }
}

/// The actions a tap on the content area sends.
///
/// Some Kobo models also have physical page buttons. When those are wired up
/// they will send the same two actions, which is the reason this is a set of
/// intents rather than a set of touch zones.
///
/// `menu` is what a screen with no controls on it is reached by. A reading
/// screen deliberately carries nothing at the foot, and without a zone that
/// asks for them, every setting behind that bar is unreachable: type size,
/// front light, bookmarks and marked passages were all built, shipped, and
/// impossible to get at with a finger.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PageTurns {
    pub previous: ActionId,
    pub next: ActionId,
    pub menu: Option<ActionId>,
    /// Which page of how many, drawn centred beneath the content.
    ///
    /// Unlike the turn zones, which are free because they are the content area
    /// itself, this reserves one caption line at the foot of the panel. That
    /// is the honest cost and it is worth paying: the catalogue paginates up
    /// to fifty-four shelves and never told the reader which one they were on,
    /// so turning the page was indistinguishable from the list not moving.
    pub position: Option<(u16, u16)>,
}

impl PageTurns {
    /// The book reader shares these names with the host so that the visible
    /// Back button can leave the book even while its controls cover the page.
    pub const READER_CONTROLS: &'static str = "reader-controls";
    pub const READER_LIGHT: &'static str = "reader-light";
    pub const READER_CLOSE: &'static str = "reader-close";

    /// A compact browser can opt in without changing the wire format.
    /// Older hosts still deliver these as previous/next. Store the scroll
    /// fraction separately from the page count: Reader builds it lazily.
    pub const SCROLL_DOWN: &'static str = "browser-scroll-down";
    const SCROLL_UP_BASE: u32 = 0x7ffb_0000;

    #[must_use]
    pub fn scroll_up(fraction: u16) -> ActionId {
        ActionId(Self::SCROLL_UP_BASE + u32::from(fraction))
    }

    #[must_use]
    pub fn scroll_fraction(previous: ActionId) -> Option<u16> {
        u16::try_from(previous.0.checked_sub(Self::SCROLL_UP_BASE)?).ok()
    }

    fn scrollable(self) -> bool {
        Self::scroll_fraction(self.previous).is_some()
            && self.next == ActionId::from_name(Self::SCROLL_DOWN)
    }

    #[must_use]
    pub const fn new(previous: ActionId, next: ActionId) -> Self {
        Self {
            previous,
            next,
            menu: None,
            position: None,
        }
    }

    /// The same, saying which page of how many this is.
    ///
    /// `page` is one-based. A total of zero, or a page past the total, draws
    /// nothing rather than "0 of 0": a count nobody can compute yet is better
    /// left unsaid than said wrongly.
    #[must_use]
    pub const fn with_position(mut self, page: u16, of: u16) -> Self {
        self.position = Some((page, of));
        self
    }

    /// The position to draw, once nonsense has been discarded.
    ///
    /// "1 of 1" is nonsense too. It says there is nowhere to turn to in a
    /// strip that also takes a line from the foot of the screen, and Panels,
    /// with one comic on its shelf, drew it under a list of one. A screen of
    /// one page draws no strip and gets the line back.
    const fn drawable_position(self) -> Option<(u16, u16)> {
        match self.position {
            Some((page, of)) if of > 1 && page >= 1 && page <= of => Some((page, of)),
            _ => None,
        }
    }

    /// The same, with a middle column that asks for the reading controls.
    #[must_use]
    pub const fn with_menu(mut self, menu: ActionId) -> Self {
        self.menu = Some(menu);
        self
    }
}

/// The share of the width that goes back rather than forward.
///
/// A third, matching the stock reader. Forward is the common direction, so it
/// gets the larger share and the thumb that is already resting on the right
/// edge of the panel.
const BACK_ZONE: i32 = 3;

/// How many columns the content is divided into when there is a menu zone.
///
/// Three, the arrangement every other reader on this hardware uses: back on
/// the left, forward on the right, and the controls in the middle where
/// neither thumb rests. Turning a page keeps two thirds of the panel, which is
/// what it needs, and the third that is left is the only part of a reading
/// screen a reader has no other reason to touch.
const MENU_COLUMNS: i32 = 3;

impl Screen {
    #[must_use]
    pub fn new(id: u32, nodes: Vec<Node>) -> Self {
        Self {
            id,
            web_links: Vec::new(),
            top_bar: None,
            auto_hide_top_bar: false,
            nodes,
            runs: BTreeMap::new(),
            nav_bar: None,
            bottom_action: None,
            page_turns: None,
            owns_back: false,
            reading: false,
            book_margins: false,
            typography: Typography::CURRENT,
            reading_font: None,
            text_scale: None,
            hold: None,
            sweep: false,
            sweep_tint: None,
            pinch: None,
            overlay: None,
            accent: ScreenAccent::Plain,
        }
    }

    /// Carries the authored runs that belong to this screen's nodes.
    ///
    /// Called by whatever built the nodes, with the map from that same build,
    /// so the two cannot drift apart. See [`Self::runs`].
    #[must_use]
    pub fn with_runs(mut self, runs: BTreeMap<NodeId, Vec<RichTextSpan>>) -> Self {
        self.runs = runs;
        self
    }

    /// Decides this screen's colour: an accent of its own, or none at all.
    /// See [`Accent`]. Either answer is final, where a screen from the SDK's
    /// builder that has not made one inherits its application's.
    #[must_use]
    pub const fn with_accent(mut self, accent: Option<Accent>) -> Self {
        self.accent = ScreenAccent::decided(accent);
        self
    }

    /// Lets a hold on a word be drawn out across more words. See
    /// [`Self::sweep`]; it asks nothing without [`Self::hold`].
    #[must_use]
    pub const fn with_sweep(mut self, tint: Option<Accent>) -> Self {
        self.sweep = true;
        self.sweep_tint = tint;
        self
    }

    /// Bind a spread and an inward pinch to ordinary application actions.
    #[must_use]
    pub const fn with_pinch_zoom(mut self, zoom_in: ActionId, zoom_out: ActionId) -> Self {
        self.pinch = Some(PinchActions { zoom_in, zoom_out });
        self
    }

    /// Sends `action` when a finger is held still on the content area.
    #[must_use]
    pub const fn with_hold(mut self, action: ActionId) -> Self {
        self.hold = Some(action);
        self
    }

    /// Asks for first refusal on the runtime's Back control.
    ///
    /// Pass the application's own answer to "is there anywhere to go back to",
    /// so the last screen of an application's own stack still leaves for the
    /// launcher rather than swallowing the tap and appearing to do nothing.
    #[must_use]
    pub const fn with_reading(mut self, reading: bool) -> Self {
        self.reading = reading;
        self
    }

    /// Lets the shell keep the top bar out of sight until it is asked for.
    ///
    /// For a screen that is one picture edge to edge, where a bar is a strip
    /// of somebody else's furniture across the top of it. The reader gets the
    /// bar back by touching where it would be. Nothing about leaving moves
    /// into the application: see [`Screen::auto_hide_top_bar`].
    #[must_use]
    pub const fn with_auto_hidden_top_bar(mut self, auto_hide: bool) -> Self {
        self.auto_hide_top_bar = auto_hide;
        self
    }

    /// Uses the pre-Folio Atkinson display cuts for a decoded legacy frame.
    #[must_use]
    pub const fn with_legacy_typography(mut self, legacy: bool) -> Self {
        self.typography = if legacy {
            Typography::Paperback
        } else {
            Typography::CURRENT
        };
        self
    }

    /// Lays the screen out in the type an older application measured with.
    #[must_use]
    pub const fn with_typography(mut self, typography: Typography) -> Self {
        self.typography = typography;
        self
    }

    /// Selects a runtime-held publisher face for book prose.
    #[must_use]
    pub const fn with_reading_font(mut self, font: Option<FontHandle>) -> Self {
        self.reading_font = font;
        self
    }

    /// Draws `overlay` over this screen, keeping the screen underneath.
    #[must_use]
    pub fn with_overlay(mut self, overlay: Overlay) -> Self {
        self.overlay = Some(Box::new(overlay));
        self
    }

    #[must_use]
    pub const fn with_text_scale(mut self, text_scale: Option<TextScale>) -> Self {
        self.text_scale = text_scale;
        self
    }

    #[must_use]
    pub const fn with_own_back(mut self, owns_back: bool) -> Self {
        self.owns_back = owns_back;
        self
    }

    /// Turns the sides of the content area into page turns.
    #[must_use]
    pub const fn with_page_turns(mut self, previous: ActionId, next: ActionId) -> Self {
        self.page_turns = Some(PageTurns::new(previous, next));
        self
    }

    #[must_use]
    pub fn with_top_bar(mut self, top_bar: TopBar) -> Self {
        self.top_bar = Some(top_bar);
        self
    }

    #[must_use]
    pub fn with_nav_bar(mut self, nav_bar: NavBar) -> Self {
        self.nav_bar = Some(nav_bar);
        self.bottom_action = None;
        self
    }

    /// Pins one control to the bottom band instead of a row of destinations.
    ///
    /// The two are mutually exclusive because they are the same band: a screen
    /// carrying both would draw one over the other. Setting either clears the
    /// other rather than leaving that to be discovered on a panel.
    #[must_use]
    pub fn with_bottom_action(mut self, action: BottomAction) -> Self {
        self.bottom_action = Some(action);
        self.nav_bar = None;
        self
    }

    /// Lays the screen out using the default Clara BW metrics.
    #[must_use]
    pub fn layout(&self) -> Layout {
        self.layout_for(&CLARA_BW_METRICS)
    }

    /// Lays the screen out for a specific panel.
    #[must_use]
    pub fn layout_for(&self, metrics: &DisplayMetrics) -> Layout {
        self.layout_with(metrics, &Chrome::default())
    }

    /// Lays the screen out for a panel, including runtime-owned decoration.
    #[must_use]
    pub fn layout_with(&self, metrics: &DisplayMetrics, chrome: &Chrome) -> Layout {
        let _environment = environment::TextEnvironment::enter(self, metrics);
        with_typography(self.typography, || {
            with_reading_font(self.reading_font, || {
                self.layout_with_selected_font(metrics, chrome)
            })
        })
    }

    /// Lays the screen out, giving back the quiet edition's extra room when
    /// the screen does not fit with it.
    ///
    /// Space is the first thing a full screen gives up. The room protocol 17
    /// adds under the bar, above a section and above a button is a few
    /// millimetres, and at the largest text sizes a screen that Folio fitted
    /// exactly no longer did: the paragraph above two commands lost every
    /// line. So the screen is laid out once with the room and, only if
    /// something was cut short, again with Folio's one-millimetre gaps and
    /// secondary lines at caption size. Both passes run in the application
    /// and in the runtime alike, so the two still agree on what was drawn.
    fn layout_with_selected_font(&self, metrics: &DisplayMetrics, chrome: &Chrome) -> Layout {
        if typography() < Typography::Quiet {
            return self.layout_once(metrics, chrome);
        }
        if room_given_up() {
            return self.layout_without_room(metrics, chrome);
        }
        // A board is sized to every millimetre it is given, so room above it
        // is taken out of its squares, and the number in the corner of a
        // crossword square is the first thing that stops fitting. A screen
        // built round one keeps Folio's gaps rather than learning that a
        // square at a time.
        if self.nodes.iter().any(fills_the_room) {
            return self.layout_without_room(metrics, chrome);
        }
        let outer = CUT_SHORT.with(|cut| cut.replace(false));
        let spaced = self.layout_once(metrics, chrome);
        let cut = CUT_SHORT.with(|slot| slot.replace(outer));
        if !cut {
            return spaced;
        }
        self.layout_without_room(metrics, chrome)
    }

    /// Lays the screen out with the room given back, keeping the room beside
    /// the bars where that still fits; see [`bar_room_given_up`].
    fn layout_without_room(&self, metrics: &DisplayMetrics, chrome: &Chrome) -> Layout {
        if typography() < Typography::Fine || BAR_ROOM_GIVEN_UP.with(std::cell::Cell::get) {
            let mut layout = with_room_given_up(|| self.layout_once(metrics, chrome));
            layout.room_given_up = true;
            return layout;
        }
        let outer = CUT_SHORT.with(|cut| cut.replace(false));
        let mut layout = with_room_given_up(|| self.layout_once(metrics, chrome));
        let cut = CUT_SHORT.with(|slot| slot.replace(outer));
        if cut {
            layout =
                with_room_given_up(|| with_bar_room_given_up(|| self.layout_once(metrics, chrome)));
        }
        layout.room_given_up = true;
        layout
    }

    fn layout_once(&self, metrics: &DisplayMetrics, chrome: &Chrome) -> Layout {
        let margin = metrics.screen_margin();
        let gap = if landscape::compact(metrics) && !self.reading {
            metrics.tenth_mm(5)
        } else {
            metrics.space(Space::Tight)
        };
        let prose = if self.reading {
            Face::Reading
        } else {
            Face::Text
        };
        let mut layout = Layout {
            book_margins: self.book_margins,
            prose_face: prose,
            runs: self.runs.clone(),
            ..Layout::default()
        };

        let mut cursor = margin;
        // The band sits above everything, including the top bar, which is
        // where the stock reader puts it and where a reader's eye already
        // goes. It is laid out first so the top bar starts below it rather
        // than being drawn over.
        let band = chrome
            .status
            .as_ref()
            .map_or(0, |status| layout_status_band(status, metrics, &mut layout));
        cursor = cursor.saturating_add(band);
        // A bar the reader called back over a screen that hides it is drawn
        // over the page, as the stock reader draws its own, rather than above
        // it. The shell only leaves such a bar in place while it is shown, so
        // its presence is the reveal. Pushed down, the page under it moved a
        // bar's height for as long as the bar was up, and a page measured for
        // the whole panel lost its last lines under the foot.
        let bar_over_content = self.auto_hide_top_bar && band == 0;
        if let Some(top_bar) = self.top_bar.as_ref().filter(|_| !bar_over_content) {
            let address = self
                .nav_bar
                .as_ref()
                .filter(|bar| bar.style == BarStyle::BrowserCompact)
                .and_then(|_| self.nodes.first());
            cursor = layout_top_bar(top_bar, chrome, metrics, band, address, &mut layout);
            cursor = cursor.saturating_add(metrics.below_top_bar(prose));
        }
        let content_top = cursor;

        // The bottom bar is pinned to the panel, so content is bounded by it
        // rather than flowing underneath. Reserving the band up front is what
        // lets a tab switch repaint the content area and two bars instead of
        // the whole screen, which is the difference between one refresh and
        // one refresh plus visible chrome flicker.
        let browser = self
            .nav_bar
            .as_ref()
            .filter(|bar| bar.style == BarStyle::BrowserCompact);
        let scrollable = browser.is_some() && self.page_turns.is_some_and(PageTurns::scrollable);
        let inline_position = browser
            .filter(|_| !scrollable)
            .filter(|bar| bar.visible(metrics).len() == 5)
            .and_then(|_| self.page_turns?.drawable_position())
            .and_then(|_| browser_controls::position(metrics));
        let content_bottom = if browser.is_some() {
            metrics.height - metrics.top_bar_height()
        } else if self.nav_bar.is_some() || self.bottom_action.is_some() {
            metrics.height - metrics.nav_bar_height()
        } else {
            // A screen margin, the same one the sides get. Without a bar to
            // provide it the last control sat on the bezel: a button whose
            // border was the final row of pixels on the panel, and a keyboard
            // whose bottom row ran off the edge. `prose_area` has always
            // measured against this margin, so the engine not honouring it
            // also meant everything that paginates was handed a page taller
            // than the one that would be drawn.
            metrics.height - metrics.screen_margin()
        };
        // Reserved before any content is placed, for the same reason the bottom
        // bar is: a strip taken out from under a page that has already been set
        // is a strip that eats the last line of it.
        let position_band = if self
            .page_turns
            .is_some_and(|turns| turns.drawable_position().is_some())
            && self.overlay.is_none()
            && inline_position.is_none()
            && !scrollable
        {
            metrics.page_position_band()
        } else {
            0
        };
        let content_bottom = content_bottom - position_band;
        // A rail belongs to the collection it precedes, not to the whole
        // screen. Reserve its gutter from every following flow node so it
        // cannot be painted through by an unrelated card or row.
        let rail_reserved = if self.typography != Typography::Paperback
            && self
                .nodes
                .iter()
                .any(|node| matches!(node, Node::PageRail { of, .. } if *of > 1))
        {
            metrics.tenth_mm(4).max(1) + gap
        } else {
            0
        };
        // A single centred composition (for instance a short poem) needs
        // the full column to keep its original line breaks. Flowing book
        // pages use the same inset as the reader's paginator.
        let centred = matches!(self.nodes.first(), Some(Node::Flex { .. }))
            && matches!(self.nodes.last(), Some(Node::Flex { .. }));
        let margin = if !centred && self.page_turns.is_some_and(|turns| turns.menu.is_some()) {
            if self.book_margins && prose == Face::Reading {
                metrics.book_margin()
            } else {
                metrics.page_gutter(prose)
            }
        } else {
            margin
        };
        let flow_width = metrics.width - 2 * margin - rail_reserved;
        // What a fill or a splash pushes to the foot stops this far short of
        // a bottom bar; see [`DisplayMetrics::above_bottom_bar`].
        let foot = if self.nav_bar.is_some() || self.bottom_action.is_some() {
            metrics.above_bottom_bar(prose)
        } else {
            0
        };

        // Every block of facts set straight on the page shares one label
        // column, so the values of two blocks under two sections start at the
        // same place rather than wherever each block's longest label ended.
        let shared_facts = SharedFactLabel::enter(shared_fact_label(&self.nodes));
        let mut placed: Vec<PlacedFlowNode> = Vec::new();
        let first = usize::from(layout.address_bar.is_some());
        let area = Rect {
            x: margin,
            y: cursor,
            width: flow_width,
            height: content_bottom - cursor,
        };
        let flow = if first == 0 && landscape::columns(&self.nodes, area, metrics, &mut layout) {
            &[][..]
        } else {
            &self.nodes[..]
        };
        for (position, node) in flow.iter().enumerate().skip(first) {
            if layout.nodes.len() >= MAX_LAYOUT_NODES || cursor >= content_bottom {
                if self.nodes[position..]
                    .iter()
                    .any(|node| !matches!(node, Node::Flex { .. }))
                {
                    note_cut_short();
                }
                break;
            }
            let previous = (position > first).then(|| &self.nodes[position - 1]);
            cursor = cursor.saturating_add(space_before(previous, node, metrics, prose));
            // A splash centres itself in the band it is handed, and the band
            // it is handed is everything that is left. That is right when it
            // is the last thing on the screen and wrong the moment a recovery
            // button follows it, which is the usual shape: the button is
            // pushed off the bottom. So the band stops short of whatever
            // comes after.
            // Everything after this sits at the foot of the panel. Measured
            // with the same function a splash uses to stop short of what
            // follows it, and clamped so a full screen is not pulled upwards.
            if matches!(node, Node::Flex { .. }) {
                let trailing = trailing_height(
                    &self.nodes[position + 1..],
                    margin,
                    flow_width,
                    content_bottom,
                    metrics,
                    prose,
                    gap,
                    layout.book_margins,
                    Some(node),
                );
                // A picture between two fills has no neighbours to space
                // it from. The measuring pass includes a gap after the
                // picture and another after the trailing fill.
                let trailing = if matches!(
                    &self.nodes[position + 1..],
                    [Node::Picture { .. }, Node::Flex { .. }]
                ) {
                    trailing.saturating_sub(2 * gap)
                } else {
                    trailing
                };
                // Fills share the room between them, so content set between
                // two of them is centred on the page: a twelve line poem in
                // the middle of the paper rather than hung from the top with
                // half a panel of white beneath it. A single fill still takes
                // all of it, which is the foot-of-the-panel case.
                let later = self.nodes[position + 1..]
                    .iter()
                    .filter(|node| matches!(node, Node::Flex { .. }))
                    .count();
                let free = content_bottom
                    .saturating_sub(foot)
                    .saturating_sub(trailing)
                    .saturating_sub(cursor);
                let share = free / (i32::try_from(later).unwrap_or(0) + 1);
                cursor = max(cursor, cursor.saturating_add(share));
                layout.flow_height = cursor.saturating_sub(content_top).max(0);
                continue;
            }
            let bottom = flow_node_bottom(
                node,
                &self.nodes[position + 1..],
                margin,
                flow_width,
                if matches!(node, Node::Splash { .. }) {
                    content_bottom - foot
                } else {
                    content_bottom
                },
                metrics,
                prose,
                gap,
                layout.book_margins,
                true,
            );
            let first = layout.nodes.len();
            let top = cursor;
            cursor = with_flow_height_bound(bottom < content_bottom, || {
                layout_flow_node(
                    node,
                    margin,
                    cursor,
                    flow_width,
                    bottom,
                    0,
                    metrics,
                    prose,
                    &mut layout,
                )
            });
            placed.push(PlacedFlowNode {
                position,
                nodes: first..layout.nodes.len(),
                top,
                end: cursor,
                bottom,
                bounded: bottom < content_bottom,
            });
            layout.flow_height = cursor.saturating_sub(content_top).max(0);
            if cursor > content_bottom {
                note_cut_short();
            }
            cursor = cursor.saturating_add(gap);
        }
        align_bands_with_boards(&self.nodes, &placed, margin, metrics, prose, &mut layout);
        drop(shared_facts);

        if let Some(top_bar) = self.top_bar.as_ref().filter(|_| bar_over_content) {
            // Last, so it is drawn over the page and a tap on it is the bar's.
            layout_top_bar(top_bar, chrome, metrics, band, None, &mut layout);
        }
        if let Some(nav_bar) = &self.nav_bar {
            layout_nav_bar(nav_bar, metrics, inline_position, &mut layout);
        }
        if let Some(action) = &self.bottom_action {
            layout_bottom_action(action, metrics, &mut layout);
        }
        // The page-turn zones start below the top bar and stop above the nav
        // bar. Never the bars themselves: Back and the navigation are the two
        // things a reader must be able to hit without thinking, and a mistimed
        // page turn there would be maddening.
        layout.page_turns = match self.page_turns {
            Some(turns) => PagingState::Declared(turns),
            None => PagingState::None,
        };
        layout.hold = self.hold;
        layout.sweep = self.sweep && self.hold.is_some();
        layout.pinch = self.pinch;
        if let Some(turns) = self
            .page_turns
            .filter(|_| scrollable && self.overlay.is_none())
        {
            let fraction = PageTurns::scroll_fraction(turns.previous).unwrap_or(0);
            browser_controls::scrollbar(
                &mut layout,
                metrics,
                content_top,
                content_bottom,
                fraction,
                turns.position,
            );
        }
        if let Some((turns, (page, of))) = self
            .page_turns
            .filter(|_| position_band > 0 || inline_position.is_some())
            .and_then(|turns| turns.drawable_position().map(|shown| (turns, shown)))
        {
            let band = inline_position.unwrap_or(Rect {
                x: margin,
                y: content_bottom,
                width: metrics.width - 2 * margin,
                height: position_band,
            });
            let side = if inline_position.is_some() {
                metrics.touch_target_minimum()
            } else {
                min(metrics.touch_target_default(), band.width / 3)
            };
            layout.nodes.push(LayoutNode {
                id: NodeId(0),
                rect: band,
                kind: LayoutKind::PagePosition,
                text_lines: vec![format!("{page} of {of}")],
            });
            if page > 1 {
                layout.nodes.push(LayoutNode {
                    id: NodeId(0),
                    rect: Rect {
                        width: side,
                        ..band
                    },
                    kind: LayoutKind::PagePrevious(turns.previous),
                    text_lines: Vec::new(),
                });
            }
            if page < of {
                layout.nodes.push(LayoutNode {
                    id: NodeId(0),
                    rect: Rect {
                        x: band.x + band.width - side,
                        width: side,
                        ..band
                    },
                    kind: LayoutKind::PageNext(turns.next),
                    text_lines: Vec::new(),
                });
            }
        }
        layout.content = Rect {
            x: 0,
            y: content_top,
            width: metrics.width,
            height: max(0, content_bottom - content_top),
        };
        // With no bar at the foot the zones go on to the end of the panel. The
        // margin down there is five millimetres of blank paper, exactly where
        // the thumb of the hand holding the reader rests, and it used to
        // belong to nothing: a page that turned everywhere else sat still.
        let barred = self.nav_bar.is_some() || self.bottom_action.is_some();
        layout.turning = Rect {
            height: if barred {
                layout.content.height
            } else {
                max(0, metrics.height - content_top)
            },
            ..layout.content
        };
        let panel = Rect {
            x: 0,
            y: 0,
            width: metrics.width,
            height: metrics.height,
        };
        let content_bounds = layout.content;
        let pinned_bottom = self.bottom_action.as_ref().map(|action| action.id);
        layout.nodes.retain(|node| {
            if !is_enabled_interactive(node.kind) {
                return true;
            }
            let bounds = if interaction_uses_panel_bounds(node.kind)
                || pinned_bottom == Some(node.id)
                || layout.address_bar == Some(node.id)
            {
                panel
            } else {
                content_bounds
            };
            rect_is_inside(node.rect, bounds)
        });
        // Last, so it is on top of everything -- including the bars, which a
        // popover hanging off a top-bar control has to cover to be readable --
        // and so hit testing, which walks the list backwards, reaches it first.
        if let Some(overlay) = &self.overlay {
            // A selection uses an inline link for its geometry. Only suppress
            // the underline on that anchor, never on a publisher's links.
            if let (true, OverlayKind::Popover { anchor }) = (layout.sweep, overlay.kind) {
                for node in &mut layout.nodes {
                    if node.kind == LayoutKind::InlineLink(anchor) {
                        node.kind = LayoutKind::QuietLink(anchor);
                    }
                }
            }
            layout.selection_handles = SelectionHandles::for_menu(&layout, overlay, metrics);
            layout_overlay(
                overlay,
                metrics,
                prose,
                (content_top, content_bottom),
                self.page_turns.and_then(|turns| turns.menu),
                browser.is_some(),
                &mut layout,
            );
            // A popover cannot also be a page turn: the zones are whatever is
            // left of the content area, and "left over" must not include the
            // thing drawn over it. Said as suppression rather than absence, so
            // that whatever reads this can tell "covered" from "never asked".
            layout.page_turns = PagingState::SuppressedByOverlay;
            layout.hold = None;
            layout.sweep = false;
            layout.pinch = None;
            layout.context_actions.clear();
        }
        // Over even an overlay, though the runtime holds a card back while
        // one is up; and deliberately not a scrim, so it covers only itself.
        if let Some(card) = &chrome.notice {
            notice::layout(card, metrics, band, &mut layout);
        }
        layout
    }

    #[must_use]
    pub fn hit_test(&self, x: i32, y: i32) -> Option<ActionId> {
        self.layout().hit_test(x, y)
    }
}

/// Places an overlay over an already-laid-out screen.
///
/// Everything here is measured against what is already in `layout`, because a
/// popover's position is a fact about where its anchor ended up and cannot be
/// known before the screen has been laid out.
fn layout_overlay(
    overlay: &Overlay,
    metrics: &DisplayMetrics,
    prose: Face,
    content: (i32, i32),
    reading_menu: Option<ActionId>,
    browser: bool,
    layout: &mut Layout,
) {
    // The page-turn menu is a shelf over the bottom of the page. Keeping it
    // out of the flow preserves the current line breaks and page number.
    let docked =
        matches!(overlay.kind, OverlayKind::Popover {anchor} if Some(anchor)==reading_menu);
    let margin = metrics.screen_margin();
    let padding = metrics.space(Space::Small);
    let gap = metrics.space(Space::Tight);
    if let OverlayKind::Popover { anchor } = overlay.kind {
        layout.popover_anchor = Some(anchor);
    }
    layout.overlay_exit = Some(match overlay.kind {
        // A miss still dismisses the panel. Only a deliberate tap on the
        // top bar's Back button follows the book's navigation history.
        OverlayKind::Popover { anchor }
            if reading_menu == Some(ActionId::from_name(PageTurns::READER_CONTROLS))
                && (docked || anchor == ActionId::from_name(PageTurns::READER_LIGHT)) =>
        {
            ActionId::from_name(PageTurns::READER_CLOSE)
        }
        OverlayKind::Dialog { dismiss } if !overlay.draws_a_cross() => dismiss,
        _ => ActionId::BACK,
    });
    // Never the full width. An overlay that reaches both margins is
    // indistinguishable from a new screen, which is the thing it exists not to
    // be: the reader has to be able to see that what they were looking at is
    // still there.
    let widest = min(metrics.width - 4 * margin, metrics.width * 5 / 6);
    let widest = if legacy_typography() {
        widest
    } else {
        widest.min(metrics.readable_width())
    };
    // A modal takes all of that, because a modal is a dialogue and its prose
    // wants the room. A popover takes what it needs, because a popover is
    // usually a short menu: a box of that width holding the word "Delete" is a
    // band across the panel that looks like the screen changed rather than
    // like a mark was pressed. Bounded below so a one word menu is still a
    // comfortable target and still has room for its caret.
    let width = match overlay.kind {
        OverlayKind::Popover { .. } if docked => metrics.width,
        // From Fine, the width of the page's own column of words, centred as
        // it is, so the dialogue's edges are the column's edges. Narrower,
        // it left the ends of the lines behind it showing at its sides, three
        // letters of a word on either edge, which reads as the page breaking
        // through rather than lying under.
        OverlayKind::Modal | OverlayKind::Dialog { .. } if typography() >= Typography::Fine => max(
            1,
            (metrics.width - 2 * margin).min(metrics.readable_width()),
        ),
        OverlayKind::Modal | OverlayKind::Dialog { .. } => widest,
        OverlayKind::Popover { .. } => {
            let narrowest = min(widest, 3 * metrics.touch_target_default());
            let title = if overlay.title.is_empty() {
                0
            } else {
                measure_text(&overlay.title, FontSize::Title).0
            };
            // A menu is measured in the face its rows are drawn in, which on a
            // reading screen is the book's, at the page's size. Measured as
            // the buttons it was given, "Turn the other way" over a terminal
            // set large was sized in the interface's type and drawn in the
            // larger serif, and ran out past the menu's right edge.
            let menu = is_plain_menu(&overlay.nodes);
            overlay
                .nodes
                .iter()
                .map(|node| match node {
                    Node::Button { label, .. } if menu => menu_label_width(label, metrics, prose),
                    _ => intrinsic_width(node, widest - 2 * padding, metrics, prose),
                })
                .chain(std::iter::once(title))
                .max()
                .unwrap_or(widest)
                .saturating_add(2 * padding)
                .clamp(narrowest, widest)
        }
    };
    let inner = width - 2 * padding;

    // Measured first, placed second. Where a popover goes depends on how tall
    // it turned out, so it is laid out into a scratch list at the origin and
    // then moved.
    // A modal is not dismissed by a tap that misses it, on purpose: it is the
    // shape used when an answer is actually required. That makes a way out
    // part of the frame rather than something each application has to
    // remember to put in a row, because the one that forgets has drawn a
    // screen with no way off it. A popover needs none -- a miss puts it away,
    // and a second cross beside the control that opened it is noise.
    let closes = overlay.draws_a_cross();
    let close = if closes {
        metrics.touch_target_default()
    } else {
        0
    };
    // Measured before anything is placed, because how much room the header
    // needs depends on how many lines the title turned out to be. Narrowed by
    // whatever the cross took, so a title is never set underneath it.
    let title_width = max(1, width - 2 * padding - close);
    // A dialogue's title is its question, and a question cut in half is worse
    // than a dialogue one line taller: "Download Mrs Dalloway?" was reaching
    // the reader as "Download Mrs" at the larger reader text settings. A
    // popover's title is a label over a short menu, and stays on one line.
    let title_lines: Vec<String> = if overlay.title.is_empty() {
        Vec::new()
    } else {
        wrap_text_in(&overlay.title, title_width, FontSize::Title, prose)
            .into_iter()
            .take(match overlay.kind {
                OverlayKind::Modal | OverlayKind::Dialog { .. } => 2,
                OverlayKind::Popover { .. } => 1,
            })
            .collect()
    };
    let mut scratch = Layout::default();
    let mut cursor = padding;
    let title_height =
        FontSize::Title.line_height() * i32::try_from(title_lines.len()).unwrap_or(0);
    // The cross and the title share one band, so a modal with no title still
    // has room for the cross and one with a short title does not overlap it.
    let header = max(title_height, close);
    if header > 0 {
        cursor = cursor.saturating_add(header).saturating_add(gap);
    }
    let overlay_bottom = metrics.height.saturating_sub(2 * margin + padding);
    for (position, node) in overlay.nodes.iter().enumerate() {
        if scratch.nodes.len() >= MAX_LAYOUT_NODES {
            break;
        }
        let previous = position.checked_sub(1).map(|before| &overlay.nodes[before]);
        cursor = cursor.saturating_add(space_before(previous, node, metrics, prose));
        if let Node::Grid {
            id,
            square: false,
            columns,
            cells,
        } = node
        {
            if docked && !cells.is_empty() && cells.iter().all(|cell| cell.glyph.is_some()) {
                let bounds = Rect {
                    x: padding,
                    y: cursor,
                    width: inner,
                    height: overlay_bottom - cursor,
                };
                cursor = layout_reading_tools(*id, *columns, cells, bounds, metrics, &mut scratch)
                    .saturating_add(gap);
                continue;
            }
        }
        let bottom = flow_node_bottom(
            node,
            &overlay.nodes[position + 1..],
            padding,
            inner,
            overlay_bottom,
            metrics,
            prose,
            gap,
            scratch.book_margins,
            true,
        );
        cursor = with_flow_height_bound(bottom < overlay_bottom, || {
            layout_flow_node(
                node,
                padding,
                cursor,
                inner,
                bottom,
                0,
                metrics,
                prose,
                &mut scratch,
            )
        });
        cursor = cursor.saturating_add(gap);
    }
    // Set as a menu before the height is taken, because rows set in the book's
    // face can be taller than the buttons they were laid out as.
    let end = if matches!(overlay.kind, OverlayKind::Popover { .. }) {
        set_as_menu(
            &overlay.nodes,
            &mut scratch,
            padding,
            inner,
            metrics,
            prose,
            browser || layout.selection_handles.is_some(),
        )
    } else {
        None
    };
    let height = min(
        end.map_or(cursor - gap, |end| end) + padding,
        metrics.height - 2 * margin,
    );

    let caret = metrics.space(Space::Small);
    let (x, y, side) = match overlay.kind {
        OverlayKind::Popover { .. } if docked => (0, metrics.height - height, None),
        OverlayKind::Modal | OverlayKind::Dialog { .. } => {
            let x = (metrics.width - width) / 2;
            let y = if typography() >= Typography::Fine {
                clear_dialog_top(layout, content, x, width, height)
                    .unwrap_or((metrics.height - height) / 2)
            } else {
                (metrics.height - height) / 2
            };
            (x, y, None)
        }
        OverlayKind::Popover { anchor } => {
            // Everything that acts on the anchor, taken together. A control
            // is one rectangle, but words picked out on a page are a rectangle
            // a line, and a menu hung from the first of them covered the rest
            // of the words it was about.
            let target = layout
                .nodes
                .iter()
                .filter(|node| node.kind.acts_on() == Some(anchor))
                .map(|node| node.rect)
                .reduce(|all, rect| {
                    let x = min(all.x, rect.x);
                    let y = min(all.y, rect.y);
                    Rect {
                        x,
                        y,
                        width: max(all.x + all.width, rect.x + rect.width) - x,
                        height: max(all.y + all.height, rect.y + rect.height) - y,
                    }
                });
            let Some(target) = target else {
                // An anchor that is not on the screen is an application bug,
                // and the least surprising thing to do with a popover that has
                // nothing to point at is to centre it rather than to drop it:
                // dropping it loses whatever it was going to say.
                return layout_overlay(
                    &Overlay {
                        kind: OverlayKind::Modal,
                        ..overlay.clone()
                    },
                    metrics,
                    prose,
                    content,
                    None,
                    browser,
                    layout,
                );
            };
            // Below the anchor if it fits, above it if that fits instead, and
            // otherwise on whichever side has more room, cut into the panel.
            //
            // The caret is decided from where the box actually ended up rather
            // than from which branch was taken. A panel too tall for either
            // side gets clamped into the middle of the screen, and the branch
            // that placed it there used to still claim a direction: the type
            // panel on a Clara hung from the top margin, covered its own
            // anchor, and drew a caret at the far bottom corner pointing down
            // at the page. A mark pointing at nothing is worse than no mark.
            let clearance = layout
                .selection_handles
                .map_or(0, SelectionHandles::clearance);
            let below = target.y + target.height + caret + clearance;
            let room_below = metrics.height - margin - below;
            let room_above = target.y - caret - margin - clearance;
            let y = if height <= room_below || room_below >= room_above {
                below
            } else {
                max(margin, target.y - caret - height - clearance)
            };
            let y = y.clamp(margin, max(margin, metrics.height - margin - height));
            let side = if y >= target.y + target.height {
                Some(Side::Up)
            } else if y + height <= target.y {
                Some(Side::Down)
            } else {
                None
            };
            let facing = layout.selection_handles.map_or(target, |handles| {
                let at = if side == Some(Side::Down) {
                    handles.first
                } else {
                    handles.last
                };
                layout.text_hits[at].0
            });
            let side = side.map(|side| (side, facing));
            // Centred on the anchor, then pulled back inside the margins. The
            // caret stays with the anchor rather than with the box, which is
            // what makes an edge-anchored popover still point at the right
            // control.
            let wanted = facing.x + (facing.width - width) / 2;
            let rightmost = max(margin, metrics.width - margin - width);
            let x = wanted.clamp(margin, rightmost);
            let after = target.x + target.width + clearance + caret;
            let before = target.x - clearance - caret - width;
            if layout.selection_handles.is_some() && (after <= rightmost || before >= margin) {
                let y = (target.y + (target.height - height) / 2)
                    .clamp(margin, max(margin, metrics.height - margin - height));
                if after <= rightmost {
                    (after, y, Some((Side::Left, target)))
                } else {
                    (before, y, Some((Side::Right, target)))
                }
            } else if let Some(handles) = layout.selection_handles.filter(|_| side.is_none()) {
                // A near-page-long passage leaves no room above or below.
                // Tuck the menu opposite the handle it would otherwise cover.
                let near = if room_below >= room_above {
                    handles.last
                } else {
                    handles.first
                };
                let word = layout.text_hits[near].0;
                let x = if word.x + word.width / 2 < metrics.width / 2 {
                    rightmost
                } else {
                    margin
                };
                (x, y, None)
            } else {
                (x, y, side)
            }
        }
    };

    // The scrim covers the panel and draws nothing. It exists so a tap that
    // misses the overlay is reported as a miss rather than reaching the screen
    // underneath, which would let a reader press a control they cannot see.
    layout.nodes.push(LayoutNode {
        id: overlay.id,
        rect: Rect {
            x: 0,
            y: 0,
            width: metrics.width,
            height: metrics.height,
        },
        kind: LayoutKind::Scrim {
            dismisses: overlay.dismissed_by_a_miss(),
        },
        text_lines: Vec::new(),
    });
    // Keep tool hit targets fixed. Extend the paper up to the start of a
    // partially covered line without reflowing the book when the menu opens.
    let paper_top = if docked {
        // Rich text also emits an empty node spanning the entire paragraph.
        // Only the painted runs determine which line the shelf cuts through.
        let mut edge = y;
        for node in layout.nodes.iter().rev() {
            let rect = node.rect;
            if rect.y >= edge {
                continue;
            }
            match node.kind {
                // Hide a trailing heading with its first line of prose.
                LayoutKind::Heading(_) => edge = rect.y,
                LayoutKind::Picture(_) | LayoutKind::TableCell | LayoutKind::Text => break,
                LayoutKind::Initial { .. } if rect.y + rect.height > edge => edge = rect.y,
                LayoutKind::RichText(_) | LayoutKind::JustifiedText(..)
                    if !node.text_lines.is_empty() =>
                {
                    if rect.y + rect.height <= edge {
                        break;
                    }
                    edge = rect.y;
                }
                _ => {}
            }
        }
        edge
    } else {
        y
    };
    layout.nodes.push(LayoutNode {
        id: overlay.id,
        rect: Rect {
            x,
            y: paper_top,
            width,
            height: height + (y - paper_top),
        },
        kind: LayoutKind::Overlay,
        text_lines: Vec::new(),
    });
    if let Some((side, target)) = side {
        // Clamped so the caret cannot leave the box it belongs to, which is
        // what happens when a popover is pushed back inside the margin and its
        // anchor is right at the edge.
        let cx = (target.x + target.width / 2)
            .clamp(x + padding, (x + width - padding - caret).max(x + padding));
        let cy = (target.y + target.height / 2)
            .clamp(y + padding, (y + height - padding - caret).max(y + padding));
        let (caret_x, caret_y) = match side {
            Side::Up => (cx - caret / 2, y - caret),
            Side::Down => (cx - caret / 2, y + height),
            Side::Left => (x - caret, cy - caret / 2),
            Side::Right => (x + width, cy - caret / 2),
        };
        layout.nodes.push(LayoutNode {
            id: overlay.id,
            rect: Rect {
                x: caret_x,
                y: caret_y,
                width: caret,
                height: caret,
            },
            kind: LayoutKind::OverlayCaret(side),
            text_lines: Vec::new(),
        });
    }
    if !title_lines.is_empty() {
        layout.nodes.push(LayoutNode {
            id: overlay.id,
            rect: Rect {
                x: x + padding,
                y: y + padding + (header - title_height) / 2,
                width: title_width,
                height: title_height,
            },
            kind: LayoutKind::OverlayTitle,
            text_lines: title_lines,
        });
    }
    if closes {
        layout.nodes.push(LayoutNode {
            id: overlay.id,
            rect: Rect {
                x: x + width - padding - close,
                y: y + padding,
                width: close,
                height: close,
            },
            kind: LayoutKind::OverlayClose,
            text_lines: Vec::new(),
        });
    }
    // Moved into place wholesale. Anything that fell past the bottom is left
    // out rather than drawn over the edge, which is the same rule the main
    // flow follows.
    let bottom = y + height - padding;
    for mut node in scratch.nodes {
        node.rect.x += x;
        node.rect.y += y;
        if node.rect.y + node.rect.height > bottom {
            note_cut_short();
            continue;
        }
        if layout.nodes.len() >= MAX_LAYOUT_NODES {
            break;
        }
        layout.nodes.push(node);
    }
}

/// A reader can have both a bookmark and a list of saved places, or both
/// contents and links. Give each mark its name and one uninterrupted target
/// for the pair. Other popovers and media controls keep their usual grids.
fn layout_reading_tools(
    id: NodeId,
    columns: u8,
    cells: &[Cell],
    bounds: Rect,
    metrics: &DisplayMetrics,
    layout: &mut Layout,
) -> i32 {
    let gap = metrics.space(Space::Tight);
    let line = FontSize::Caption.line_height();
    let mark = metrics.touch_target_minimum() * 3 / 5;
    let height = metrics.touch_target_default().max(mark + line + 3 * gap);
    let needs: Vec<_> = cells
        .iter()
        .map(|cell| {
            let width = measure_text(&cell.label, FontSize::Caption).0;
            metrics
                .touch_target_minimum()
                .max(width.saturating_add(2 * gap))
        })
        .collect();
    // Balance the rows when the labels cannot share one line. Seven tools
    // become four and three, rather than six and a lone final button.
    let columns = (1..=cells.len())
        .find_map(|rows| {
            let count = cells.len().div_ceil(rows);
            (count <= usize::from(columns)
                && needs
                    .chunks(count)
                    .all(|row| row.iter().copied().fold(0, i32::saturating_add) <= bounds.width))
            .then_some(count)
        })
        .unwrap_or(1);

    let mut y = bounds.y;
    for (row, widths) in cells.chunks(columns).zip(needs.chunks(columns)) {
        if y + height > bounds.y + bounds.height {
            note_cut_short();
            break;
        }
        let mut x = bounds.x;
        for (cell, width) in row.iter().zip(shared_slot_widths(widths, bounds.width)) {
            if layout.nodes.len() + 3 > MAX_LAYOUT_NODES {
                note_cut_short();
                return y;
            }
            let Some(glyph) = cell.glyph else { continue };
            let top = y + (height - mark - gap - line) / 2;
            layout.nodes.push(LayoutNode {
                id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height,
                },
                kind: LayoutKind::Cell(cell.action, CellStyle::Plain, cell.selected),
                text_lines: Vec::new(),
            });
            layout.nodes.push(LayoutNode {
                id,
                rect: Rect {
                    x: x + (width - mark) / 2,
                    y: top,
                    width: mark,
                    height: mark,
                },
                kind: if cell.selected && vector::held(glyph).is_some() {
                    LayoutKind::HeldGlyph(glyph)
                } else {
                    LayoutKind::InlineGlyph(glyph, false)
                },
                text_lines: Vec::new(),
            });
            layout.nodes.push(LayoutNode {
                id,
                rect: Rect {
                    x,
                    y: top + mark + gap,
                    width,
                    height: line,
                },
                kind: LayoutKind::TileLabel,
                text_lines: vec![one_line(&cell.label, width, FontSize::Caption)],
            });
            x += width;
        }
        y += height;
    }
    y
}

/// Sets a popover that is nothing but ordinary buttons as a menu: each
/// button a row with its label at the leading edge, and a hairline between
/// rows. Every row runs the width of the popover, its label at the same
/// margin a title would take, rather than each button being as wide as its
/// own label and centred under the one above it.
///
/// A popover's frame is already a box. Outlining every choice inside it drew
/// a stack of boxes in a box, which read as a form rather than a menu, and
/// every other menu on the system is rows. Only the drawing changes: each row
/// takes the rectangle its button was measured into and the hairline sits in
/// the gap between them, so a popover is exactly as tall as an application at
/// any protocol measured it. A popover with a filled or a disabled button
/// keeps its buttons, because a row has no way to show either.
///
/// A row's words are drawn in the screen's prose face, so they are wrapped in
/// it here too, and a row whose words came out taller than its button grows
/// and moves the rows under it down. On a reading screen that face is the
/// book's, at the page's size rather than the interface's: the rows were
/// wrapped and sized as interface buttons and painted in the larger serif, so
/// a long choice ran past the menu's edge and every row was crowded by the
/// one under it. Everywhere else the face is the one the buttons were laid
/// out in, and nothing moves. Returns where the last row ends, or `None` when
/// the popover is not a menu and keeps its buttons.
fn set_as_menu(
    nodes: &[Node],
    scratch: &mut Layout,
    left: i32,
    width: i32,
    metrics: &DisplayMetrics,
    prose: Face,
    compact: bool,
) -> Option<i32> {
    if !is_plain_menu(nodes)
        || !scratch
            .nodes
            .iter()
            .all(|node| matches!(node.kind, LayoutKind::Button(..)))
    {
        return None;
    }
    let rule = if compact {
        metrics.hairline()
    } else {
        metrics.rule_thickness()
    };
    let finger = if compact {
        metrics.top_bar_height()
    } else {
        metrics.touch_target_default()
    }
    .max(metrics.touch_target_minimum());
    let measure = menu_wrap_width(width, metrics);
    let line_height = FontSize::Body.line_height_in(prose);
    let buttons = std::mem::take(&mut scratch.nodes);
    let mut previous_bottom = None;
    let mut previous_measured_bottom = None;
    let mut end = None;
    for button in buttons {
        let LayoutKind::Button(action, ..) = button.kind else {
            continue;
        };
        let label = nodes.iter().find_map(|node| match node {
            Node::Button { id, label, .. } if *id == button.id => Some(label.as_str()),
            _ => None,
        });
        let text_lines = label.map_or(button.text_lines, |label| {
            wrap_text_in(label, measure, FontSize::Body, prose)
        });
        let lines = i32::try_from(text_lines.len().max(1)).unwrap_or(1);
        // The same gap the flow put between the two buttons, under wherever
        // the row above now ends.
        let y = match (previous_bottom, previous_measured_bottom) {
            (Some(bottom), _) if compact => bottom + rule,
            (Some(bottom), Some(measured)) => bottom + (button.rect.y - measured),
            _ => button.rect.y,
        };
        previous_measured_bottom = Some(button.rect.y + button.rect.height);
        let rect = Rect {
            x: left,
            y,
            width,
            height: max(finger, lines.saturating_mul(line_height)),
        };
        if let Some(bottom) = previous_bottom {
            scratch.nodes.push(LayoutNode {
                id: button.id,
                rect: Rect {
                    x: rect.x,
                    y: bottom + (rect.y - bottom - rule) / 2,
                    width: rect.width,
                    height: rule,
                },
                kind: LayoutKind::RowRule,
                text_lines: Vec::new(),
            });
        }
        previous_bottom = Some(rect.y + rect.height);
        end = previous_bottom;
        let words = lines.saturating_mul(line_height);
        scratch.nodes.push(LayoutNode {
            id: button.id,
            rect,
            kind: LayoutKind::Row(action),
            text_lines: Vec::new(),
        });
        scratch.nodes.push(LayoutNode {
            id: button.id,
            rect: Rect {
                x: rect.x,
                y: rect.y + (rect.height - words) / 2,
                width: rect.width,
                height: words,
            },
            kind: LayoutKind::RowTitle,
            text_lines,
        });
    }
    end
}

/// Whether a popover holding `nodes` is drawn as a menu of rows: nothing but
/// enabled buttons without a fill. See [`set_as_menu`].
fn is_plain_menu(nodes: &[Node]) -> bool {
    !nodes.is_empty()
        && nodes.iter().all(|node| {
            matches!(
                node,
                Node::Button {
                    state: ControlState::Enabled,
                    emphasis: Emphasis::Normal,
                    ..
                }
            )
        })
}

/// How wide a menu row's words may run inside a popover `width` wide: what a
/// button that wide leaves its label, so a menu in the interface's face wraps
/// exactly where its buttons did.
fn menu_wrap_width(width: i32, metrics: &DisplayMetrics) -> i32 {
    if legacy_typography() {
        width - 32
    } else {
        width.saturating_sub(2 * metrics.tenth_mm(BUTTON_HORIZONTAL_PADDING_TENTH_MM))
    }
}

/// How wide a menu wants to be for one choice: the words in the face the row
/// draws them in, and the padding a button of them would have. It is the
/// button's own measure in [`intrinsic_width`] with the face put right, so a
/// menu in the interface's face is exactly as wide as it always was.
fn menu_label_width(label: &str, metrics: &DisplayMetrics, prose: Face) -> i32 {
    measure_text_in(label, FontSize::Body, prose)
        .0
        .saturating_add(2 * metrics.tenth_mm(BUTTON_HORIZONTAL_PADDING_TENTH_MM))
}

/// Where a dialogue `height` tall and `width` wide at `x` goes, from
/// [`Typography::Fine`]: centred in the content area between the bars, then
/// moved the least distance that puts both its edges in clear space.
///
/// Centred on the whole panel, a dialogue's top edge fell wherever the panel's
/// middle happened to be, and on the store's app page that was through the
/// middle of the app's icon: half a glyph sticking out above a box reads as
/// something broken, not as something behind. Nothing behind is moved; the
/// dialogue is. `None` when it is taller than the content area, which keeps
/// the old centring on the panel.
fn clear_dialog_top(
    layout: &Layout,
    content: (i32, i32),
    x: i32,
    width: i32,
    height: i32,
) -> Option<i32> {
    let (top, bottom) = content;
    let room = bottom.saturating_sub(top).saturating_sub(height);
    if room < 0 {
        return None;
    }
    // What a reader sees as a thing: words, marks and pictures. Bars, bands,
    // spacers and a row's own tap target are the ground they stand on, and
    // an edge across those is an edge across paper.
    let marks: Vec<Rect> = layout
        .nodes
        .iter()
        .filter(|node| {
            node.rect.x < x + width
                && node.rect.x + node.rect.width > x
                && (layout_text_style(node).is_some_and(|_| !node.text_lines.is_empty())
                    || matches!(
                        node.kind,
                        LayoutKind::SplashGlyph(_)
                            | LayoutKind::TileGlyph(_)
                            | LayoutKind::TileGlyphMuted(_)
                            | LayoutKind::InlineGlyph(..)
                            | LayoutKind::HeldGlyph(_)
                            | LayoutKind::RowLead(_)
                            | LayoutKind::Picture(_)
                            | LayoutKind::FramedPicture(_)
                            | LayoutKind::Button(..)
                            | LayoutKind::BannerWords(..)
                    ))
        })
        .map(|node| node.rect)
        .collect();
    let cuts = |edge: i32| {
        marks
            .iter()
            .any(|rect| rect.y < edge && rect.y + rect.height > edge)
    };
    let centred = top + room / 2;
    let clear = |y: i32| !cuts(y) && !cuts(y + height);
    for step in 0..=room {
        for y in [centred - step, centred + step] {
            if (top..=top + room).contains(&y) && clear(y) {
                return Some(y);
            }
        }
    }
    Some(centred)
}

/// Lays out the strip carrying the clock, the radio and the battery.
///
/// Returns the height it took, which is zero when there is nothing worth
/// showing: a device with no clock, no battery reading and no radio would
/// otherwise give up five millimetres of a small panel to an empty strip.
fn layout_status_band(status: &Status, metrics: &DisplayMetrics, layout: &mut Layout) -> i32 {
    let height = metrics.status_band_height();
    let margin = metrics.screen_margin();
    layout.nodes.push(LayoutNode {
        id: NodeId(0),
        rect: Rect {
            x: 0,
            y: 0,
            width: metrics.width,
            height,
        },
        kind: LayoutKind::StatusBand,
        text_lines: Vec::new(),
    });
    let clock_width = if status.clock.is_empty() {
        0
    } else {
        min(
            metrics.width / 3,
            figures_width(&status.clock, FontSize::Caption, Face::Text),
        )
    };
    if clock_width > 0 {
        layout.nodes.push(LayoutNode {
            id: NodeId(0),
            rect: Rect {
                x: margin,
                y: 0,
                // As wide as the figure, not a third of the panel. The clock
                // is redrawn every minute and the box it claims is the box
                // that gets repainted, so a generous one costs a third of the
                // band in ink each time. It can be sized exactly because the
                // digits go on a fixed advance, so this width is the same at
                // every minute of the day.
                width: clock_width,
                height,
            },
            kind: LayoutKind::StatusClock,
            text_lines: vec![status.clock.clone()],
        });
    }
    // Marks are placed from the trailing edge inwards, in the order given,
    // and stop before they would reach the clock. Dropping the innermost is
    // better than overlapping: a mark drawn over the time is two marks nobody
    // can read.
    let mark = height * 7 / 10;
    let gap = metrics.space(Space::Small);
    let floor = margin + clock_width + gap;
    let mut right = metrics.width - margin;
    for status_mark in &status.marks {
        let width = status_mark.width(mark, metrics);
        if right - width < floor {
            break;
        }
        right -= width;
        layout.nodes.push(LayoutNode {
            id: NodeId(0),
            rect: Rect {
                x: right,
                y: 0,
                width,
                height,
            },
            kind: LayoutKind::StatusMark(*status_mark),
            text_lines: Vec::new(),
        });
        right -= gap;
    }
    height
}

/// The size a screen's own title is set at, in the bar at the top.
///
/// Title, which the typesetter sets in the heading cut. It was Title once
/// before, at 4.2 millimetres under a 5.4 millimetre page heading, and came
/// down to Body because two loud lines a centimetre apart gave every screen
/// two titles. Body turned out to be the other mistake: in the weight and
/// size of every row beneath it the bar read as one more line of the list,
/// and the top of the screen had no anchor at all. Since then the scale has
/// come down round it. Title is 3.8 millimetres and a page's heading 4.6, so
/// the bar names the screen in the cut a book sets its running head in and
/// the heading under it still leads the page.
const BAR_TITLE: FontSize = FontSize::Title;

/// The launcher has no Back target. Give its wordmark one quieter step
/// without shrinking destination labels or overriding a chosen text size.
fn with_bar_title<T>(chrome: &Chrome, face: Face, body: impl FnOnce() -> T) -> T {
    if (face == Face::Reading || (!chrome.back && chrome.status.is_some()))
        && text_scale() == TextScale::Default
    {
        with_text_scale(TextScale::Smaller, body)
    } else {
        body()
    }
}

/// How thick the line under the top bar is when it carries an accent, in
/// tenths of a millimetre.
///
/// A rule is three tenths, which is two pixels of colour on a panel that
/// resolves colour at half its grey resolution: a line that thin comes out
/// grey with a fringe. Eight tenths is five colour pixels, enough to read as
/// the colour it is, and about what the stock reader draws under its current
/// tab. The extra is taken upwards out of the bar, so nothing under it moves.
const BAR_ACCENT_TENTH_MM: i32 = 8;

/// Where the accent is painted, given the rule under the bar: the same foot
/// and the same width, thickened upwards into the bar.
fn bar_accent_rect(rule: Rect, metrics: &DisplayMetrics) -> Rect {
    let thickness = max(rule.height, metrics.tenth_mm(BAR_ACCENT_TENTH_MM));
    Rect {
        y: rule.y + rule.height - thickness,
        height: thickness,
        ..rule
    }
}

/// How far a bar control's target hangs outside the margin so that the ink
/// of its mark ends on it.
struct BarHang {
    /// For the way back, whose arrow is a narrow stroke in the middle of its
    /// box.
    back: i32,
    /// For a picture, which fills its box.
    picture: i32,
}

/// See [`BarHang`]. The mark is drawn in the middle three fifths of its
/// target ([`bar_mark`]), and the arrow's stroke begins three eighths of the
/// way across that.
const fn bar_mark_hang(control: i32) -> BarHang {
    let mark = control * 3 / 5;
    let picture = (control - mark) / 2;
    BarHang {
        back: picture + mark * 3 / 8 - mark / 24,
        picture,
    }
}

// Paragraph wrapping can break right after the scheme, hiding the entire
// hostname. Fit addresses by glyph width and keep the end of long hosts.
fn address_line(value: &str, width: i32) -> String {
    let size = FontSize::Body;
    let Some((scheme, rest)) = value
        .split_once("://")
        .filter(|(scheme, _)| matches!(*scheme, "http" | "https"))
    else {
        return one_line(value, width, size);
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let fits = |line: &str| measure_text(line, size).0 <= width;
    if fits(value) {
        return value.to_owned();
    }
    if !fits(&format!("{scheme}://{host}…")) {
        let mut suffix = String::new();
        for c in host.chars().rev() {
            if !fits(&format!("{scheme}://…{c}{suffix}")) {
                break;
            }
            suffix.insert(0, c);
        }
        return format!("{scheme}://…{suffix}");
    }
    let mut line = format!("{scheme}://{host}");
    for c in rest[host.len()..].chars() {
        if !fits(&format!("{line}{c}…")) {
            break;
        }
        line.push(c);
    }
    line.push('…');
    line
}

// Only an explicitly declared, standalone address field can occupy the title.
// On narrow screens or at large type sizes keep the ordinary full-width field.
fn layout_address_bar(
    field: &Node,
    slot: Rect,
    metrics: &DisplayMetrics,
    layout: &mut Layout,
) -> bool {
    let Node::Field {
        id,
        action,
        value,
        placeholder,
        kind: FieldKind::Address,
        label: None,
        hint: None,
        error: None,
        clear: None,
    } = field
    else {
        return false;
    };
    let height = metrics
        .touch_target_minimum()
        .max(FontSize::Body.line_height());
    let inset = metrics.space(Space::Small);
    let width = slot.width - height - inset;
    if height > slot.height || width < 2 * height {
        return false;
    }
    let rect = Rect {
        y: slot.y + (slot.height - height) / 2,
        height,
        ..slot
    };
    layout.address_bar = Some(*id);
    layout.nodes.push(LayoutNode {
        id: *id,
        rect,
        kind: LayoutKind::Field(*action, false),
        text_lines: Vec::new(),
    });
    let empty = value.is_empty();
    let line = FontSize::Body.line_height();
    layout.nodes.push(LayoutNode {
        id: *id,
        rect: Rect {
            x: rect.x + height,
            y: rect.y + (height - line) / 2,
            width,
            height: line,
        },
        kind: LayoutKind::FieldValue(empty),
        text_lines: vec![if empty {
            one_line(placeholder, width, FontSize::Body)
        } else {
            address_line(value, width)
        }],
    });
    true
}

fn layout_top_bar(
    top_bar: &TopBar,
    chrome: &Chrome,
    metrics: &DisplayMetrics,
    top: i32,
    address: Option<&Node>,
    layout: &mut Layout,
) -> i32 {
    let margin = metrics.screen_margin();
    let height = metrics.top_bar_height();
    let width = metrics.width - 2 * margin;
    layout.nodes.push(LayoutNode {
        id: top_bar.id,
        rect: Rect {
            x: 0,
            y: top,
            width: metrics.width,
            height,
        },
        kind: LayoutKind::TopBar,
        text_lines: Vec::new(),
    });

    // Never taller than the bar it sits in. The comfortable control default is
    // ten millimetres and the bar is shorter, so taken literally this
    // put a control that overhangs its own bar at a negative offset, the back
    // chevron was drawn larger than the bar, sticking out above it. Clamped
    // here rather than at each control, because every one of them is centred
    // against the same height.
    let control = min(metrics.touch_target_default(), height);
    let hang = bar_mark_hang(control);
    let mut title_x = margin;
    let mut title_width = width;
    if chrome.back {
        // The arrow stands on the margin, where the clock above it and the
        // page under it begin, and its target reaches out towards the bezel
        // to put it there. Centred in a square that started at the margin it
        // stood a third of a centimetre in from everything else on the
        // screen, a mark belonging to neither the edge nor the title.
        let x = max(0, margin - hang.back);
        layout.nodes.push(LayoutNode {
            id: top_bar.id,
            rect: Rect {
                x,
                y: top + (height - control) / 2,
                width: control,
                height: control,
            },
            kind: LayoutKind::Back,
            text_lines: Vec::new(),
        });
        let taken = (x + control).saturating_sub(margin);
        title_x = title_x.saturating_add(taken);
        title_width = title_width.saturating_sub(taken);
    }
    // Right to left, in the order they were added, so adding a control never
    // moves the one that was already there: a reader who knows where "Aa" is
    // must still find it there on the next screen that carries it.
    //
    // A picture's ink ends on the margin too, under the battery, so the first
    // target starts a little outside it. Words already end where their box
    // does and are left where they were.
    let leads_with_picture = top_bar
        .actions
        .first()
        .is_some_and(|action| action.glyph.is_some());
    let mut action_right = metrics.width - margin
        + if leads_with_picture {
            min(hang.picture, margin)
        } else {
            0
        };
    for action in top_bar.actions.iter().take(MAX_BAR_ACTIONS) {
        let wanted = if action.glyph.is_some() {
            // Square. A picture has no natural width to measure, and a target
            // narrower than the bar is tall is one a thumb misses.
            control
        } else {
            let size = if FontSize::Body.line_height() <= control {
                FontSize::Body
            } else {
                FontSize::Caption
            };
            let (text_width, _) = measure_text(&action.label, size);
            max(
                control,
                text_width.saturating_add(metrics.space(Space::Medium)),
            )
        };
        let available = action_right.saturating_sub(margin);
        let action_width = if legacy_typography() {
            wanted
        } else {
            if available <= 0 {
                break;
            }
            wanted.min(available)
        };
        layout.nodes.push(LayoutNode {
            id: top_bar.id,
            rect: Rect {
                x: action_right - action_width,
                y: top + (height - control) / 2,
                width: action_width,
                height: control,
            },
            kind: match action.glyph {
                Some(glyph) => LayoutKind::BarGlyph(action.action, glyph),
                None => LayoutKind::BarAction(action.action),
            },
            text_lines: vec![action.label.clone()],
        });
        let taken = action_width.saturating_add(metrics.space(Space::Small));
        action_right -= taken;
        title_width = title_width.saturating_sub(taken);
    }

    // A word beside the arrow makes the way out explicit. Give its ink
    // the same hit target and drop it first on narrow or enlarged bars.
    if address.is_none()
        && chrome.back
        && layout.prose_face == Face::Reading
        && !legacy_typography()
    {
        let extra = measure_text("Back", FontSize::Body).0 + metrics.space(Space::Medium);
        if title_width - extra >= 4 * control && FontSize::Body.line_height() <= height {
            if let Some(back) = layout
                .nodes
                .iter_mut()
                .rev()
                .find(|n| n.kind == LayoutKind::Back)
            {
                back.rect.width += extra;
                back.text_lines.push("Back".into());
                title_x += extra;
                title_width -= extra;
            }
        }
    }
    let slot = Rect {
        x: title_x,
        y: top,
        width: title_width,
        height,
    };
    if !address.is_some_and(|field| layout_address_bar(field, slot, metrics, layout)) {
        with_bar_title(chrome, layout.prose_face, || {
            layout.nodes.push(LayoutNode {
                id: top_bar.id,
                rect: Rect {
                    x: title_x,
                    y: top + (height - BAR_TITLE.line_height()) / 2,
                    width: max(0, title_width),
                    height: BAR_TITLE.line_height(),
                },
                kind: LayoutKind::TopBarTitle,
                // One line only. A title that wraps is a title that is too long, and
                // growing the bar to fit it would move every screen's content.
                //
                // Ellipsised rather than simply cut. Keeping the first wrapped line
                // and dropping the rest silently reads as the whole title: a Hacker
                // News thread titled "US citizen charged after GrapheneOS phone wipes
                // during airport search" appeared on the panel as "US citizen charged
                // after", which is a different and much worse sentence.
                text_lines: vec![one_line(&top_bar.title, title_width, BAR_TITLE)],
            });
        });
    }

    layout.nodes.push(LayoutNode {
        id: top_bar.id,
        rect: Rect {
            x: 0,
            y: top + height,
            width: metrics.width,
            height: metrics.rule_thickness(),
        },
        // Its own kind and not a plain divider, so the painter can tell the
        // one rule that may carry a screen's accent from every other rule on
        // the page. It is still one node where there was one: applications'
        // routes address a screen's nodes by position, and a second node for
        // the accent moved every one of them along by a place.
        kind: LayoutKind::BarRule,
        text_lines: Vec::new(),
    });
    // Where the bar ends, not how tall it is. Returning the height was right
    // only while nothing was ever placed above the bar: the caller assigns
    // this to its cursor, so with a status band drawn the bar moved down by
    // the band and the content did not, and the first row of a grid was laid
    // out underneath the title. It never showed in simulation, because the
    // simulator drew no band and a band of zero makes the two the same
    // number.
    top.saturating_add(height)
        .saturating_add(metrics.rule_thickness())
}

/// Draws one control in the band a bottom bar would have occupied.
///
/// Deliberately the same reserved height as a nav bar and the same rule above
/// it, so the two are interchangeable from the content's point of view and a
/// screen that swaps one for the other does not reflow. The control is a
/// [`LayoutKind::Button`] like any other, which is what makes it hit-tested,
/// drawn and repainted by the code that already does all three.
fn layout_bottom_action(bottom: &BottomAction, metrics: &DisplayMetrics, layout: &mut Layout) {
    let band = metrics.nav_bar_height();
    let top = metrics.height - band;
    let rule = metrics.rule_thickness();
    layout.nodes.push(LayoutNode {
        id: bottom.id,
        rect: Rect {
            x: 0,
            y: top,
            width: metrics.width,
            height: band,
        },
        kind: LayoutKind::Spacer,
        text_lines: Vec::new(),
    });
    layout.nodes.push(LayoutNode {
        id: bottom.id,
        rect: Rect {
            x: 0,
            y: top,
            width: metrics.width,
            height: rule,
        },
        kind: LayoutKind::Divider,
        text_lines: Vec::new(),
    });
    let margin = metrics.screen_margin();
    let width = max(1, metrics.width - margin * 2);
    // Never taller than the band it was given, and centred in what is left of
    // it below the rule, so the control has the same air above and below
    // instead of sitting on the bottom edge of the panel.
    let height = min(
        band.saturating_sub(rule),
        max(
            metrics.touch_target_minimum(),
            metrics.touch_target_default(),
        ),
    );
    let y = top
        .saturating_add(rule)
        .saturating_add((band - rule - height) / 2);
    match &bottom.beside {
        None => layout_band_button(
            bottom.id,
            &bottom.action,
            (margin, y, width, height),
            false,
            metrics,
            layout,
        ),
        Some(beside) => {
            // Two controls share the row at the same width, the gap between
            // them the one a row of buttons keeps everywhere else.
            let gap = metrics.space(Space::Small);
            let each = max(1, (width - gap) / 2);
            // The bar already has its own top rule. A short stroke separates
            // its two actions without enclosing either one.
            layout.nodes.push(LayoutNode {
                id: bottom.id,
                rect: Rect {
                    x: margin + each + (gap - rule) / 2,
                    y: y + height / 4,
                    width: rule,
                    height: height / 2,
                },
                kind: LayoutKind::RowRule,
                text_lines: Vec::new(),
            });
            layout_band_button(
                bottom.id,
                &bottom.action,
                (margin, y, each, height),
                true,
                metrics,
                layout,
            );
            let right = margin + each + gap;
            layout_band_button(
                bottom.id,
                beside,
                (right, y, margin + width - right, height),
                true,
                metrics,
                layout,
            );
        }
    }
}

/// One control in the bottom band, with its mark beside the word, in the
/// `(x, y, width, height)` it is given. `paired` is a control sharing the band.
fn layout_band_button(
    id: NodeId,
    action: &BarAction,
    (x, y, width, height): (i32, i32, i32, i32),
    paired: bool,
    metrics: &DisplayMetrics,
    layout: &mut Layout,
) {
    let inset = if legacy_typography() {
        16
    } else {
        metrics.tenth_mm(BUTTON_HORIZONTAL_PADDING_TENTH_MM)
    };
    let side = height * 2 / 5;
    let gap = metrics.space(Space::Small);
    // Sharing the band, a mark takes its own room out of the word's, so a
    // half-width control never draws its word under its mark. Alone it has
    // the width for both, and the band is laid out exactly as it always was.
    let marked = if paired && action.glyph.is_some() {
        side + gap
    } else {
        0
    };
    let label_width = if legacy_typography() {
        width - 32 - marked
    } else {
        width
            .saturating_sub(inset.saturating_mul(2))
            .saturating_sub(marked)
            .min(metrics.readable_width())
    };
    let label = one_line(&action.label, max(1, label_width), FontSize::Body);
    layout.nodes.push(LayoutNode {
        id,
        rect: Rect {
            x,
            y,
            width,
            height,
        },
        kind: LayoutKind::Button(action.action, ControlState::Enabled, Emphasis::Normal),
        text_lines: vec![label.clone()],
    });
    // The mark sits beside the centred word rather than replacing it. A bar
    // this wide has room for both, and the band is often the only way off a
    // screen, so it is the last place to make somebody guess.
    if let Some(glyph) = action.glyph {
        let (text_width, _) = measure_text(&label, FontSize::Body);
        let text_left = x + (width - text_width) / 2;
        layout.nodes.push(LayoutNode {
            id,
            rect: Rect {
                x: text_left.saturating_sub(gap + side).max(x),
                y: y + (height - side) / 2,
                width: side,
                height: side,
            },
            kind: LayoutKind::InlineGlyph(glyph, false),
            text_lines: Vec::new(),
        });
    }
}

fn layout_nav_bar(
    nav_bar: &NavBar,
    metrics: &DisplayMetrics,
    position: Option<Rect>,
    layout: &mut Layout,
) {
    let visible = nav_bar.visible(metrics);
    if visible.len() < MIN_NAV_DESTINATIONS {
        return;
    }
    let compact = nav_bar.style == BarStyle::BrowserCompact;
    let height = if compact {
        metrics.top_bar_height()
    } else {
        metrics.nav_bar_height()
    };
    let top = metrics.height - height;
    layout.nodes.push(LayoutNode {
        id: nav_bar.id,
        rect: Rect {
            x: 0,
            y: top,
            width: metrics.width,
            height,
        },
        kind: LayoutKind::NavBar,
        text_lines: Vec::new(),
    });
    layout.nodes.push(LayoutNode {
        id: nav_bar.id,
        rect: Rect {
            x: 0,
            y: top,
            width: metrics.width,
            height: if compact {
                metrics.hairline()
            } else {
                metrics.rule_thickness()
            },
        },
        kind: LayoutKind::Divider,
        text_lines: Vec::new(),
    });

    // A browser's transport row takes equal slots and draws each one as its
    // mark. Words are measured elsewhere because a bar of verbs is read; this
    // one is recognised, and five labels do not fit at reading size.
    let widths = if let Some(band) = position {
        vec![band.x / 3; 5]
    } else if compact {
        let count = visible.len().max(1) as i32;
        let slot = metrics.width / count;
        (0..visible.len())
            .map(|index| {
                let x = slot * index as i32;
                if index + 1 == visible.len() {
                    metrics.width - x
                } else {
                    slot
                }
            })
            .collect()
    } else {
        nav_slot_widths(visible, metrics)
    };
    let mut x: i32 = 0;
    for (index, destination) in visible.iter().enumerate() {
        if let Some(band) = position.filter(|_| index == 3) {
            x += band.width;
        }
        let width = widths[index];
        // A short upright hairline between two verbs, so a row of words
        // reads as separate buttons rather than one caption. Inset top and
        // bottom so it divides the words without dividing the bar. Drawing
        // only: the verbs keep the slots they had.
        if index > 0 && nav_bar.style == BarStyle::Actions && !legacy_typography() {
            let inset = height / 4;
            let thickness = metrics.rule_thickness();
            layout.nodes.push(LayoutNode {
                id: nav_bar.id,
                rect: Rect {
                    x: x.saturating_sub(thickness / 2),
                    y: top + inset,
                    width: thickness,
                    height: height - inset * 2,
                },
                kind: LayoutKind::RowRule,
                text_lines: Vec::new(),
            });
        }
        layout.nodes.push(LayoutNode {
            id: nav_bar.id,
            rect: Rect {
                x,
                y: top,
                width,
                height,
            },
            kind: match nav_bar.style {
                BarStyle::Navigation if nav_bar.selected == Some(index) => {
                    LayoutKind::NavDestinationSelected(destination.action, destination.glyph)
                }
                BarStyle::Navigation => {
                    LayoutKind::NavDestination(destination.action, destination.glyph)
                }
                BarStyle::Actions => {
                    LayoutKind::ActionBarEntry(destination.action, destination.glyph)
                }
                BarStyle::BrowserCompact => LayoutKind::BarGlyph(
                    destination.action,
                    destination.glyph.unwrap_or(Glyph::More),
                ),
            },
            text_lines: vec![destination.label.clone()],
        });
        x = x.saturating_add(width);
    }
}

/// How wide each slot of the bar at the foot is.
///
/// Equal wherever every word fits its share with a margin each side. At the
/// largest text sizes a long word such as "Kobo reader" filled its quarter
/// and ran to the panel's edge, so a word that needs more takes it from the
/// slots whose words are short, and the rest stay equal. The last slot
/// absorbs the division remainder so the bar spans the panel exactly.
fn nav_slot_widths(visible: &[BarAction], metrics: &DisplayMetrics) -> Vec<i32> {
    let margin = metrics.space(Space::Small);
    let needed: Vec<i32> = visible
        .iter()
        .map(|entry| {
            measure_text(&entry.label, FontSize::Caption)
                .0
                .saturating_add(2 * margin)
        })
        .collect();
    shared_slot_widths(&needed, metrics.width)
}

fn shared_slot_widths(needed: &[i32], total: i32) -> Vec<i32> {
    let count = needed.len().max(1);
    let mut fixed = vec![false; count];
    let mut widths = vec![total / count as i32; count];
    // Each pass fixes the slots whose word is wider than the share left for
    // the others; at most one pass per slot.
    for _ in 0..count {
        let free = total
            - (0..count)
                .filter(|&i| fixed[i])
                .map(|i| widths[i])
                .sum::<i32>();
        let open = (0..count).filter(|&i| !fixed[i]).count() as i32;
        if open == 0 {
            break;
        }
        let share = free / open;
        let mut changed = false;
        for i in 0..count {
            if !fixed[i] && needed[i] > share {
                fixed[i] = true;
                widths[i] = needed[i];
                changed = true;
            }
        }
        if !changed {
            for i in 0..count {
                if !fixed[i] {
                    widths[i] = share;
                }
            }
            break;
        }
    }
    // Words that cannot all fit get equal slots, as they always had.
    if widths.iter().sum::<i32>() > total || widths.iter().any(|width| *width <= 0) {
        widths = vec![total / count as i32; count];
    }
    let drawn: i32 = widths.iter().sum();
    if let Some(last) = widths.last_mut() {
        *last += total - drawn;
    }
    widths
}

/// A run of characters inside a paragraph that goes somewhere.
///
/// A footnote marker, a cross-reference, an address: all of them are set into
/// the line exactly like the words around them, and before this the reader drew
/// them as text and nothing else. A book's own cross-references were decoration.
///
/// Byte offsets into the paragraph's own string, and half-open. Offsets rather
/// than a copy of the words because the same words often appear twice in a
/// paragraph and only one of them is the link, and because the layout has to
/// measure the run against what precedes it on its line to know where it is.
///
/// The whole run gets a tap target, which is what makes this workable on a
/// panel that cannot resolve a superscript: the words of a footnote marker are
/// a few millimetres wide even where the marker itself is not.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextLink {
    pub action: ActionId,
    /// Where the run starts, as a byte offset into the paragraph.
    pub start: usize,
    /// Where it ends, exclusive.
    pub end: usize,
}

/// The most links one paragraph may carry.
///
/// An annotated edition links every other sentence, and each link is a node in
/// the layout and a tap target in the hit test. Sixteen is far past any
/// paragraph anybody reads and well short of a paragraph that costs anything.
pub const MAX_TEXT_LINKS: usize = 16;
pub const MAX_RICH_TEXT_SPANS: usize = 256;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[allow(clippy::struct_excessive_bools)]
pub struct TextPresentation {
    /// Synthetic small capitals. The source stays intact for selection.
    pub small_caps: bool,
    /// A matching cut from the open publication, when available.
    pub book_font: Option<FontHandle>,
    pub strong: bool,
    pub emphasis: bool,
    pub underline: bool,
    pub superscript: bool,
    pub subscript: bool,
    /// A reader annotation behind this exact run, rendered as a light ink
    /// wash that remains distinct from selection focus in grayscale.
    pub highlighted: bool,
    /// The colour of that annotation's wash on a colour panel: `None` is the
    /// grey every highlight has always been, and a greyscale panel draws that
    /// grey whatever is named here. An accent rather than authored RGB, so a
    /// highlight can only ever be one of the washes checked to keep ink
    /// readable on them. Means nothing on a run that is not highlighted.
    pub tint: Option<Accent>,
    /// Set in the muted tone: words that stand in for something not yet
    /// there, such as the prompt in an empty field. Drawn the colour of a
    /// placeholder everywhere else in the interface, so "Type here" is not
    /// read as something already typed. Changes no width: the run is the
    /// same face at the same size.
    pub muted: bool,
    /// The ink this exact run is drawn in, as authored RGB: `None` keeps the
    /// face's own ink. Carried per run so a coloured word inside a heading
    /// keeps the heading's size and weight and changes only its ink, which is
    /// what makes a coloured title possible without a second heading type.
    /// Colour enters the frame only through [`Surface::blend_colour`], which
    /// keeps the grey plane at the blended result's luminance, so a coloured
    /// run is still readable on a panel with no colour at all.
    pub foreground: Option<[u8; 3]>,
    /// The wash behind this exact run, laid down before the glyphs: `None`
    /// leaves whatever is already on the page. Separate from
    /// [`Self::highlighted`] because a wash is an arbitrary authored colour
    /// rather than the reader's own annotation tone, and because a run may
    /// want both.
    pub background: Option<[u8; 3]>,
    /// Set in the fixed-advance face: source code, a column of figures, a
    /// command a reader is meant to type. Changes no size; the face's own
    /// advance decides the width, so this is a request for a face rather than
    /// a promise one exists.
    pub code: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RichTextSpan {
    pub start: usize,
    pub end: usize,
    pub presentation: TextPresentation,
}

/// A formula set into a sentence, drawn rather than written.
///
/// Mathematics does not survive being written out in a line: a fraction
/// stacks, an index sits above the letter it belongs to, and a square root
/// reaches over what it covers. None of that is expressible as a run of
/// characters, so the run is typeset into a picture elsewhere and this says
/// where it goes.
///
/// `start..end` is not a hole in the text. It is the best linear reading of
/// the formula the writer could manage, and it stays in the string: it is
/// what a search matches, what a selection copies, and what a reader gets
/// when the picture has not arrived or will not decode. The picture is laid
/// over it, not instead of it, which is why nothing outside layout and
/// drawing has to know that this list exists.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InlineFormula {
    pub start: usize,
    pub end: usize,
    pub handle: PictureHandle,
    /// The typeset picture's own size, in pixels, as handed over.
    pub source: (u32, u32),
}

/// How many formulas one paragraph may carry.
///
/// A dense page of mathematics runs to a few dozen; beyond that the extras
/// fall back to their written form, which reads poorly but reads.
pub const MAX_INLINE_FORMULAE: usize = 64;

/// How big a formula is drawn on the line it sits on.
///
/// At the size it was handed over, because the application scaled it against
/// the reading em when it decoded it, and that is what makes an `x` in a
/// formula the same size as an `x` in the sentence around it.
///
/// Keep inline fractions within their own line. Neighbouring lines can
/// also carry fractions, and sharing their space overprints both of them.
#[must_use]
fn inline_formula_size(formula: &InlineFormula, line_height: i32, face: Face) -> (i32, i32) {
    let width = i32::try_from(formula.source.0).unwrap_or(i32::MAX);
    let height = i32::try_from(formula.source.1).unwrap_or(i32::MAX);
    if width <= 0 || height <= 0 {
        return (0, 0);
    }
    let ceiling = if face == Face::Reading {
        line_height
    } else {
        line_height.saturating_mul(2)
    }
    .max(1);
    if height <= ceiling {
        return (width, height);
    }
    let narrowed = i64::from(width) * i64::from(ceiling) / i64::from(height);
    (i32::try_from(narrowed).unwrap_or(i32::MAX).max(1), ceiling)
}

/// The formula covering an offset, if one does.
fn formula_at(offset: usize, formulae: &[InlineFormula]) -> Option<&InlineFormula> {
    formulae
        .iter()
        .take(MAX_INLINE_FORMULAE)
        .find(|formula| formula.start <= offset && offset < formula.end)
}

/// How wide `text[from..to]` is once its formulas are drawn rather than read.
///
/// The written form of a formula and its typeset picture are rarely the same
/// width, so a paragraph carrying formulas cannot be measured as a string.
/// This walks the range, measuring the prose between formulas as prose and
/// each formula at the width it will actually be drawn.
fn measure_range_in(
    text: &str,
    from: usize,
    to: usize,
    size: FontSize,
    face: Face,
    formulae: &[InlineFormula],
    line_height: i32,
) -> i32 {
    if formulae.is_empty() {
        return measure_text_in(&text[from..to], size, face).0;
    }
    let mut total = 0i32;
    let mut cursor = from;
    while cursor < to {
        if let Some(formula) = formula_at(cursor, formulae) {
            // Only from its own start: a formula cut by a line break is
            // measured on the line that begins it, and the remainder of it
            // is not measured twice.
            if formula.start == cursor {
                total = total.saturating_add(inline_formula_size(formula, line_height, face).0);
            }
            cursor = formula.end.min(to).max(cursor + 1);
            continue;
        }
        let next = formulae
            .iter()
            .take(MAX_INLINE_FORMULAE)
            .map(|formula| formula.start)
            .filter(|start| *start > cursor)
            .min()
            .unwrap_or(to)
            .min(to);
        if text.is_char_boundary(cursor) && text.is_char_boundary(next) {
            total = total.saturating_add(measure_text_in(&text[cursor..next], size, face).0);
        }
        cursor = next.max(cursor + 1);
    }
    total
}

/// Stable document coordinates attached to publisher-styled reading text.
///
/// The UI layer deliberately treats `context` as opaque. A reading
/// application can use it as a block, resource, or document identifier while
/// the runtime adds the byte offsets resolved from the touched word.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextSelection {
    pub context: u64,
    pub offset: u32,
}

/// One word under a finger, expressed in the reading application's logical
/// coordinate system rather than in pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextHit {
    pub context: u64,
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ParagraphAlignment {
    #[default]
    Start,
    Center,
    End,
    Justify,
}

/// How a paragraph's lines are broken.
///
/// Every paragraph used to be filled a line at a time, and every paragraph
/// an application already draws still is, so no page it has measured moves.
/// A book asks for more where it sets prose: its lines chosen together, so a
/// long word late in a line does not leave the line before it gaping, and
/// in a language the runtime has patterns for, a long word broken with a
/// hyphen where that keeps the spacing even. Protocol 21.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Wrapping {
    #[default]
    LineByLine,
    WholeParagraph,
    Hyphenated(Hyphenation),
}

impl Wrapping {
    /// The language whose words may be broken, if any may.
    #[must_use]
    pub const fn language(self) -> Option<Hyphenation> {
        match self {
            Self::Hyphenated(language) => Some(language),
            Self::LineByLine | Self::WholeParagraph => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParagraphPresentation {
    /// Explicit paragraph direction. None uses the script of the text.
    pub right_to_left: Option<bool>,
    pub alignment: ParagraphAlignment,
    pub line_height_percent: u16,
    pub margin_before_em: u16,
    pub margin_after_em: u16,
    pub first_line_indent_em: i16,
    /// How far every line stands in from the start edge, in hundredths of an
    /// em: a quotation set off from the text, or a poem centred as a block
    /// with its lines still flush with one another. Protocol 18.
    pub start_indent_em: u16,
    /// How many lines the paragraph's first letter is set down into, as a
    /// printed chapter or poem opens: none below two, at most four. The
    /// letter's top is level with the capitals of the first line and its foot
    /// sits on the last of them; those lines are set beside it. Protocol 18,
    /// and only where the typesetter can draw at that size (see
    /// [`Typesetter::cap_height`]); elsewhere the paragraph opens as usual.
    pub initial_lines: u8,
    /// Set the whole paragraph in the fixed-advance face, for prose that is
    /// really a listing: a code block, a table of figures, an aligned
    /// quotation. A paragraph-level request so an author setting a block of
    /// code does not have to mark every run; a run marked
    /// [`TextPresentation::code`] inside a plain paragraph still sets that run
    /// alone.
    pub monospaced: bool,
    /// How the lines are broken. See [`Wrapping`].
    pub wrapping: Wrapping,
    /// The paragraph runs onto the next page, so its last visible line
    /// can still be justified. Protocol 21.
    pub continues: bool,
}

impl ParagraphPresentation {
    /// A paragraph as prose sets one: start aligned, the face's own leading,
    /// no margins, no indent and no initial. A constant so that a constant
    /// can be written as this plus what it changes, which `Default` cannot
    /// give it.
    pub const PLAIN: Self = Self {
        right_to_left: None,
        alignment: ParagraphAlignment::Start,
        line_height_percent: 100,
        margin_before_em: 0,
        margin_after_em: 0,
        first_line_indent_em: 0,
        start_indent_em: 0,
        initial_lines: 0,
        monospaced: false,
        wrapping: Wrapping::LineByLine,
        continues: false,
    };
}

impl Default for ParagraphPresentation {
    fn default() -> Self {
        Self::PLAIN
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Node {
    Heading {
        id: NodeId,
        text: String,
        /// How deep in the document's hierarchy this heading sits, counting
        /// from one.
        ///
        /// A screen's own heading is always the first level and does not set
        /// this. A book carries real hierarchy, and drawing every level of it
        /// as display type gave a page of a paper four titles and no
        /// hierarchy at all: the section heading over a paragraph was set
        /// larger than the paper's own name. Levels below the first are set
        /// at [`FontSize::Title`], which is bold enough to lead the prose
        /// under it without competing with the title above it.
        level: u8,
    },
    Text {
        id: NodeId,
        text: String,
        /// Runs of this paragraph that go somewhere when they are touched.
        ///
        /// Empty for almost every paragraph in the system, which is why this
        /// is a list on the node rather than a node of its own: a link is a
        /// property of a few characters inside prose, and a paragraph that had
        /// to be split into three nodes to carry one would wrap, measure and
        /// paginate as three separate paragraphs.
        links: Vec<TextLink>,
    },
    /// EPUB prose retaining bounded inline emphasis and paragraph styling.
    RichText {
        id: NodeId,
        text: String,
        spans: Vec<RichTextSpan>,
        links: Vec<TextLink>,
        presentation: ParagraphPresentation,
        selection: Option<TextSelection>,
        /// Runs of this paragraph that are typeset pictures rather than words.
        ///
        /// Empty for all prose, which is why this is a list on the node in
        /// the same way links are: a formula is a property of a few
        /// characters inside a sentence, and a paragraph split into three
        /// nodes to carry one would wrap and paginate as three paragraphs.
        formulae: Vec<InlineFormula>,
    },
    /// A line about the content rather than the content: a date, an author, a
    /// size, a count, a status.
    ///
    /// Every screen in the platform set all of its prose at one size in one
    /// tone, so a heading was followed by an undifferentiated column in which
    /// "Downloading" and the third paragraph of a novel carried identical
    /// weight. The stock reader never does this: metadata is smaller and
    /// lighter than what it describes, which is what lets a list be read by
    /// scanning the titles alone. This is a separate node rather than a role on
    /// [`Self::Text`] because it is never prose: it is not paginated, not set
    /// in the reading face, and never wraps to more than a line or two.
    Secondary {
        id: NodeId,
        text: String,
    },
    /// A labelled break in the flow: the name of the group that follows it.
    ///
    /// Every application was hand-building this out of a divider, a spacer and
    /// a line of prose, and getting a slightly different answer each time: the
    /// component gallery alone stacked twelve spacers, which is what a missing
    /// primitive looks like from the outside. Using [`Self::Heading`] instead
    /// is worse, because a heading is display type belonging to the *screen*,
    /// so a screen with four of them has four titles and no hierarchy at all.
    ///
    /// The title is set at caption weight in the muted tone with a hairline
    /// running to the right margin, which is quiet enough that the screen's own
    /// heading still wins. Nothing here transforms the words: setting a section
    /// in capitals is a house style that breaks on scripts with no case and
    /// turns a Turkish dotted i into the wrong letter, so the application
    /// supplies the capitals it wants.
    ///
    /// A section is bound to whatever follows it during pagination. A header
    /// stranded at the foot of a page with its content overleaf is the single
    /// most common way a paginated layout reads as broken.
    Section {
        id: NodeId,
        title: String,
        /// A count or a total, set against the right margin. The hairline is
        /// measured to stop short of it rather than run underneath it.
        value: Option<String>,
        /// An optional caption-sized destination at the trailing edge.
        link: Option<BarAction>,
    },
    /// A paragraph set in from the left, with a rule marking what it answers.
    ///
    /// Threaded discussion is not a niche: replies, quoted mail, nested
    /// comments and annotated diffs are all the same shape, and every one of
    /// them was previously reduced to drawing arrows in the text because no
    /// node could express depth. Depth is a small number rather than a
    /// measurement, so an application still cannot choose pixels, and it is
    /// capped at [`MAX_QUOTE_DEPTH`] because an indent that keeps growing
    /// leaves a nine-deep reply one word wide on a panel this narrow.
    Quote {
        id: NodeId,
        /// How many levels in. Clamped on construction.
        depth: u8,
        /// Whether this paragraph is what was said, or who said it.
        role: QuoteRole,
        text: String,
        /// Set on a byline to make it a handle for showing and hiding the
        /// replies underneath it. Ignored on a body: a paragraph is not a
        /// thing that can be folded away, only the comment it belongs to is.
        fold: Option<Fold>,
    },
    Button {
        id: NodeId,
        action: ActionId,
        label: String,
        state: ControlState,
        /// Whether this is the one thing the screen is for. See [`Emphasis`].
        emphasis: Emphasis,
    },
    Card {
        id: NodeId,
        children: Vec<Node>,
    },
    /// A bordered line showing what has been typed into it.
    ///
    /// Tapping it yields the action and the application routes to its own
    /// keyboard screen; the field does not summon a keyboard itself, because
    /// the runtime does not own one. What it does own is the ability to show
    /// the current contents, which is the part no existing node could do: a
    /// search entry point had to be a full-width button or a nav-bar slot, and
    /// neither can display the query it would be editing.
    Field {
        id: NodeId,
        action: ActionId,
        /// What has been typed. Empty falls back to `placeholder`, muted.
        value: String,
        placeholder: String,
        /// The cross that empties it. Absent when there is nothing to empty.
        clear: Option<ActionId>,
        /// What the field is for, set on one line above it.
        ///
        /// On the field rather than in a heading beside it, because every
        /// application laid that heading out differently and none of them
        /// could say which field it named once two were stacked.
        label: Option<String>,
        /// How to fill it in, set below it in the muted tone.
        hint: Option<String>,
        /// Why what was typed was refused. Drawn in the hint's place rather
        /// than under it, so a field that fails does not push everything
        /// below it down the panel.
        error: Option<String>,
        kind: FieldKind,
    },
    /// A wrapping run of short tappable labels: facets, subjects, filters.
    ///
    /// Distinct from [`Self::Choice`], which is capped at
    /// [`MAX_CHOICE_OPTIONS`] and is a full-width vertical question. A subject
    /// cloud is neither vertical nor a question, and zero or many of it may be
    /// on at once. The renderer owns the wrapping and the truncation; the
    /// application supplies no geometry.
    Chips {
        id: NodeId,
        /// Entries past [`MAX_CHIPS`] are dropped and reported.
        chips: Vec<Chip>,
    },
    /// Up to [`MAX_TABS`] peer views of one destination.
    ///
    /// A nav bar is pinned to the bottom and models *destinations*. Discover,
    /// Popular and Subjects are filters on one destination rather than three
    /// destinations, and until this existed there was no way to say so — so
    /// applications said it with a nav bar and the reader was told they had
    /// left the screen they were on.
    Tabs {
        id: NodeId,
        tabs: Vec<Chip>,
        /// Exactly one is always current. Out of range is clamped to the first
        /// rather than refused, for the reason [`NavBar`] gives.
        selected: usize,
    },
    /// A set of facts about the thing on the screen: labels and their values.
    ///
    /// The shape every detail screen needs and none could express. Given only
    /// [`Self::Secondary`], an application with a dozen facts to show stacks a
    /// dozen grey paragraphs, which is why the catalogue's book page held the
    /// whole of a Gutendex record in memory and displayed none of it.
    ///
    /// Not a [`Self::Band`] per row, because the labels share one column width
    /// measured across every row at once, and separate bands would each
    /// measure their own and step raggedly down the panel. That shared
    /// measurement is the entire difference between a definition list and two
    /// columns of text.
    Facts {
        id: NodeId,
        /// Label and value. Entries past [`MAX_FACTS`] are dropped rather than
        /// set, and reported by [`Screen::validate`].
        entries: Vec<(String, String)>,
    },
    /// Two or three blocks placed beside each other rather than stacked.
    ///
    /// The layout engine is otherwise a pure downward flow: every node takes
    /// the full width and the next one starts underneath it. That is right for
    /// reading and wrong for the handful of things that are only legible side
    /// by side -- a cover beside its title and author, a label beside its
    /// value, a name beside its count. Without this each of those had to
    /// become a bespoke node with its own hand-written "measure the right hand
    /// thing, then clamp the left against what is left" arithmetic, and that
    /// arithmetic was being written a fourth time before this existed.
    ///
    /// Deliberately not a flexbox. Slots are capped at [`MAX_BAND_SLOTS`],
    /// widths are a token rather than a number, alignment is a token rather
    /// than a number, and there is no nesting budget beyond the one the layout
    /// engine already enforces. An application still cannot express a bad
    /// arrangement: when the slots cannot each keep
    /// [`MIN_BAND_SLOT_TENTH_MM`], the band stacks itself and says nothing
    /// about it, because a stacked column is always readable and a four
    /// character column never is.
    Band {
        id: NodeId,
        align: BandAlign,
        slots: Vec<BandSlot>,
    },
    Divider {
        id: NodeId,
    },
    Spacer {
        id: NodeId,
        space: Space,
    },
    /// Every node after this one is pushed to the foot of the content area.
    ///
    /// The keyboard is why. It is the tallest thing any screen draws and it
    /// belongs under the thumbs, but it is placed in flow like everything
    /// else, so a compose screen with two lines above it put a keyboard in the
    /// middle of the panel with five hundred pixels of paper below it. Both
    /// phone platforms anchor it, and so does the stock reader.
    ///
    /// It fills rather than centres, so a screen that is already full is
    /// unchanged: the nodes after it never move up, only down.
    Flex {
        id: NodeId,
    },
    Progress {
        id: NodeId,
        /// Percentage complete. Clamped on construction so a screen can never
        /// describe a bar that is more than full.
        value: Percent,
    },
    PagedList {
        id: NodeId,
        page: u16,
        items: Vec<String>,
    },
    /// A vertical list of tappable entries, each explaining itself.
    ///
    /// This is the right shape whenever entries need describing rather than
    /// just naming: a square tile forces a one-word label and wastes most of
    /// its area, while a row gives a sentence for the price of one line.
    /// A grid of equally sized, individually tappable cells.
    ///
    /// This is the general one. A tile grid is opinionated (it picks its own
    /// column count for readability and expects an icon and a word) and that
    /// is right for a launcher and wrong for everything else. A board, a
    /// keyboard, a calculator and a colour picker are all the same shape, and
    /// none of them should need a new primitive in the protocol. So the caller
    /// chooses the columns, and whether cells are square or a single row high.
    /// A bounded board viewport with explicit marks and aligned clue gutters.
    PencilBoard {
        id: NodeId,
        board: PencilBoard,
    },
    Board {
        id: NodeId,
        surface: BoardSurface,
    },
    Grid {
        id: NodeId,
        columns: u8,
        square: bool,
        cells: Vec<Cell>,
    },
    Rows {
        id: NodeId,
        rows: Vec<Row>,
    },
    /// A table, drawn as columns that line up.
    ///
    /// The one arrangement in the reader that cannot be expressed as a
    /// downward flow of full-width blocks. A table's meaning is entirely in
    /// which value sits under which heading, and a table read out as prose --
    /// which is what flattening its cells into a sentence amounts to -- keeps
    /// every word and loses all of it.
    ///
    /// Column widths are shared by every row and worked out from the widest
    /// cell in each column, then squeezed proportionally to fit the panel.
    /// When the columns cannot each keep [`MIN_TABLE_COLUMN_TENTH_MM`], the
    /// table stacks each row as its own short block instead, the way
    /// [`Node::Band`] does: a stacked row is always readable and a four
    /// character column never is.
    Table {
        id: NodeId,
        rows: Vec<TableRow>,
        /// What each column wants to be, measured across the whole table
        /// rather than across the rows sent here.
        ///
        /// A table taller than a page is split, and each part would otherwise
        /// be measured on its own and come out with different columns -- so a
        /// reader turning the page would watch the table move under them.
        /// Empty means "measure the rows given", which is what a caller with
        /// the whole table in hand can leave it as.
        weights: Vec<u16>,
    },
    /// A grid of large tappable tiles, the launcher's primary surface.
    TileGrid {
        id: NodeId,
        tiles: Vec<Tile>,
        shape: TileShape,
    },
    /// A passive indication of position in a paginated surface.
    PageRail {
        id: NodeId,
        page: u16,
        of: u16,
    },
    /// The tap-first question primitive.
    ///
    /// Typing on a device with no keyboard and a refresh measured in tens of
    /// milliseconds is markedly worse than tapping, so the shape of the node
    /// pushes authors toward offering answers rather than demanding prose.
    /// One quantity, its two directions, and where it stands in its range.
    ///
    /// The answer to a setting with an order to it: a type size, a brightness,
    /// a volume. A [`Node::Choice`] can express the same thing by naming every
    /// step, and for three steps that was defensible; past that it becomes a
    /// stack of full-width boxes taller than the page it is covering, and it
    /// still cannot say that "Large" is one notch above "Standard".
    ///
    /// The two controls carry pictures rather than words on purpose. Minus and
    /// plus are read the same in every language and at a glance in the dark,
    /// which is when a reader reaches for the light. What the value *is* stays
    /// written out beside them, because a stepper with no reading is the one
    /// thing worse than a list: it says which way to go and never says where
    /// you are.
    Stepper {
        id: NodeId,
        /// What is being adjusted, and its present value, already written for
        /// reading: "Type size 110%".
        label: String,
        /// The two ends, and whether either has anywhere left to go. A
        /// control at the end of its range is drawn muted rather than removed,
        /// so the row keeps its shape and the other end does not slide under
        /// the finger already reaching for it.
        less: BarAction,
        more: BarAction,
        less_state: ControlState,
        more_state: ControlState,
        /// How far along the range the value sits, drawn as a filled track
        /// under the row. `None` for a quantity with no meaningful extent.
        fill: Option<u8>,
    },
    Choice {
        id: NodeId,
        prompt: String,
        options: Vec<BarAction>,
        /// Which option is already the answer, if one is.
        ///
        /// Carried as state rather than drawn into a label, for the same
        /// reason a finished row in a [`Node::Rows`] list is: an application
        /// that marks its own choice with a character picks one the installed
        /// face may not have, and gets a missing-glyph box on the panel. The
        /// renderer marks it with an icon from the atlas instead.
        selected: Option<u8>,
        /// Optional escape hatch, shown last, for when none of the options fit.
        /// The keyboard is only summoned if this row is actually tapped.
        freeform: Option<Freeform>,
    },
    /// An attention strip. This is the supported alternative to flashing the
    /// frontlight, which is a photosensitivity hazard and a battery cost.
    Banner {
        id: NodeId,
        level: BannerLevel,
        text: String,
        /// The one thing to do about it: "Check again", "Retry", "Sign in
        /// again". Set on a line of its own under the words, against the
        /// trailing edge, so the words keep the banner's whole measure.
        action: Option<BarAction>,
    },
    /// A mark, a name and a sentence, centred in whatever room is left.
    ///
    /// The one node that centres, and the one node that takes the rest of the
    /// screen, because that is the whole shape it exists to draw: the moment
    /// between asking for something and it arriving. Everything else in this
    /// system flows from the top and is set ranged left, which is correct for
    /// reading and wrong for a screen with four words on it -- those land in
    /// the top corner and read as a page that failed to load.
    ///
    /// It is last in the flow by construction: it eats the remaining band, so
    /// anything after it has nowhere to go.
    Splash {
        id: NodeId,
        glyph: Option<Glyph>,
        title: String,
        summary: String,
    },
    /// A placeholder occupying the exact space real content will occupy.
    ///
    /// Static by construction. There is no spinner and no animation anywhere in
    /// this system, because every frame of an animation is a panel refresh.
    Skeleton {
        id: NodeId,
        lines: u8,
    },
    /// A picture the runtime is already holding, drawn as large as the space
    /// allows without changing its shape.
    ///
    /// The pixels are deliberately not here. A screen is re-sent on every
    /// change (that is what makes the model simple) and a book cover is eighty
    /// thousand bytes, so carrying them inline would put a cover on the wire
    /// for every tap. Instead the application hands the picture over once and
    /// refers to it afterwards by `handle`.
    ///
    /// The natural size travels with the reference so that layout stays a pure
    /// function of the screen. A renderer that had to look the picture up
    /// before it could measure anything would give a different answer
    /// depending on what the runtime happened to be holding, which is exactly
    /// the class of bug that makes a preview stop matching the panel.
    Picture {
        id: NodeId,
        handle: PictureHandle,
        /// The picture's own size, in pixels, as handed over.
        source: (u32, u32),
        /// The tallest this may be drawn, in tenths of a millimetre, so a
        /// portrait picture cannot take a whole panel on one device and a
        /// third of it on another.
        max_height_tenths_mm: u16,
        /// Whether to draw a rule around it.
        ///
        /// An illustration is a thing set into the page and wants an edge, so
        /// that a pale sky is not mistaken for the margin. A formula is not a
        /// picture of anything, it is a line of the text that happens to be
        /// drawn rather than written, and a box around it would be as odd as
        /// a box around a sentence.
        framed: bool,
        /// Whether the picture is the page rather than something on it.
        ///
        /// Measured against the panel instead of the text column, so it
        /// reaches the bezel on every side. The margins exist to keep prose
        /// off the edge of the glass; art that is the whole point of the
        /// screen only loses by them, and a plate with a four millimetre
        /// border reads as a photograph of a page rather than the page.
        bleed: bool,
        links: Vec<PictureLink>,
    },
    /// Work in flight, typically a network request.
    ///
    /// This is the supported answer to "show a spinner". A spinner redraws
    /// roughly ten times a second, and on this panel every redraw is a refresh,
    /// so a three second request would cost thirty refreshes and more power
    /// than the request itself. Instead the row states what is happening, in
    /// words, and stays put.
    ///
    /// Carrying cancel here rather than leaving it to the author is deliberate:
    /// a request with no way to abandon it is the most common way an
    /// application ends up feeling stuck on a slow connection.
    Activity {
        id: NodeId,
        label: String,
        /// Present only when the work has a genuine denominator. Progress is
        /// snapped to coarse steps, so a download cannot drive one refresh per
        /// percent.
        progress: Option<Percent>,
        cancel: Option<BarAction>,
        /// Bytes received, and the total when the server admitted one.
        ///
        /// Formatted here rather than by the application, which is the whole
        /// point of putting it on the node: six of the nine example apps
        /// hand-rolled a byte formatter and no two agreed on whether a
        /// kilobyte was 1000 or 1024. A total of `None` means the length was
        /// never announced, so the bar stays indeterminate and the reader is
        /// told what has arrived rather than a percentage nobody can compute.
        transferred: Option<(u64, Option<u64>)>,
        /// Why it stopped, and whether asking again is worth anything.
        ///
        /// A failed activity keeps whatever is around it on screen. Replacing
        /// the screen with an error is how the catalogue lost the book you
        /// were looking at because its cover failed to decode.
        failure: Option<TransferFailure>,
    },
    /// A grid of characters, drawn in the fixed-pitch face.
    ///
    /// This is the one node whose text is already laid out when it arrives.
    /// Everywhere else an application says what a thing *is* and the renderer
    /// decides how it looks, because that is what keeps a badly proportioned
    /// screen unexpressible. A character grid is different in kind: column
    /// alignment carries the meaning, so wrapping, truncating or re-flowing it
    /// would destroy the content rather than present it differently.
    ///
    /// The application is still not choosing a font or a colour. It supplies
    /// rows; the renderer owns the face, the size, the ink and the cursor.
    Terminal {
        id: NodeId,
        /// One string per row of the grid, longest first line at the top.
        /// Rows past [`MAX_TERMINAL_ROWS`] and characters past
        /// [`MAX_TERMINAL_COLUMNS`] are dropped rather than wrapped.
        rows: Vec<String>,
        /// Where the block cursor sits, when it is showing.
        cursor: Option<Caret>,
        /// What the grid is drawn on: paper, or a field the width of the
        /// panel. See [`TerminalLook`].
        look: TerminalLook,
        /// The runs of each row drawn in a style of their own: colour, bold,
        /// dim, underline, inverse. One list per row, in order; a row with
        /// none, or no list at all, is plain. The renderer still owns the
        /// face and the size, and turns the program's colours into ones the
        /// panel can show.
        styles: Vec<Vec<TerminalRun>>,
    },
    /// A setting that is either on or off, and says so with a switch.
    ///
    /// Settings used to write "On" or "Off" as a row's value, which tells the
    /// reader the state and nothing about the fact that tapping the row
    /// changes it. The whole row is the target, as a phone's settings rows
    /// are, and the tap is only reported: the application decides what on
    /// means and sends the screen back with the new state.
    ///
    /// Exactly one row high whatever it says. The label and the summary are
    /// one line each, so a long setting name is ellipsised rather than
    /// allowed to grow the row, and a list of toggles keeps one pitch.
    Toggle {
        id: NodeId,
        action: ActionId,
        label: String,
        /// What being on does, set under the label in the muted tone. Empty
        /// for a setting whose name already says it.
        summary: String,
        on: bool,
        /// A setting that cannot change right now is drawn muted and answers
        /// nothing, rather than disappearing and moving the rows under it.
        state: ControlState,
    },
    /// How many rows are ticked, and what can be done to all of them at once.
    ///
    /// Multi-select is row state plus this bar rather than a list in a
    /// select mode, so the rows stay ordinary rows and an application that
    /// only wants ticks never has to draw a bar. One bar high, with the
    /// count at the leading edge and up to [`MAX_SELECTION_ACTIONS`] verbs
    /// against the trailing one.
    SelectionBar {
        id: NodeId,
        count: u32,
        /// Entries past [`MAX_SELECTION_ACTIONS`] are dropped and reported.
        actions: Vec<BarAction>,
    },
    /// One answer from a list too long for [`Self::Choice`]: a time zone, a
    /// network, a category.
    ///
    /// Paged rather than scrolled, a page of rows at a time with a pager
    /// under them. How many rows a page holds depends only on the panel and
    /// the text size, never on the words, so an application can ask
    /// [`options_per_page`] which page its answer is on before it draws
    /// anything.
    Options {
        id: NodeId,
        /// The question, on one line above the rows.
        prompt: String,
        /// Entries past [`MAX_OPTIONS`] are dropped and reported.
        options: Vec<OptionRow>,
        /// Which option is already the answer, counted across the whole
        /// list rather than the page.
        selected: Option<u16>,
        /// Which page is showing, counting from zero. Past the last page is
        /// drawn as the last page.
        page: u16,
        /// What the pager's two chevrons send. Each is drawn only where there
        /// is a page on that side.
        previous: ActionId,
        next: ActionId,
    },
    /// Text a phone can read off the panel: an address to sign in at, a link
    /// to install from, an article to finish somewhere else.
    ///
    /// Drawn by the runtime as a QR code, so an application sends the text
    /// and never a picture of modules. Square and centred, as wide as the
    /// column up to [`CODE_SIDE_TENTH_MM`], with the caption set under it.
    Code {
        id: NodeId,
        /// At most [`MAX_CODE_BYTES`] bytes.
        payload: String,
        caption: String,
    },
    /// Where the reader is in a short sequence: "Step 2 of 4".
    ///
    /// One line. The application says which step and how many, and the
    /// runtime writes the words and draws a mark per step, so setup flows
    /// stop spelling their position out in prose of their own.
    Steps {
        id: NodeId,
        /// The step the reader is on, counting from zero.
        current: u8,
        /// How many there are, from one to [`MAX_STEPS`].
        total: u8,
        /// A name for each step, in order. Empty, or one per step.
        labels: Vec<String>,
    },
}

/// One answer in a [`Node::Options`] list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OptionRow {
    pub action: ActionId,
    pub label: String,
    /// A line under the label in the muted tone. When any option in a list
    /// has one, every row of that list leaves room for one, so the pages of
    /// a list all have the same pitch.
    pub summary: String,
}

impl OptionRow {
    #[must_use]
    pub fn new(action: ActionId, label: impl Into<String>, summary: impl Into<String>) -> Self {
        Self {
            action,
            label: label.into(),
            summary: summary.into(),
        }
    }
}

/// The most verbs a [`Node::SelectionBar`] draws. Three is what a bar the
/// width of a six inch panel can carry with the count beside them and every
/// label still a word rather than an ellipsis.
pub const MAX_SELECTION_ACTIONS: usize = 3;

/// The most answers one [`Node::Options`] list may carry. Enough for every
/// time zone a reader could be in, which is the longest list it was made for.
pub const MAX_OPTIONS: usize = 1024;

/// The most rows one page of a [`Node::Options`] list shows, however much room
/// the panel has. Past eight a page is a column to search rather than a
/// handful to choose from.
pub const MAX_OPTIONS_PER_PAGE: usize = 8;

/// The most steps a [`Node::Steps`] indicator counts. A sequence longer than
/// this is a document, not a setup flow.
pub const MAX_STEPS: usize = 8;

/// The most text a [`Node::Code`] may carry, in bytes.
///
/// The capacity of a version 10 QR code at the medium error correction level
/// in byte mode. Version 10 is 57 modules a side, 65 with the quiet zone, so
/// in the fifty millimetre square the runtime draws each module is nine
/// pixels on a 300 ppi panel (0.76 mm) and six on a 212 ppi one (0.72 mm).
/// Modules that size read at arm's length off a reflective panel whose
/// black is a dark grey and whose white is a light one, under a lamp, with a
/// little ghosting left from the last page. A longer payload needs a denser
/// version with modules nearer half a millimetre, which is where phone
/// cameras start to need a steady hand and good light. A sign-in address or
/// an install link fits with room to spare; a link carrying tracking
/// parameters should lose them first.
pub const MAX_CODE_BYTES: usize = 213;

/// The largest side a [`Node::Code`] is drawn at, in tenths of a millimetre.
///
/// Fifty millimetres, which is narrower than a portrait column on every
/// panel. It is the widest square that still fits a landscape screen with a
/// top bar, a bottom bar and a two line caption at the largest text size,
/// and a code is no easier to scan for being larger once its modules are
/// this size.
pub const CODE_SIDE_TENTH_MM: i32 = 500;

/// The position of a terminal's block cursor, in grid cells.
///
/// Cells rather than pixels, for the same reason the grid exists at all: the
/// runtime can then repaint exactly one cell when the cursor moves, which is a
/// refresh of about four square millimetres instead of the whole panel.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Caret {
    pub row: u16,
    pub column: u16,
}

impl Caret {
    #[must_use]
    pub const fn new(row: u16, column: u16) -> Self {
        Self { row, column }
    }
}

/// How a band's slots line up against each other across their shared height.
///
/// A token rather than a number, and only three of them, because the cases
/// worth naming are: metadata that starts level with the top of the picture it
/// describes, a value centred against a taller label, and a caption that sits
/// on the foot of what it captions.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum BandAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

/// How much of a band a slot asks for.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SlotWidth {
    /// As wide as the content measures, and no wider. A count, a label, a
    /// short verb.
    Natural,
    /// Whatever is left once the natural and fixed slots have been served.
    /// Two fills share the remainder evenly.
    #[default]
    Fill,
    /// A physical width in tenths of a millimetre, so a cover is the same size
    /// on every panel rather than the same number of pixels.
    Fixed(u16),
}

/// One column of a [`Node::Band`].
///
/// A column rather than a single node, because the thing beside a cover is
/// never one node: it is a title, an author and two facts, stacked. Inside a
/// slot the ordinary downward flow resumes, so a slot is the point at which
/// the engine goes back to being the engine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BandSlot {
    pub width: SlotWidth,
    pub nodes: Vec<Node>,
}

impl BandSlot {
    #[must_use]
    pub fn new(width: SlotWidth, nodes: Vec<Node>) -> Self {
        Self { width, nodes }
    }

    /// A slot that takes what the content measures.
    #[must_use]
    pub fn natural(nodes: Vec<Node>) -> Self {
        Self::new(SlotWidth::Natural, nodes)
    }

    /// A slot that takes what is left.
    #[must_use]
    pub fn fill(nodes: Vec<Node>) -> Self {
        Self::new(SlotWidth::Fill, nodes)
    }

    /// A slot at a physical width, in tenths of a millimetre.
    #[must_use]
    pub fn fixed(tenths_mm: u16, nodes: Vec<Node>) -> Self {
        Self::new(SlotWidth::Fixed(tenths_mm), nodes)
    }
}

/// A picture the runtime is holding on the application's behalf.
///
/// Handles are chosen by the application and are private to it, so two
/// applications may use the same number without colliding.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct PictureHandle(pub u32);
/// Limit the hit map independently of the size of the image.
pub const MAX_PICTURE_LINKS: usize = 128;

/// A tappable area in the original picture's pixel coordinates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PictureLink {
    pub action: ActionId,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl PictureLink {
    #[must_use]
    pub fn fits(&self, source: (u32, u32)) -> bool {
        self.width > 0
            && self.height > 0
            && self
                .x
                .checked_add(self.width)
                .is_some_and(|end| end <= source.0)
            && self
                .y
                .checked_add(self.height)
                .is_some_and(|end| end <= source.1)
    }
}

/// An outline font the runtime is holding on an application's behalf.
///
/// Handles are application-local, exactly like [`PictureHandle`]s.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct FontHandle(pub u32);

/// A picture on a tile, together with the size it was handed over at.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TilePicture {
    pub handle: PictureHandle,
    pub source: (u32, u32),
}

impl TilePicture {
    #[must_use]
    pub const fn new(handle: PictureHandle, width: u32, height: u32) -> Self {
        Self {
            handle,
            source: (width, height),
        }
    }
}

/// The proportion of a tile's body.
///
/// This is a token rather than a number because a grid whose cells may be any
/// shape is a grid that can be made to look wrong. Square is the destination
/// shape; portrait is the shape of a book, a poster or a cover, and exists so
/// that a shelf of covers reads as a shelf.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TileShape {
    #[default]
    Square,
    Portrait,
    /// A compact landscape featured tile for a focused dashboard band.
    Card,
}

impl TileShape {
    /// The body's height as a fraction of its width, in eighths.
    #[must_use]
    pub const fn eighths(self) -> i32 {
        match self {
            Self::Square => 8,
            Self::Portrait => 12,
            Self::Card => 6,
        }
    }

    const fn row_gap(self) -> Space {
        match self {
            Self::Portrait => Space::Small,
            _ => Space::Tight,
        }
    }

    /// The narrowest a cell of this shape may be, in tenths of a millimetre.
    ///
    /// A physical measurement rather than a pixel count, for the same reason
    /// every other size here is: 25 millimetres is a comfortable icon on any
    /// panel, and 25 pixels is a different thing on each one.
    ///
    /// Portrait was 40 millimetres, which on a six inch panel is two columns,
    /// and two columns leave room for only one complete row under
    /// the bars. A 23 mm minimum fits three covers on a Clara and four
    /// on a Libra, including the larger effective interface scale.
    #[must_use]
    pub const fn minimum_cell_tenth_mm(self) -> i32 {
        match self {
            Self::Square => 250,
            Self::Portrait => 230,
            Self::Card => 280,
        }
    }
}

/// One tile in a [`Node::TileGrid`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tile {
    pub action: ActionId,
    /// Optional secondary action reached by holding the tile. Applications
    /// must expose the same action through a visible control as well.
    pub menu: Option<ActionId>,
    pub label: String,
    pub glyph: Glyph,
    /// Drawn instead of the glyph when the runtime is holding it. The glyph
    /// stays because a cover that has not arrived yet, or that failed to
    /// decode, must still leave a usable tile rather than a hole.
    pub picture: Option<TilePicture>,
    /// What has happened to the thing the tile stands for.
    pub state: TileState,
    /// A count, or a word of at most [`TILE_BADGE_LIMIT`] characters, set in
    /// the tile's leading corner or beside its icon. Empty means no badge.
    pub badge: String,
    /// A second line under the name: an author, an owner, a size. Empty means
    /// no second line, and a grid in which no tile has one is set at the same
    /// height it was before.
    pub subtitle: String,
    /// A short live reading at the tile's trailing edge. Empty means absent.
    pub value: String,
}

/// What has become of the thing a tile stands for.
///
/// This exists because applications kept writing it into the label instead.
/// Gutenbird set `format!("{title} (kept)")`, which is a sentence in a name's
/// place: it lengthens the label until it ellipsises, it cannot be translated,
/// it cannot be drawn differently, and it means the tile's own text is no
/// longer the thing's own text. A state is a fact about the tile, so the tile
/// carries it and the renderer decides how it looks.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TileState {
    /// Nothing to say. The tile is its mark and its name.
    #[default]
    Normal,
    /// The device already has it. A tick in the trailing corner.
    Held,
    /// Known, listed, and not obtainable at the moment. Marked with a cross
    /// and, unlike the other three, not tappable: a destination that cannot be
    /// reached must not answer a tap, or the application is obliged to explain
    /// the refusal on a screen the reader did not ask for.
    Unavailable,
    /// Something is happening to it right now. An ink dot in the trailing
    /// corner. Still tappable, because a tap during a download is how a reader
    /// asks what the download is doing.
    Busy,
}

impl TileState {
    /// The mark drawn in the tile's trailing corner, if any.
    #[must_use]
    pub const fn glyph(self) -> Option<Glyph> {
        match self {
            Self::Normal => None,
            Self::Held => Some(Glyph::Check),
            Self::Unavailable => Some(Glyph::Close),
            Self::Busy => Some(Glyph::Clock),
        }
    }

    /// Whether a tile in this state answers a tap.
    #[must_use]
    pub const fn is_tappable(self) -> bool {
        !matches!(self, Self::Unavailable)
    }
}

/// The most characters a tile badge is allowed. Past this it is a label, and a
/// label belongs on the label line where it can be wrapped and measured.
pub const TILE_BADGE_LIMIT: usize = 4;

impl Tile {
    #[must_use]
    pub fn new(action: ActionId, label: impl Into<String>, glyph: Glyph) -> Self {
        Self {
            action,
            menu: None,
            label: label.into(),
            glyph,
            picture: None,
            state: TileState::Normal,
            badge: String::new(),
            subtitle: String::new(),
            value: String::new(),
        }
    }

    #[must_use]
    pub fn with_picture(mut self, picture: TilePicture) -> Self {
        self.picture = Some(picture);
        self
    }

    #[must_use]
    pub fn with_state(mut self, state: TileState) -> Self {
        self.state = state;
        self
    }

    #[must_use]
    pub fn with_badge(mut self, badge: impl Into<String>) -> Self {
        self.badge = badge.into();
        self
    }

    #[must_use]
    pub fn with_subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    /// Alias for [`Self::with_subtitle`] for caption-style tile copy.
    #[must_use]
    pub fn with_caption(self, caption: impl Into<String>) -> Self {
        self.with_subtitle(caption)
    }

    #[must_use]
    pub fn with_value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }

    #[must_use]
    pub const fn with_menu(mut self, action: ActionId) -> Self {
        self.menu = Some(action);
        self
    }
}

/// One square of a [`Node::Grid`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Cell {
    pub action: ActionId,
    pub label: String,
    /// Drawn above the label, centred, when the action has a picture everyone
    /// already knows. Optional because most cells do not: a glyph invented for
    /// a verb nobody draws is worse than the verb written out.
    pub glyph: Option<Glyph>,
    /// Drawn inverted while this cell is the current board selection.
    pub selected: bool,
    /// Small crossword clue number in the upper-left corner (1–99).
    pub corner: Option<u8>,
    /// How strongly the square is marked, for a game whose tiles report
    /// three things at once. Plain unless the application says otherwise.
    pub tone: CellTone,
}

/// The three marks a word game prints on a tile, and on the key for the same
/// letter.
///
/// A printed word puzzle shows a letter in its right place as a solid black
/// square, a letter that is in the word elsewhere as a grey square with a
/// heavy rule round it, and a letter that is not in the word at all as a
/// faint letter on plain paper. Each is a different amount of ink, so the
/// three can be told apart at arm's length on sixteen greys without reading a
/// single letter, which brackets and crosses typed beside the letter could
/// not do.
///
/// Sent from protocol 17 in the byte that says whether a cell is selected. A
/// runtime that has no reading for a tone refuses the screen rather than
/// drawing every tile alike, so an application that uses one asks the Store
/// for the release that draws them.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum CellTone {
    /// Drawn as the cell always was.
    #[default]
    Plain,
    /// Solid ink with the label in paper: the letter is in its place.
    Solid,
    /// A mid-grey field inside a heavy rule: the letter is in the word, but
    /// somewhere else.
    Shaded,
    /// A faint label on paper: the letter has been tried and is not used.
    Faded,
    /// The letter kept, with a stroke of ink from the lower left corner to
    /// the upper right: a crossword's letter that was checked and is wrong.
    ///
    /// The way a solver marks a checked grid in pen, and the way a puzzle
    /// app draws it: the wrong letter stays readable under the stroke, so
    /// the reader sees what they wrote as well as that it is wrong, and the
    /// stroke runs clear of the clue number in the upper left. Only a
    /// crossword square draws it. Any other cell is drawn plain, because a
    /// word game's tile already says what its letter is with its ink.
    ///
    /// Sent from protocol 18, a release later than the other tones.
    Struck,
}

impl CellTone {
    /// The tone's number on the wire, from zero for plain.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Plain => 0,
            Self::Solid => 1,
            Self::Shaded => 2,
            Self::Faded => 3,
            Self::Struck => 4,
        }
    }

    /// The tone a wire number names, if any.
    #[must_use]
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Plain),
            1 => Some(Self::Solid),
            2 => Some(Self::Shaded),
            3 => Some(Self::Faded),
            4 => Some(Self::Struck),
            _ => None,
        }
    }

    /// Whether a word game's tile or key changes its ink for this tone. A
    /// struck letter belongs to a crossword square, and a tile given one is
    /// drawn as a plain square would be.
    const fn tints_tile(self) -> bool {
        matches!(self, Self::Solid | Self::Shaded | Self::Faded)
    }
}

impl Cell {
    #[must_use]
    pub fn new(action: ActionId, label: impl Into<String>) -> Self {
        Self {
            action,
            label: label.into(),
            glyph: None,
            selected: false,
            corner: None,
            tone: CellTone::Plain,
        }
    }

    /// Marks the cell with one of the word-game tones.
    #[must_use]
    pub const fn with_tone(mut self, tone: CellTone) -> Self {
        self.tone = tone;
        self
    }

    /// Gives this cell a picture to sit above its label.
    ///
    /// The label stays. A transport control drawn as a bare triangle is
    /// unambiguous to anyone who has used a tape recorder and silent to a
    /// screen reader, and "back thirty seconds" is a fact only the words can
    /// carry.
    #[must_use]
    pub const fn with_glyph(mut self, glyph: Glyph) -> Self {
        self.glyph = Some(glyph);
        self
    }

    #[must_use]
    pub const fn with_selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
}

/// One tappable label in a [`Node::Chips`] run or a [`Node::Tabs`] strip.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Chip {
    pub action: ActionId,
    pub label: String,
    /// Drawn inverted. Meaningless for a tab, which takes its selection from
    /// [`Node::Tabs::selected`] so that exactly one can ever be current.
    pub selected: bool,
}

impl Chip {
    #[must_use]
    pub fn new(action: ActionId, label: impl Into<String>) -> Self {
        Self {
            action,
            label: label.into(),
            selected: false,
        }
    }

    #[must_use]
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
}

/// The most chips one run will lay out. Past this it is a list, and a list is
/// [`Node::Rows`].
pub const MAX_CHIPS: usize = 16;

/// The most options a segmented control shows as one row. Past five a row of
/// equal segments is too narrow to read on the six inch panels, and the
/// choice belongs in a list with a tick.
pub const MAX_SEGMENTS: usize = 5;

/// The most tabs one strip will lay out.
///
/// Four, because they share the panel's width equally and a fifth on the Clara
/// leaves each one narrower than the two-word label most of them carry.
pub const MAX_TABS: usize = 4;

/// The most cells one grid will lay out.
///
/// Eighty-one is a complete Sudoku board. The protocol and layout node budgets
/// can carry the full board without clipping.
pub const MAX_CELLS: usize = 81;
/// The most columns a grid may ask for.
pub const MAX_COLUMNS: u8 = 12;

/// One row of a [`Node::Table`].
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TableRow {
    /// Whether this row names the columns rather than filling them. Drawn in
    /// the body face rather than a bolder one, and underlined by a rule,
    /// because on sixteen greys a rule separates more clearly than weight.
    pub header: bool,
    pub cells: Vec<String>,
    /// Per-cell rich runs, index-aligned with [`Self::cells`]: the runs for
    /// `cells[i]` are `spans[i]`. Empty, or shorter than `cells`, means those
    /// cells are drawn as plain text, which is what keeps every existing row
    /// rendering as it does today. A cell's runs may carry ink of their own,
    /// so a column can be coloured without a second table type.
    pub spans: Vec<Vec<RichTextSpan>>,
}

/// One entry in a [`Node::Rows`] list.
///
/// A title identifies, a summary explains and a glyph makes the row findable
/// without reading. The summary is optional because forcing authors to invent
/// one produces filler, and filler is worse than nothing on a small screen.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub action: ActionId,
    pub title: String,
    pub summary: String,
    pub lead: RowLead,
    pub state: RowState,
    /// A short value against the right edge: a score, a size, a date, a count.
    ///
    /// Carried rather than written into the title, for the reason every other
    /// state on this type is: a title that ends in its own score cannot be
    /// clamped without eating the score, and cannot be right aligned at all.
    /// The value is measured first and the title is clamped against what is
    /// left, never the other way round.
    pub trailing: Option<String>,
    /// A second thing this row can be asked to do, drawn as a vertical three
    /// dot mark against the right edge and hit-tested ahead of the row itself.
    ///
    /// A row has one obvious verb: open it. Everything else a reader might
    /// want to do to the thing a row names -- remove it, rename it, stop
    /// following it -- has nowhere to live on a panel with no long press worth
    /// relying on and no room for a second button. This is that place, and it
    /// is deliberately one action rather than a menu, because what opens is
    /// the application's business: a popover, a confirmation, another screen.
    pub menu: Option<ActionId>,
    /// A verb the row offers beside opening it: Install, Open, Update.
    ///
    /// Drawn as a text action against the trailing edge and hit
    /// tested ahead of the row, like the overflow mark. The label is one line
    /// and never wider than a third of the row, so a long verb is ellipsised
    /// rather than squeezing the title to nothing.
    pub button: Option<BarAction>,
    /// A count against the trailing edge: updates waiting, messages unread.
    ///
    /// The badge takes the width of "999+" whatever the count, so the title
    /// beside it is wrapped the same way when the count goes from nine to
    /// ten, and a list does not reflow because one more message arrived.
    pub badge: Option<u32>,
}

impl Row {
    // A globe action names a source already printed in the summary. Keep the
    // existing wire representation, with the label as a fallback for old readers.
    fn source_link(&self) -> Option<TextLink> {
        let button = self.button.as_ref()?;
        if button.glyph != Some(Glyph::Globe) || button.label.is_empty() {
            return None;
        }
        let start = self.summary.find(&button.label)?;
        Some(TextLink {
            action: button.action,
            start,
            end: start + button.label.len(),
        })
    }

    #[must_use]
    pub fn new(
        action: ActionId,
        title: impl Into<String>,
        summary: impl Into<String>,
        lead: impl Into<RowLead>,
    ) -> Self {
        Self {
            action,
            title: title.into(),
            summary: summary.into(),
            lead: lead.into(),
            state: RowState::Open,
            trailing: None,
            menu: None,
            button: None,
            badge: None,
        }
    }

    /// The same, with a short value set against the right edge.
    #[must_use]
    pub fn with_trailing(mut self, value: impl Into<String>) -> Self {
        self.trailing = Some(value.into());
        self
    }

    /// The same, with an overflow mark against the right edge naming `action`.
    ///
    /// The mark keeps a finger's width of the row to itself and the title
    /// wraps into what is left, on the same reasoning as a trailing value.
    #[must_use]
    pub fn with_menu(mut self, action: ActionId) -> Self {
        self.menu = Some(action);
        self
    }

    /// The same row, marked as finished.
    #[must_use]
    pub fn done(mut self, done: bool) -> Self {
        self.state = if done { RowState::Done } else { RowState::Open };
        self
    }

    /// The same row, ticked or not, with a box in its lead column.
    #[must_use]
    pub fn checked(mut self, checked: bool) -> Self {
        self.state = if checked {
            RowState::Checked
        } else {
            RowState::Unchecked
        };
        self
    }

    /// The same, with a small button against the trailing edge.
    #[must_use]
    pub fn with_button(mut self, action: ActionId, label: impl Into<String>) -> Self {
        self.button = Some(BarAction::new(action, label));
        self
    }

    /// The same, with a count against the trailing edge.
    #[must_use]
    pub const fn with_badge(mut self, count: u32) -> Self {
        self.badge = Some(count);
        self
    }
}

/// What stands at the head of a row.
///
/// An icon makes a row findable without reading it, which is why rows have one
/// at all. But a list where every entry carries the *same* icon has spent a
/// whole touch target's width on decoration: the Hacker News client drew a
/// newspaper beside all thirty stories, which told the eye nothing it did not
/// already know from the fact that it was looking at a list of stories.
///
/// The alternative is not a smaller icon, it is a different fact. Where the
/// entries are ordered, the position *is* the distinguishing information, so
/// the well holds a number instead, the same thing Hacker News itself puts
/// there. `From<Glyph>` exists so that the icon case, which is still the right
/// answer for a menu of unlike things, stays the shortest thing to write.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RowLead {
    Icon(Glyph),
    /// The row's position in an ordered list, drawn as digits.
    Number(u16),
    /// A cover, letterboxed into the lead square, with a glyph for when the
    /// handle has not arrived or has been evicted from the cache.
    ///
    /// Without this a list of books is either a grid with no room for
    /// metadata, or a list with the same generic book icon on every row --
    /// which SDK.md itself calls out as a whole touch target's width saying
    /// nothing.
    Picture(TilePicture, Glyph),
}

impl From<Glyph> for RowLead {
    fn from(glyph: Glyph) -> Self {
        Self::Icon(glyph)
    }
}

impl From<u16> for RowLead {
    fn from(number: u16) -> Self {
        Self::Number(number)
    }
}

/// Why a transfer stopped.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransferFailure {
    /// What went wrong, in the reader's terms rather than the protocol's.
    pub reason: String,
    /// Whether the same request would be worth making again. A retry offered
    /// for something that can never succeed is a control that teaches readers
    /// the controls do not work.
    pub resumable: bool,
}

/// Whether what a row names is still outstanding.
///
/// This is a state, not a style. An application says the thing is finished and
/// the renderer decides what finished looks like, which on this panel is muted
/// ink and a line through the title. A crossed-out line is the one case where
/// a line through text carries meaning rather than decoration, which is why it
/// exists here and nowhere else.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RowState {
    #[default]
    Open,
    Done,
    /// Ticked. A box drawn in the lead column takes the lead's place, so a
    /// row that can be ticked is exactly as tall and as wide as one that
    /// cannot, and turning select mode on moves nothing.
    Checked,
    /// Offered for ticking and not ticked: an empty box.
    Unchecked,
    /// A group some of whose members are ticked: a box with a bar across it.
    Mixed,
}

impl RowState {
    /// Whether this state draws a box rather than the row's lead.
    #[must_use]
    pub const fn is_check(self) -> bool {
        matches!(self, Self::Checked | Self::Unchecked | Self::Mixed)
    }
}

/// The free-text row that may follow a [`Node::Choice`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Freeform {
    pub action: ActionId,
    pub placeholder: String,
}

impl Freeform {
    #[must_use]
    pub fn new(action: ActionId, placeholder: impl Into<String>) -> Self {
        Self {
            action,
            placeholder: placeholder.into(),
        }
    }
}

/// What a [`Node::Field`] holds, and so which keys the runtime offers for it.
///
/// Carried on the field rather than chosen by the keyboard, because the field
/// is where the application knows what it is asking for. A secret is drawn as
/// dots so a token is never left on the panel for the next person to read, and
/// the runtime's text entry uses the same value to open on digits or on the
/// characters an address needs rather than on letters.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum FieldKind {
    #[default]
    Text,
    /// A password or token. Drawn masked and never echoed back in the clear.
    Secret,
    Number,
    /// A web or mail address, where a space is never wanted and `/`, `.` and
    /// `@` are.
    Address,
}

/// How loudly a [`Node::Banner`] speaks.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum BannerLevel {
    #[default]
    Info,
    /// Drawn inverted. On a panel with two usable tones, inversion is the
    /// loudest signal available, and it costs one small refresh.
    Attention,
    /// Something finished as the reader hoped: saved, signed in, sent.
    Success,
    /// Something failed and the reader has to act: a token refused, a
    /// download that stopped.
    Error,
}

/// The built-in icon set.
///
/// A closed enum rather than an image, for three reasons: an application cannot
/// ship a low-contrast icon that vanishes on a grayscale panel, icons stay
/// legible at every supported density because they are drawn from geometry
/// rather than scaled from a bitmap, and no decoding of untrusted image data
/// ever happens inside the runtime.
///
/// The artwork lives in [`vector`], in a 1000 unit box, and is rasterised at
/// whatever size the layout asks for.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Glyph {
    #[default]
    App,
    Book,
    Note,
    Clock,
    Settings,
    Folder,
    Chart,
    Search,
    Wifi,
    Battery,
    Reader,
    Power,
    /// Three by three with a nought and a cross: a board, a game, a grid.
    Grid,
    /// An empty ring: something outstanding.
    Circle,
    /// A ring with a tick in it: something finished.
    Check,
    /// A prompt: a chevron and a line waiting to be typed on.
    Terminal,
    /// A speech bubble: a conversation, or a thread of them.
    Chat,
    /// A folded newspaper: stories, a feed, a front page.
    News,
    /// A dot with two arcs radiating from it: the feed mark, as everyone
    /// already reads it.
    Rss,
    /// A disc with rays: the front light, drawn as brightness is drawn
    /// everywhere, including on the reader this replaces.
    Light,
    /// Two crossed strokes: shut this. Drawn by the frame on every modal, and
    /// available to an application that wants one of its own.
    Close,
    /// An arrow into a tray: fetch this, or the transfer that is fetching it.
    Download,
    /// A ribbon with a notch cut from its foot: kept, saved, come back to.
    Bookmark,
    /// The universal favorite mark.
    Heart,
    /// A funnel: narrow what is listed. Distinct from [`Self::Search`], which
    /// finds something not yet on screen; a filter subtracts from what is.
    Filter,
    /// A head and shoulders: an author, a submitter, an account.
    Person,
    /// A label with a hole punched in it: a subject, a category, a topic.
    Tag,
    /// A sphere with a meridian and a parallel: a language, a source, a domain.
    Globe,
    /// Two arrows chasing each other: fetch it again. Three applications drew
    /// this as the word "Reload" in a button before it existed.
    Refresh,
    /// Three dots in a row: whatever else this bar would have offered if it
    /// had more than [`MAX_BAR_ACTIONS`] places to offer it in.
    More,
    /// Bluetooth audio, drawn as headphones.
    ///
    /// Settings drew Bluetooth with the gear before this existed, which made
    /// the one row about headphones look like a link back to the screen it was
    /// already on. It was then the Bluetooth rune, which is the Bluetooth
    /// SIG's registered figure mark and reserved for qualified member
    /// products, so it is drawn as headphones instead. The variant keeps its
    /// name and wire number, so an application that asks for it is unchanged
    /// and simply draws headphones, which say what the radio is for on this
    /// reader anyway.
    Bluetooth,
    /// A key: a credential, a secret, a permission that has to be installed
    /// rather than granted. The permission state drew a head and shoulders
    /// before this existed, which read as an account problem when the usual
    /// cause is an API key nobody has put on the device yet.
    Key,
    /// A horseshoe magnet, poles down. The hall sensor behind the bezel has no
    /// natural picture, so this is the thing you hold against it rather than
    /// the thing that does the sensing.
    Magnet,
    /// A right-pointing triangle: start playing. Every transport control on
    /// every device made since the tape recorder draws this, which is why the
    /// audiobook player is the one place a picture beats a word.
    Play,
    /// Two upright bars: stop, but keep the place. Distinct from a square,
    /// which is stop and forget it, and which this platform has no use for.
    Pause,
    /// An arrow curling anticlockwise around the numeral 30: go back half a
    /// minute. The number is inside the glyph rather than in a label beside
    /// it, because these controls are drawn without words and an arrow on its
    /// own cannot say how far it goes.
    Rewind30,
    /// The same, curling clockwise: go forward half a minute.
    Forward30,
    /// A speaker cone with a minus: quieter.
    VolumeDown,
    /// A speaker cone with a plus: louder.
    VolumeUp,
    /// The same three dots stood on end: what else can be done to the one
    /// thing this row names. Distinct from [`Self::More`], which belongs to a
    /// bar and speaks for the whole screen.
    MoreVertical,
    /// A bin: remove this, and mean it. Feeds spelled the same verb out in a
    /// sentence before this existed, which made the one destructive thing in
    /// the menu the longest line in it.
    Trash,
    /// A chevron pointing back the way the reader came: the page before this
    /// one. The same mark the top bar's own Back is cut from, offered as a
    /// glyph so that a list which pages can say which way it goes without
    /// spending a bar on two words.
    Previous,
    /// The chevron the other way: the page after this one.
    Next,
    /// Add. The one verb on this device drawn often enough that the mark is
    /// read faster than the word, and the word for it differs by screen:
    /// "Add", "Add a feed", "New item".
    Plus,
    /// A band over two cups: listening rather than reading. The audiobook
    /// application wore [`Self::Download`] before this existed, which said
    /// "fetch something" about the one place on the device that plays sound.
    Headphones,
    /// Take away, and the other half of every stepper on the device.
    ///
    /// A single stroke carries no language at all, which is the whole reason
    /// to draw it: "Dimmer" and "Smaller" are words somebody has to read, and
    /// a reader adjusting the light in the dark is not reading anything.
    Minus,
    ChessWhiteKing,
    ChessWhiteQueen,
    ChessWhiteRook,
    ChessWhiteBishop,
    ChessWhiteKnight,
    ChessWhitePawn,
    ChessBlackKing,
    ChessBlackQueen,
    ChessBlackRook,
    ChessBlackBishop,
    ChessBlackKnight,
    ChessBlackPawn,
    /// A conventional solid playing disc for Reversi, draughts, and Morris.
    BlackDisc,
    /// A conventional outlined playing disc for Reversi, draughts, and Morris.
    WhiteDisc,
    /// A stacked solid draughts piece, immediately recognizable as a king.
    BlackDraughtsKing,
    /// A stacked outlined draughts piece, immediately recognizable as a king.
    WhiteDraughtsKing,
    /// A solid man on a conventional draughts board.
    BlackDraughtsMan,
    /// An outlined man on a conventional draughts board.
    WhiteDraughtsMan,
    /// An unoccupied point on a board: a small solid dot.
    ///
    /// Named for what it is rather than for the first game that wanted it.
    /// An intersection on a Nine Men's Morris board and an empty square on
    /// any other board are the same mark, and a glyph called
    /// `MorrisPoint` is one that nobody else reaches for.
    BoardPoint,
    /// A legal destination: a thin ring, large enough to read at arm's length.
    ///
    /// Every board game on this device has to say where a piece may go, and
    /// they were saying it with whatever dotted circle their typeface
    /// happened to carry. This is the mark the renderer draws.
    LegalPoint,
    /// Remove the character before the typing position.
    Backspace,
    /// Capitalize the next typed letter.
    Shift,
    /// Three points in a line joined by a rule: a mill.
    ///
    /// The one shape Nine Men's Morris is played for, and the only mark that
    /// says which game a shelf card opens. The card wore [`Self::BoardPoint`]
    /// before this existed, and a single dot the width of a full stop is not
    /// an emblem anyone reads at arm's length.
    Mill,
    // The marks below exist so that every application on the launcher can be
    // told from its neighbours by its picture as well as its name. Seven
    // games once shared one four-square grid and six readers one book, which
    // made a page of tiles look like a placeholder. They arrived with protocol
    // 18; an older frame carries the mark each application wore before.
    /// Nine cells with two of them blacked out: a crossword, whose answers run
    /// between the black squares.
    CrosswordGrid,
    /// Nine boxes with a nine in the middle one: a number puzzle played one
    /// figure to a cell.
    CellGrid,
    /// A letter with a tick beside it: a word guessed and checked letter by
    /// letter.
    LetterCheck,
    /// A nought and a cross: the two marks of noughts and crosses, without
    /// the board, which is a grid like every other puzzle's.
    NoughtsCrosses,
    /// Nine cells with four filled as a shape and the clues counted off above
    /// the columns: a nonogram.
    CluedGrid,
    /// A jigsaw piece: a logic puzzle, or a pack of them.
    Puzzle,
    /// A handheld remote with a pad and buttons: this reader controlling
    /// another machine.
    Remote,
    /// A die showing five: a game of chance, or one with dice in it.
    Dice,
    /// A board of four squares with a black piece and a white one: the old
    /// board games, whose pieces are discs whatever the board.
    BoardPieces,
    /// A question mark in a ring: a quiz, a round of questions.
    Question,
    /// Two crossed swords: tabletop combat and the reference books that go
    /// with it.
    Swords,
    /// A folded map: finding a way, which is most of what a text adventure
    /// asks of its player.
    Map,
    /// Books standing on a shelf: a library rather than one book.
    Books,
    /// A book with an arrow leaving it: books fetched for reading offline.
    BookDownload,
    /// Three layers in a pile: a stack of papers, a collection.
    Stack,
    /// A laboratory flask: a research paper, before or after review.
    Flask,
    /// A paperclip: an article clipped from the web to read properly later.
    Paperclip,
    /// Two cards fanned: a deck of flashcards.
    Cards,
    /// A ball of yarn: knitting and the patterns for it.
    Yarn,
    /// Two notes joined by a beam: music, or the scores it is read from.
    Music,
    /// A padlock: a vault, a private collection kept on another machine.
    Lock,
    /// A pair of quotation marks: words someone else wrote, such as a poem.
    Quote,
    /// A feather: birds, drawn by the one part of a bird that is a line.
    Feather,
    /// A pair of binoculars: looking for birds out of doors and noting them
    /// down.
    Binoculars,
    /// An envelope: a letter, sent or received.
    Mail,
    /// A calendar page with a tick: something done today, and on the days
    /// before.
    CalendarCheck,
    /// Three ticks beside three lines: a list of things to do.
    Checklist,
    /// A house with a door: home, and the things in it.
    House,
    /// A fork and a knife: cooking and the recipes for it.
    Cutlery,
    /// A page cut into panels of unequal size, one gutter at a slant: a comic.
    ComicPanels,
    /// An inbox tray: unread items gathered from somewhere else, waiting to
    /// be read and cleared.
    Inbox,
    /// A framed landscape: a photograph.
    Photo,
    /// A keyboard: typing into a machine somewhere else, told apart from the
    /// runtime's own Terminal, which keeps the framed prompt.
    Keyboard,
    /// The sun coming up over the horizon: a briefing to read in the morning.
    Sunrise,
    /// A bell: the runtime's notices, and the list that keeps them.
    Bell,
    /// A wide screen with a small upright one before it: what is on the
    /// computer, on the reader too.
    Screens,
}

impl Glyph {
    /// Every glyph in the set, in wire order.
    ///
    /// Exhaustive by construction and asserted to stay that way, because the
    /// hand-written list this replaces had drifted to nineteen entries while
    /// the set was twenty-one: `Light` and `Close` were authored, shipped, and
    /// covered by none of the tests that walk every glyph. A glyph nobody
    /// rasterises in a test is a blank space beside a label on the panel.
    pub const ALL: [Self; 105] = [
        Self::App,
        Self::Book,
        Self::Note,
        Self::Clock,
        Self::Settings,
        Self::Folder,
        Self::Chart,
        Self::Search,
        Self::Wifi,
        Self::Battery,
        Self::Reader,
        Self::Power,
        Self::Grid,
        Self::Circle,
        Self::Check,
        Self::Terminal,
        Self::Chat,
        Self::News,
        Self::Rss,
        Self::Light,
        Self::Close,
        Self::Download,
        Self::Bookmark,
        Self::Filter,
        Self::Person,
        Self::Tag,
        Self::Globe,
        Self::Refresh,
        Self::More,
        Self::Bluetooth,
        Self::Key,
        Self::Magnet,
        Self::Play,
        Self::Pause,
        Self::Rewind30,
        Self::Forward30,
        Self::VolumeDown,
        Self::VolumeUp,
        Self::MoreVertical,
        Self::Trash,
        Self::Previous,
        Self::Next,
        Self::Plus,
        Self::Headphones,
        Self::Minus,
        Self::ChessWhiteKing,
        Self::ChessWhiteQueen,
        Self::ChessWhiteRook,
        Self::ChessWhiteBishop,
        Self::ChessWhiteKnight,
        Self::ChessWhitePawn,
        Self::ChessBlackKing,
        Self::ChessBlackQueen,
        Self::ChessBlackRook,
        Self::ChessBlackBishop,
        Self::ChessBlackKnight,
        Self::ChessBlackPawn,
        Self::Heart,
        Self::BlackDisc,
        Self::WhiteDisc,
        Self::BlackDraughtsKing,
        Self::WhiteDraughtsKing,
        Self::BlackDraughtsMan,
        Self::WhiteDraughtsMan,
        Self::BoardPoint,
        Self::LegalPoint,
        Self::Backspace,
        Self::Shift,
        Self::Mill,
        Self::CrosswordGrid,
        Self::CellGrid,
        Self::LetterCheck,
        Self::NoughtsCrosses,
        Self::CluedGrid,
        Self::Puzzle,
        Self::Remote,
        Self::Dice,
        Self::BoardPieces,
        Self::Question,
        Self::Swords,
        Self::Map,
        Self::Books,
        Self::BookDownload,
        Self::Stack,
        Self::Flask,
        Self::Paperclip,
        Self::Cards,
        Self::Yarn,
        Self::Music,
        Self::Lock,
        Self::Quote,
        Self::Feather,
        Self::Binoculars,
        Self::Mail,
        Self::CalendarCheck,
        Self::Checklist,
        Self::House,
        Self::Cutlery,
        Self::ComicPanels,
        Self::Inbox,
        Self::Photo,
        Self::Keyboard,
        Self::Sunrise,
        Self::Bell,
        Self::Screens,
    ];
}

impl Node {
    #[must_use]
    pub const fn id(&self) -> NodeId {
        match self {
            Self::Heading { id, .. }
            | Self::Text { id, .. }
            | Self::RichText { id, .. }
            | Self::Secondary { id, .. }
            | Self::Section { id, .. }
            | Self::Quote { id, .. }
            | Self::Button { id, .. }
            | Self::Card { id, .. }
            | Self::Field { id, .. }
            | Self::Chips { id, .. }
            | Self::Tabs { id, .. }
            | Self::Band { id, .. }
            | Self::Facts { id, .. }
            | Self::Divider { id }
            | Self::Spacer { id, .. }
            | Self::Flex { id, .. }
            | Self::Progress { id, .. }
            | Self::Splash { id, .. }
            | Self::PagedList { id, .. }
            | Self::Grid { id, .. }
            | Self::Board { id, .. }
            | Self::PencilBoard { id, .. }
            | Self::Rows { id, .. }
            | Self::Table { id, .. }
            | Self::TileGrid { id, .. }
            | Self::PageRail { id, .. }
            | Self::Choice { id, .. }
            | Self::Stepper { id, .. }
            | Self::Banner { id, .. }
            | Self::Skeleton { id, .. }
            | Self::Picture { id, .. }
            | Self::Activity { id, .. }
            | Self::Terminal { id, .. }
            | Self::Toggle { id, .. }
            | Self::SelectionBar { id, .. }
            | Self::Options { id, .. }
            | Self::Code { id, .. }
            | Self::Steps { id, .. } => *id,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    #[must_use]
    pub const fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x
            && y >= self.y
            && x < self.x.saturating_add(self.width)
            && y < self.y.saturating_add(self.height)
    }

    #[must_use]
    pub const fn intersection(self, other: Self) -> Option<Self> {
        let left = max_i32(self.x, other.x);
        let top = max_i32(self.y, other.y);
        let right = min_i32(
            self.x.saturating_add(self.width),
            other.x.saturating_add(other.width),
        );
        let bottom = min_i32(
            self.y.saturating_add(self.height),
            other.y.saturating_add(other.height),
        );
        if right > left && bottom > top {
            Some(Self {
                x: left,
                y: top,
                width: right - left,
                height: bottom - top,
            })
        } else {
            None
        }
    }
}

/// A byte count in the units a reader uses.
///
/// Powers of two with the customary single-letter suffixes, and one decimal
/// place below ten so that a 4.2 MB book does not round to "4 MB" and sit
/// there looking stuck while a megabyte of it arrives. Formatted here because
/// six example applications each wrote their own and no two agreed.
#[must_use]
pub fn byte_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    // Integer throughout. A float here would have been shorter and would have
    // rendered a 16 GB card as "16.000000000000004 GB" on some rounding modes,
    // which is exactly the sort of detail an e-reader has no way to hide.
    let mut scale = 1u64;
    let mut unit = 0;
    while bytes / scale >= 1024 && unit + 1 < UNITS.len() {
        scale *= 1024;
        unit += 1;
    }
    if unit == 0 {
        return format!("{bytes} B");
    }
    let whole = bytes / scale;
    if whole < 10 {
        // Round to one decimal place, half-up.
        let tenths = (bytes % scale * 10 + scale / 2) / scale;
        let (whole, tenths) = if tenths >= 10 {
            (whole + 1, 0)
        } else {
            (whole, tenths)
        };
        format!("{whole}.{tenths} {}", UNITS[unit])
    } else {
        format!("{} {}", (bytes + scale / 2) / scale, UNITS[unit])
    }
}

const fn max_i32(a: i32, b: i32) -> i32 {
    if a > b {
        a
    } else {
        b
    }
}
const fn min_i32(a: i32, b: i32) -> i32 {
    if a < b {
        a
    } else {
        b
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LayoutKind {
    /// A byline that hides or shows what is underneath it. Carries the action
    /// to send and whether it is currently folded shut.
    QuoteFold(ActionId, bool),
    /// The card an overlay is drawn on.
    Overlay,
    /// The runtime's notice card, which acts as [`ActionId::NOTICE`].
    Notice,
    /// The mark leading a notice card.
    NoticeMark(Glyph),
    /// What happened, at the head of a notice card.
    NoticeHeading,
    /// What it happened to, under the heading.
    NoticeLine,
    /// The title inside an overlay.
    OverlayTitle,
    /// The cross that shuts a modal. Answers with [`ActionId::BACK`], which is
    /// what a miss on a popover already answers with, so an application that
    /// handles one handles both.
    OverlayClose,
    /// The triangle joining a popover to the control that opened it. The value
    /// is which way it points, which is decided by whether the popover ended
    /// up below its anchor or above it.
    OverlayCaret(Side),
    /// Everything an overlay is not covering.
    ///
    /// Emitted so a tap that misses a popover can be told apart from a tap on
    /// what is behind it. It draws nothing: the panel is not dimmed. `dismisses`
    /// says whether missing means "put it away" or means nothing at all.
    Scrim {
        dismisses: bool,
    },
    /// The strip above the top bar. Emitted only by the runtime.
    StatusBand,
    /// The time, at the leading edge of the band.
    StatusClock,
    /// One mark at the trailing edge of the band.
    StatusMark(StatusMark),
    /// A heading, carrying the level it sits at so it is drawn at the size it
    /// was measured at.
    Heading(u8),
    /// A heading with authored runs: a coloured title, most often. The level
    /// travels with the run so the heading is still set at the size it was
    /// measured at, and the run keeps its own ink.
    ColouredHeading(u8, TextPresentation),
    Text,
    RichText(TextPresentation),
    /// Extra pixels distributed across ordinary word spaces, never glyphs.
    JustifiedText(TextPresentation, i32),
    /// A paragraph's first letter set down into its opening lines, its
    /// capitals `cap` pixels tall and standing on a baseline `baseline`
    /// pixels below the top of the node. Relative, so a paragraph moved after
    /// layout, in a dialog or a band, takes its initial with it.
    Initial {
        cap: i32,
        baseline: i32,
    },
    /// A run inside a paragraph that goes somewhere.
    ///
    /// Drawn as an underline under words the paragraph node has already set,
    /// and hit-tested ahead of the page turn beneath it because it is pushed
    /// after the paragraph. One of these per line the run covers.
    InlineLink(ActionId),
    /// A link in a paragraph that is mostly links, such as a story whose
    /// every word can be tapped. Tapped exactly as a link is, and drawn as
    /// the words alone: a rule under every word turned the page into a
    /// ruled form and drowned the story.
    QuietLink(ActionId),
    /// A line of metadata: smaller than the body, and in the muted tone.
    Secondary,
    /// The name of a group, with a hairline to the right margin and an
    /// optional count against it. The value is carried in `text_lines` as the
    /// title followed by the count, so the drawing pass needs no tree.
    Section,
    /// A section's trailing link. It owns its caption-height tap target.
    SectionLink(ActionId),
    /// An indented paragraph. The values are the clamped depth and what the
    /// paragraph is for, so the renderer can draw the gutter rules and pick a
    /// size without consulting the tree.
    Quote(u8, QuoteRole),
    /// A quote with authored runs. The role travels with the run so the line
    /// keeps the size and face its role gives it. These are laid over the
    /// quote node, which keeps its depth rules and gives up its text.
    ColouredQuoteText(QuoteRole, TextPresentation),
    Button(ActionId, ControlState, Emphasis),
    /// A checker stack on a backgammon point. `from_top` pins its base to the
    /// matching board edge so a five-checker point reads as one familiar pile.
    /// A point's checkers: their colour, how many there are and whether they
    /// stack down from the top of the board. Five are drawn, and a point
    /// holding more carries its count on the fifth.
    BackgammonStack(Glyph, u8, bool),
    /// The frame and bar of a numbered backgammon board.
    BackgammonFrame,
    /// The outline of a sowing game's board.
    MancalaBoard,
    /// Whose store it is, under the board below the store.
    StoreLabel,
    /// The ink frame round a joined board whose squares draw their own
    /// inner rules, a reversi board's.
    RuledBoard,
    /// The thin ink frame round a chess or draughts board. It follows the
    /// squares rather than leading them, because a dark square on the edge
    /// fills to its own edge and would paint over a frame drawn first.
    CheckeredFrame,
    /// A point's number, printed above or below it on a numbered backgammon
    /// board. Solid is printed in a black box, shaded in an open box, faded
    /// in grey.
    PointNumber(CellTone),
    /// The enclosing field and central bar of a backgammon board.
    BackgammonBoard,
    Card,
    /// The extent of a horizontal group. Draws nothing itself: it exists so a
    /// repaint can dirty the whole group rather than each column.
    Band,
    /// A row's right-aligned value. Muted, and never part of the title.
    RowTrailing,
    /// A row's overflow mark: a finger-wide target against the right edge,
    /// hit-tested ahead of the row it sits in because it is pushed after it.
    RowMenu(ActionId),
    /// A text field's border and its tap target, and whether its value was
    /// refused, which a colour panel shows as a tinted field under the note
    /// that says why.
    Field(ActionId, bool),
    /// What is in the field, or its placeholder when it is empty. The bool is
    /// which, because the two are drawn in different tones and the drawing
    /// pass must not have to consult the tree to find out.
    FieldValue(bool),
    /// The cross that empties a field.
    FieldClear(ActionId),
    /// One chip. `selected` chips are drawn inverted, which on a panel with
    /// two usable tones is the only unambiguous way to say "on".
    Chip(ActionId, bool),
    /// One tab. `selected` takes ink and a doubled rule beneath it; the rest
    /// are muted with no rule.
    Tab(ActionId, bool),
    /// The hairline the whole tab strip sits on, so an unselected tab still
    /// reads as attached to the content below it.
    TabRule,
    /// "4 of 12", centred under the content. Muted: it answers a question the
    /// reader only asks occasionally and must not compete with the page.
    PagePosition,
    /// A narrow mark with a wider release target in the browser margin.
    BrowserScroll {
        fraction: u16,
        of: u16,
    },
    /// The rail's track and ink segment. It is deliberately not a control.
    PageRail {
        page: u16,
        of: u16,
    },
    /// The chevrons either side of the position, and the only visible sign a
    /// screen turns at all.
    ///
    /// The side-tap zones are how a Kobo has always turned a page, but nothing
    /// on the panel says so, and a paginated screen that shows only "1 of 6"
    /// asks the reader to guess. Drawn only in the direction a page exists, so
    /// the last page never offers to go forward into nothing.
    PagePrevious(ActionId),
    PageNext(ActionId),
    /// What a fact is called. Muted, and set in the shared left column.
    FactLabel,
    /// What the fact is. Ink, and wrapped in whatever the label column leaves.
    FactValue,
    Divider,
    /// The weaker hairline between two rows of a list.
    ///
    /// Separate from [`LayoutKind::Divider`] because it is drawn lighter and
    /// starts at the text margin rather than the screen margin, which is what
    /// stops a list reading as ruled notebook paper.
    RowRule,
    Spacer,
    Progress,
    PagedList,
    TopBar,
    TopBarTitle,
    /// The line that closes the top bar. A rule like any other on a grey
    /// panel and under a screen with no accent; on a colour panel a screen's
    /// accent is drawn here, heavier, rising into the bar from the rule's
    /// own foot.
    BarRule,
    /// Emitted only by the runtime, never by an application.
    Back,
    BarAction(ActionId),
    /// The same, drawn as a picture rather than as a word.
    BarGlyph(ActionId, Glyph),
    /// The mark on a splash: large, centred, and not a control.
    SplashGlyph(Glyph),
    /// A splash's name, set centred rather than ranged left.
    SplashTitle,
    /// A splash's sentence, set centred under its name.
    SplashText,
    NavBar,
    /// An entry in the bottom bar. The mark is optional and drawn above the
    /// word, never in place of it: a bar entry is often the only way off a
    /// screen.
    NavDestination(ActionId, Option<Glyph>),
    NavDestinationSelected(ActionId, Option<Glyph>),
    /// One verb in an action bar. Drawn in ink like a selected destination
    /// and never marked: drawn as an unselected destination instead, every
    /// working action in the bar was the grey of a tab one is not on, and
    /// Undo, Notes and Add comic all read as switched off.
    ActionBarEntry(ActionId, Option<Glyph>),
    Row(ActionId),
    Cell(ActionId, CellStyle, bool),
    /// A grid cell's label. Carries whether the cell is a board mark (an X,
    /// an O, a Sudoku digit) rather than a keyboard key: only a board mark
    /// grows to `FontSize::Heading` when it is one or two characters. A
    /// keyboard key is also short and square-ish once a row has enough
    /// columns for its cells to turn taller than they are wide, so the size
    /// this label draws at cannot be read off its own rectangle.
    CellLabel(bool),
    /// Left-aligned Deck caption, fitted before painting.
    PadLabel(bool, FontSize, TextScale),
    /// The label of a toned tile or key, set in the ink its tone asks for:
    /// paper on a solid square, ink on a shaded one, a faint grey on a faded
    /// one. Carries whether it is a board mark, as [`Self::CellLabel`] does.
    ToneLabel(CellTone, bool),
    /// Explicit board ink; selection is an outline independent of the mark.
    BoardMark(BoardMark, bool),
    /// A flag or a mine on a mine field, drawn rather than typed. Carries
    /// whether it sits on ink, where it is drawn in paper.
    FieldMark(FieldMark, bool),
    /// The count on an opened mine field square, in the interface face.
    FieldCount,
    BoardClue,
    /// The chip marking the selected square's row and column clues. Drawn
    /// behind the clue's numbers and sized to them, never to the gutter: the
    /// clue's tap target stays the full strip, but the highlight itself hugs
    /// the text it points at.
    BoardClueChip,
    PencilMark(PencilMarkKind, bool, bool, u8),
    PencilEdge(u8, bool),
    PencilNumber(bool),
    /// A pencilled candidate in its ninth of a square: set in the caption
    /// size whenever the digit's own shape fits its ninth, which its line
    /// height, with the room above and below a digit, never does. Measured
    /// that way it fell to a size a reader had to lean in for.
    PencilNote(bool),
    /// A digit the solver entered rather than one the puzzle gave: the same
    /// size, in grey, the way a pencilled answer sits beside a printed clue.
    PencilEntry(bool),
    /// An entered digit the solution disagrees with: set as
    /// [`Self::PencilEntry`] is, then struck through in ink over the grey,
    /// as a checked answer is marked in pen over pencil. Struck in paper in
    /// the selected square, where the digit is reversed out too.
    PencilWrong(bool),
    /// The three nested squares and four connectors behind a Morris board.
    MorrisBoard,
    /// A ring around a selected cell that draws no ground of its own.
    SelectionRing,
    /// The rule around a crossword grid. Its squares draw the lines they share
    /// with the neighbours above and to the left of them; this closes the two
    /// sides nothing else has drawn.
    CrosswordBoard,
    /// One cell of a table, drawn in the body face.
    TableCell,
    /// One cell of a table's heading row, drawn muted so the rule under it
    /// reads as the edge of the heading rather than an arbitrary line.
    TableHeaderCell,
    /// The rule under a table's heading row.
    TableRule,
    RowTitle,
    /// A title whose work is finished: muted and struck through.
    RowTitleDone,
    RowSummary,
    RowLead(RowLead),
    /// A tile's tap target: the whole cell, mark and name together. Carries a
    /// [`ControlState`] for the same reason a button does — an unavailable
    /// tile is still drawn, still occupies its place in the grid, and still
    /// must not answer a tap.
    Tile(ActionId, ControlState),
    /// The visible boundary of a Folio card tile. Separate from the tap target
    /// so hit testing continues to use the complete card rectangle.
    TileOutline(ControlState),
    TileLabel,
    /// A disabled card tile's title.
    TileLabelMuted,
    /// A tile's second line. Muted, one line, and only emitted when at least
    /// one tile in the grid asked for one.
    TileSubtitle,
    /// Caption aligned with the left edge of a portrait cover.
    CoverTitle,
    CoverByline,
    /// A right-aligned, tabular live reading in a tile.
    TileValue,
    /// The mark for a tile's state, set in a chip in the trailing corner. The
    /// chip is filled with paper first, because the corner it sits in may be a
    /// cover, and a tick drawn straight onto a dark cover is not there.
    TileState(TileState),
    /// A count or a word in the tile's leading corner, in the same chip.
    TileBadge,
    /// A count on a square app icon, reversed out of a solid disc.
    TileCount,
    TileGlyph(Glyph),
    /// A disabled card tile's icon.
    TileGlyphMuted(Glyph),
    /// A picture drawn inside another control's rect, carrying no action of
    /// its own: the mark above a grid cell's label, or the one beside a bottom
    /// action's word. Deliberately not a control, so hit testing and press
    /// inversion both belong to the thing underneath it. A glyph that was its
    /// own target would invert a square in the middle of a button.
    InlineGlyph(Glyph, bool),
    /// An inline mark drawn "on": filled rather than outlined. For a row of
    /// controls whose cell is selected, such as a bookmarked page, where the
    /// picture alone has to say which state the reader is in.
    HeldGlyph(Glyph),
    /// A picture, already placed. `rect` is where it goes; the renderer scales
    /// it to fit only if the application handed over something larger.
    Picture(PictureHandle),
    /// A picture with a rule drawn around it, which is what an illustration
    /// set into a page wants and what a formula does not.
    FramedPicture(PictureHandle),
    ChoicePrompt,
    /// A stepper's reading: what is being adjusted and where it stands. Set in
    /// the middle of the row, between the two controls, and not itself a
    /// target -- a stepper has two answers and neither of them is "the label".
    StepperValue,
    /// One end of a stepper. The glyph says which way it goes and the
    /// [`ControlState`] says whether there is anywhere left to go: a control at
    /// the end of its range is drawn muted and answers nothing, rather than
    /// disappearing and moving the other one under the reader's finger.
    StepperControl(ActionId, ControlState, Glyph),
    /// The track under a stepper, filled as far as the value has gone.
    StepperTrack(u8),
    ChoiceOption(ActionId, bool),
    ChoiceFreeform(ActionId),
    Banner(BannerLevel),
    /// A banner's words, from [`Typography::Fine`], with the level's mark
    /// ahead of them when the bool says the banner had room for it.
    BannerWords(BannerLevel, bool),
    Skeleton,
    ActivityLabel,
    ActivityProgress,
    /// What has arrived, and of how much when that is known. Muted caption.
    ActivityBytes,
    /// Why the transfer stopped. Muted rather than inverted: a failure that
    /// shouts is a failure that has taken the screen away from whatever the
    /// reader was actually doing.
    ActivityFailure,
    /// A grid of characters. `text_lines` holds one entry per row, already
    /// clipped to the grid.
    TerminalGrid,
    /// The field under a terminal not drawn on paper, the width of the panel
    /// and the height of its rows. Laid out just before the grid, so a repaint
    /// of any row clears to paper and puts the field back before its text.
    TerminalField(TerminalLook),
    /// One inverted cell. `text_lines` holds the single character underneath
    /// it, so the cursor can be repainted alone without the row it sits in.
    TerminalCursor,
    /// Cells of one row drawn in a style of their own. `text_lines` holds
    /// their characters. Laid out after the grid, which leaves those cells
    /// blank, so the run's field and letters are the only thing in them.
    TerminalRun(TerminalStyle),
    /// A toggle's tap target: the whole row. Draws nothing itself.
    Toggle(ActionId, ControlState),
    /// A toggle's name, muted when the setting cannot change.
    ToggleLabel(ControlState),
    /// The switch at a toggle's trailing edge: whether it is on, and whether
    /// it can change.
    ToggleSwitch(bool, ControlState),
    /// The box a row in a check state draws in its lead column, in place of
    /// the lead.
    RowCheck(RowState),
    /// A row's own button, hit-tested ahead of the row it sits in.
    RowButton(ActionId),
    /// A row's count, in a chip of fixed width.
    RowBadge,
    /// The name of a field, on the line above it.
    FieldLabel,
    /// The line under a field: the hint, or the error in its place. The bool
    /// says which, because an error is drawn in ink and a hint is not.
    FieldNote(bool),
    /// What is in a secret field, drawn as one dot per character rather than
    /// as the characters. Carries how many dots fit.
    FieldSecret(u16),
    /// A banner's one action, on its own line under the words.
    BannerAction(ActionId),
    /// The selection bar's band and its count, which `text_lines` carries.
    SelectionBar,
    /// One verb on the selection bar.
    SelectionAction(ActionId),
    /// One answer in an option list: the whole row, and the mark that says
    /// whether it is the answer already given.
    OptionRow(ActionId, bool),
    /// An option's name.
    OptionLabel,
    /// A code's square. `text_lines` holds the payload, which is encoded
    /// when it is drawn rather than when it is laid out, so a layout pass
    /// never pays for it.
    Code,
    /// The words under a code.
    CodeCaption,
    /// A step indicator: which step and how many, with the words in
    /// `text_lines`.
    Steps(u8, u8),
}

impl LayoutKind {
    /// The action this kind carries, for finding a control by name once it has
    /// been laid out.
    ///
    /// The one place a laid-out thing is mapped to the action it names.
    /// `Layout::hit_control` is written in terms of this rather than
    /// repeating the list, because it was repeated once and the copies drifted:
    /// a bar glyph was added to the hit test and not to here, so the front
    /// light popover could not find the control it hung from, quietly became a
    /// centred modal, and its scrim then ate the second tap that should have
    /// put it away.
    #[must_use]
    pub const fn acts_on(&self) -> Option<ActionId> {
        match *self {
            Self::Cell(_, CellStyle::CrosswordBlock, _) => None,
            Self::Button(action, ControlState::Enabled, _)
            | Self::BarAction(action)
            | Self::BarGlyph(action, _)
            | Self::NavDestination(action, ..)
            | Self::NavDestinationSelected(action, ..)
            | Self::ActionBarEntry(action, ..)
            | Self::Tile(action, ControlState::Enabled)
            | Self::Field(action, _)
            | Self::FieldClear(action)
            | Self::Chip(action, _)
            | Self::Tab(action, _)
            | Self::Row(action)
            | Self::RowMenu(action)
            | Self::Cell(action, ..)
            | Self::ChoiceOption(action, _)
            | Self::StepperControl(action, ControlState::Enabled, _)
            | Self::ChoiceFreeform(action)
            | Self::QuoteFold(action, _)
            | Self::PagePrevious(action)
            | Self::InlineLink(action)
            | Self::QuietLink(action)
            | Self::SectionLink(action)
            | Self::PageNext(action)
            | Self::Toggle(action, ControlState::Enabled)
            | Self::RowButton(action)
            | Self::BannerAction(action)
            | Self::SelectionAction(action)
            | Self::OptionRow(action, _) => Some(action),
            Self::Back | Self::OverlayClose => Some(ActionId::BACK),
            Self::Notice => Some(ActionId::NOTICE),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LayoutNode {
    pub id: NodeId,
    pub rect: Rect,
    pub kind: LayoutKind,
    pub text_lines: Vec<String>,
}

/// Actions for a completed two-finger gesture on the content area.
/// Keep equivalent controls available for single-touch readers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PinchActions {
    pub zoom_in: ActionId,
    pub zoom_out: ActionId,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Layout {
    /// In-book contents rows sit on the paper, inside the EPUB margins.
    pub book_margins: bool,
    /// The leading address field, when the browser placed it in the title slot.
    pub address_bar: Option<NodeId>,
    pub nodes: Vec<LayoutNode>,
    /// The screen's authored runs, by node id. Empty for a screen that
    /// carries none, which is every screen built before the map existed.
    pub runs: BTreeMap<NodeId, Vec<RichTextSpan>>,
    /// The band between the bars, where what the screen says is drawn.
    pub content: Rect,
    /// Where a tap that means nothing else turns the page: the content, and
    /// the margin under it down to the end of the panel when no bar is there.
    pub turning: Rect,
    /// Height consumed by flow nodes, including their internal spacing but
    /// excluding the final gap before the next node.
    pub flow_height: i32,
    /// What paging means here, including when the answer is "nothing, for
    /// now": see [`PagingState`].
    pub page_turns: PagingState,
    /// Set when the screen asked to hear about a held finger.
    pub hold: Option<ActionId>,
    /// Set when a held word may be drawn out across more words.
    pub sweep: bool,
    /// Explicit two-finger bindings for this screen only.
    pub pinch: Option<PinchActions>,
    /// Secondary actions reached by holding their owning row or tile.
    pub context_actions: Vec<(Rect, ActionId)>,
    /// Word rectangles derived during layout. These are kept outside `nodes`
    /// so selectable prose does not spend the bounded semantic-node budget on
    /// every word in a novel.
    pub text_hits: Vec<(Rect, TextHit)>,
    /// Draggable ends of an explicitly adjustable selection.
    pub selection_handles: Option<SelectionHandles>,
    /// The face this screen's prose was wrapped in, and must be drawn in.
    ///
    /// Kept on the layout rather than on each node because it is a property of
    /// the screen, and kept at all because measuring and drawing have to agree:
    /// text wrapped in one face and drawn in another does not end where the
    /// wrapping said it would.
    pub prose_face: Face,
    /// Whether the quiet edition's extra room was given back to fit this
    /// screen. Painting and checking it have to be done in the same sizes it
    /// was laid out in, and a secondary line is a step smaller without the
    /// room; see [`Typography::Quiet`].
    pub room_given_up: bool,
    /// What the back arrow in the top bar does while an overlay covers it:
    /// the overlay's own way out. The arrow is still drawn, and a drawn
    /// arrow that did nothing under a question with a Cancel read as broken.
    pub overlay_exit: Option<ActionId>,
    /// The control a popover hangs off. A tap on it still puts the popover
    /// away; a tap on the bar's other controls is theirs.
    pub popover_anchor: Option<ActionId>,
}

/// Runs `body` in the sizes a layout was made in, with the quiet edition's
/// room or without it.
fn in_room<T>(given_up: bool, body: impl FnOnce() -> T) -> T {
    if given_up {
        with_room_given_up(body)
    } else {
        body()
    }
}

/// How urgently a screen diagnostic should be treated.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum DiagnosticSeverity {
    Warning,
    Error,
}

/// A concrete reason a screen will not render as its author intended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LayoutIssueKind {
    ContentOverflow {
        hidden_nodes: usize,
    },
    Clipped,
    InteractiveOffscreen,
    TouchTargetTooSmall {
        minimum: i32,
    },
    TextOverflow,
    MissingPicture(PictureHandle),
    UnsupportedCharacter {
        character: char,
        face: Face,
    },
    DuplicateNodeId,
    CollectionTruncated {
        collection: &'static str,
        provided: usize,
        visible: usize,
    },
    EmptyChoice,
    InvalidPictureSource,
    InvalidBoard,
    /// A code whose text is empty or longer than [`MAX_CODE_BYTES`], so the
    /// runtime would draw an empty square where the reader was told to point
    /// a phone.
    CodeUnreadable,
    /// A bar of destinations with nothing marked as current.
    ///
    /// A warning rather than an error, and deliberately so. `selected: None`
    /// is a real answer for a bar whose entries are verbs -- that is what
    /// [`BarStyle::Actions`] is for -- so this fires only when the bar claims
    /// to be navigation. It says: either mark where the reader is, or say
    /// plainly that these are actions.
    NavBarWithoutSelection,
    /// A title that carries its own state in the words.
    ///
    /// Fires on a trailing `(word)` or `[word]` in a label that has a state
    /// field available. Gutenbird's shelf drew `format!("{title} (kept)")` for
    /// a year: on a narrow tile the parenthesis is the first thing the
    /// ellipsis eats, so the state vanished exactly when the title was long
    /// enough to need it. State is a field.
    StateInLabel,
    /// More than one control on this screen means going back.
    ///
    /// The runtime already draws Back, so a screen that also offers "Back to
    /// the results" has two controls with one meaning and no way for a reader
    /// to tell which is which -- the book detail screen had three.
    AmbiguousBack,
    /// More than one primary action.
    ///
    /// Primary means *the thing the reader came here to do*, so a second one
    /// is not emphasis, it is the absence of a decision. If two actions are
    /// equally important then neither is primary.
    MultiplePrimaryActions,
    /// A section header at the fold with its rows on the next page.
    ///
    /// The most common way a paginated layout reads as broken, and on a panel
    /// that takes a second to turn the reader has a whole second to look at
    /// it. [`paginate_rows_in_sections`] exists to prevent it.
    OrphanedSection,
    /// An indeterminate wait that knows its own denominator.
    ///
    /// A spinner says "this will take an unknown time"; a bar says "this much
    /// of that much". An application that has counted the work and still shows
    /// a spinner is withholding what it knows.
    IndeterminateWithKnownTotal,
    /// More than four of the five inks on one screen.
    ///
    /// The tones are separated by less contrast than they appear to be on an
    /// LCD. Using all five means two of them are indistinguishable on the
    /// panel, so the distinction the fifth was carrying is simply not visible.
    ToneBudget {
        used: usize,
    },
}

/// One actionable screen diagnostic, optionally tied to a drawn rectangle.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LayoutIssue {
    pub severity: DiagnosticSeverity,
    pub node: Option<NodeId>,
    pub kind: LayoutIssueKind,
    pub rect: Option<Rect>,
}

impl std::fmt::Display for LayoutIssue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let node = self
            .node
            .map_or_else(|| "screen".to_owned(), |node| format!("node {}", node.0));
        match &self.kind {
            LayoutIssueKind::ContentOverflow { hidden_nodes } => {
                write!(
                    formatter,
                    "{node}: {hidden_nodes} node(s) are below the content area"
                )
            }
            LayoutIssueKind::Clipped => {
                write!(formatter, "{node}: content is clipped by a panel edge")
            }
            LayoutIssueKind::InteractiveOffscreen => {
                write!(
                    formatter,
                    "{node}: interactive control is outside the visible panel"
                )
            }
            LayoutIssueKind::TouchTargetTooSmall { minimum } => write!(
                formatter,
                "{node}: touch target is smaller than the {minimum}px minimum"
            ),
            LayoutIssueKind::TextOverflow => {
                write!(formatter, "{node}: text does not fit its rectangle")
            }
            LayoutIssueKind::MissingPicture(handle) => {
                write!(
                    formatter,
                    "{node}: picture {} is not in the runtime cache",
                    handle.0
                )
            }
            LayoutIssueKind::UnsupportedCharacter { character, face } => {
                write!(formatter, "{node}: {face:?} face cannot draw {character:?}")
            }
            LayoutIssueKind::DuplicateNodeId => {
                write!(formatter, "{node}: node identifier is used more than once")
            }
            LayoutIssueKind::CollectionTruncated {
                collection,
                provided,
                visible,
            } => write!(
                formatter,
                "{node}: {collection} contains {provided} items but only {visible} are visible"
            ),
            LayoutIssueKind::EmptyChoice => {
                write!(formatter, "{node}: choice has no tappable answers")
            }
            LayoutIssueKind::InvalidBoard => {
                formatter.write_str("Board viewport has invalid dimensions, marks or clues.")
            }
            LayoutIssueKind::CodeUnreadable => write!(
                formatter,
                "{node}: code text is empty or longer than {MAX_CODE_BYTES} bytes"
            ),
            LayoutIssueKind::InvalidPictureSource => {
                write!(formatter, "{node}: picture source has no area")
            }
            LayoutIssueKind::NavBarWithoutSelection => write!(
                formatter,
                "{node}: a bar of destinations marks none of them as current; \
                 use an action bar if these are verbs rather than places"
            ),
            LayoutIssueKind::StateInLabel => write!(
                formatter,
                "{node}: state is written into the label; \
                 use the node's own state field so the renderer decides how it looks"
            ),
            LayoutIssueKind::AmbiguousBack => write!(
                formatter,
                "{node}: more than one control on this screen means going back"
            ),
            LayoutIssueKind::MultiplePrimaryActions => write!(
                formatter,
                "{node}: more than one primary action; \
                 if two are equally important then neither is primary"
            ),
            LayoutIssueKind::OrphanedSection => write!(
                formatter,
                "{node}: a section header falls at the fold with its content on the next page"
            ),
            LayoutIssueKind::IndeterminateWithKnownTotal => write!(
                formatter,
                "{node}: an indeterminate wait that already knows its own total"
            ),
            LayoutIssueKind::ToneBudget { used } => write!(
                formatter,
                "{node}: {used} of the five inks on one screen; \
                 the panel does not resolve that many"
            ),
        }
    }
}

/// Layout plus diagnostics from the same measurement pass.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LayoutDiagnostics {
    pub layout: Layout,
    pub issues: Vec<LayoutIssue>,
}

impl LayoutDiagnostics {
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.issues
            .iter()
            .any(|issue| issue.severity == DiagnosticSeverity::Error)
    }
}

impl Layout {
    /// The control a finger is resting on, for drawing it pressed.
    ///
    /// Separate from [`Self::hit_test`] because the two answer different
    /// questions. Hit testing asks what a completed tap should *do*, and
    /// deliberately includes the page-turn zones, which cover half the panel
    /// and have nothing to invert. This asks what the reader is touching, which
    /// must be something with edges they can see change.
    ///
    /// The smallest containing control wins, so a button inside a card inverts
    /// the button.
    #[must_use]
    pub fn pressed_control(&self, x: i32, y: i32) -> Option<Rect> {
        let visible_start = self
            .nodes
            .iter()
            .rposition(|node| matches!(node.kind, LayoutKind::Scrim { .. }))
            .map_or(0, |index| index + 1);
        self.nodes[visible_start..]
            .iter()
            .filter(|node| node.rect.contains(x, y))
            .filter(|node| {
                matches!(
                    node.kind,
                    LayoutKind::Button(_, ControlState::Enabled, _)
                        | LayoutKind::Back
                        | LayoutKind::OverlayClose
                        | LayoutKind::BarAction(_)
                        | LayoutKind::BarGlyph(..)
                        | LayoutKind::NavDestination(..)
                        | LayoutKind::NavDestinationSelected(..)
                        | LayoutKind::ActionBarEntry(..)
                        | LayoutKind::Row(_)
                        | LayoutKind::RowMenu(_)
                        | LayoutKind::Cell(..)
                        | LayoutKind::Tile(_, ControlState::Enabled)
                        | LayoutKind::Field(..)
                        | LayoutKind::FieldClear(_)
                        | LayoutKind::Chip(_, _)
                        | LayoutKind::Tab(_, _)
                        | LayoutKind::ChoiceOption(_, _)
                        | LayoutKind::StepperControl(_, ControlState::Enabled, _)
                        | LayoutKind::ChoiceFreeform(_)
                        | LayoutKind::Toggle(_, ControlState::Enabled)
                        | LayoutKind::RowButton(_)
                        | LayoutKind::BannerAction(_)
                        | LayoutKind::SelectionAction(_)
                        | LayoutKind::OptionRow(..)
                )
            })
            .min_by_key(|node| {
                i64::from(node.rect.width.max(0)) * i64::from(node.rect.height.max(0))
            })
            .map(|node| match node.kind {
                // A row sets its words from its very edge, and the press is
                // drawn as a patch inset from the edge on every side. On a
                // switch row the patch began past the first letter of the
                // label and of the line under it, and the pressed row read as
                // a black bar with two letters hanging off it. These are
                // widened into the margin by at least the inset, so the patch
                // still covers what is on the row.
                LayoutKind::Row(_) | LayoutKind::Toggle(..) | LayoutKind::OptionRow(..) => {
                    let spare = min(node.rect.x, node.rect.height / 8).max(0);
                    Rect {
                        x: node.rect.x - spare,
                        width: node.rect.width + 2 * spare,
                        ..node.rect
                    }
                }
                _ => node.rect,
            })
    }

    /// How much of the band between the bars is already spoken for.
    ///
    /// Uses the layout cursor rather than the bounds of painted rectangles:
    /// sections and other components also consume internal spacing after their
    /// last visible mark. Omitting that spacing gives a following list more
    /// room than it will actually receive.
    #[must_use]
    pub const fn content_used(&self) -> i32 {
        self.flow_height
    }

    #[must_use]
    pub fn hit_test(&self, x: i32, y: i32) -> Option<ActionId> {
        // Controls first, always. A page turn is what a tap means when it
        // means nothing else, so a button, a row or a keyboard key can never
        // be shadowed by a zone sitting underneath it.
        if let Some(action) = self.hit_control(x, y) {
            return Some(action);
        }
        // A disabled control is still a control. Falling through here would
        // turn the page under a greyed-out button, which is worse than doing
        // nothing: the reader taps something that cannot act and the screen
        // answers with a different action entirely.
        if self.hit_inert_control(x, y) {
            return None;
        }
        self.hit_page_turn(x, y)
    }

    /// A pinch never activates a link, page turn, keyboard key or menu.
    #[must_use]
    pub fn hit_pinch(&self, x: i32, y: i32, zoom_in: bool) -> Option<ActionId> {
        if !self.content.contains(x, y)
            || self.overlay_exit.is_some()
            || self
                .nodes
                .iter()
                .any(|n| matches!(n.kind, LayoutKind::Scrim { .. }))
        {
            return None;
        }
        if let Some(rect) = self.rect_of_action(ActionId::PICTURE_POINT) {
            if !rect.contains(x, y) {
                return None;
            }
            let (dx, dy) = self.hit_control(x, y)?.picture_point()?;
            let tag = if zoom_in { 0x6e00_0000 } else { 0x6f00_0000 };
            return Some(ActionId(tag | (dx << 12) | dy));
        }
        let actions = self.pinch?;
        Some(if zoom_in {
            actions.zoom_in
        } else {
            actions.zoom_out
        })
    }

    /// What a finger held on empty content means, if any.
    ///
    /// A held finger on a real control is that control being pressed, not a
    /// hold: the alternative is a reader who rests a thumb on Back and gets
    /// something else entirely.
    #[must_use]
    pub fn hit_hold(&self, x: i32, y: i32) -> Option<ActionId> {
        if let Some(action) = self
            .context_actions
            .iter()
            .rev()
            .find_map(|(rect, action)| rect.contains(x, y).then_some(*action))
        {
            return Some(action);
        }
        let hold = self.hold?;
        if !self.content.contains(x, y) || self.hit_control(x, y).is_some() {
            return None;
        }
        Some(hold)
    }

    /// The logical word under a held finger. Controls always win, matching
    /// ordinary tap hit testing and preventing a held link or toolbar button
    /// from unexpectedly selecting book text beneath it.
    #[must_use]
    pub fn hit_text(&self, x: i32, y: i32) -> Option<TextHit> {
        if !self.content.contains(x, y)
            || self.hit_control(x, y).is_some()
            || self.hit_inert_control(x, y)
        {
            return None;
        }
        self.text_hits
            .iter()
            .rev()
            .find_map(|(rect, hit)| rect.contains(x, y).then_some(*hit))
    }

    /// The page turn a tap on empty paper means, if any.
    #[must_use]
    pub fn hit_page_turn(&self, x: i32, y: i32) -> Option<ActionId> {
        let turns = self.page_turns.declared()?;
        let zone = self.turning;
        if !zone.contains(x, y) {
            return None;
        }
        let Some(menu) = turns.menu else {
            return if x < zone.x + zone.width / BACK_ZONE {
                Some(turns.previous)
            } else {
                Some(turns.next)
            };
        };
        let column = zone.width / MENU_COLUMNS;
        if x < zone.x + column {
            Some(turns.previous)
        } else if x < zone.x + 2 * column {
            Some(menu)
        } else {
            Some(turns.next)
        }
    }

    fn hit_control(&self, x: i32, y: i32) -> Option<ActionId> {
        // Backwards, because later nodes are drawn on top of earlier ones and
        // what is on top is what the finger touched.
        for node in self.nodes.iter().rev() {
            if !node.rect.contains(x, y) {
                continue;
            }
            let action = match node.kind {
                LayoutKind::BrowserScroll { of, .. } => {
                    return Some(browser_controls::seek(node.rect, y, of));
                }
                LayoutKind::QuietLink(ActionId::PICTURE_POINT) => {
                    let dx = u32::try_from(x.checked_sub(node.rect.x)?).ok()?;
                    let dy = u32::try_from(y.checked_sub(node.rect.y)?).ok()?;
                    return (dx < 4095 && dy < 4095)
                        .then_some(ActionId(0x6d00_0000 | (dx << 12) | dy));
                }

                // A control that is drawn as unavailable is not one, whatever
                // action it still names.
                LayoutKind::Button(_, ControlState::Disabled, _) => continue,
                // The scrim ends the search. Everything past it is underneath
                // an overlay, and a control the reader cannot see is a control
                // they cannot have meant to press. A popover treats the miss
                // as "put it away", which is what Back already means to an
                // application that owns its own history.
                LayoutKind::Scrim { dismisses } => {
                    let on_back = self
                        .nodes
                        .iter()
                        .any(|node| node.kind == LayoutKind::Back && node.rect.contains(x, y));
                    if on_back {
                        return self.overlay_exit;
                    }
                    // A popover leaves the top bar's other controls working.
                    // The reader's type panel hangs off Aa in the bar, and a
                    // tap on the light beside it was taken as a miss and read
                    // as Back. A tap on Aa itself still puts the panel away.
                    if dismisses {
                        let bar = self.nodes.iter().rev().find(|node| {
                            matches!(
                                node.kind,
                                LayoutKind::BarAction(_) | LayoutKind::BarGlyph(..)
                            ) && node.rect.contains(x, y)
                        });
                        if let Some(action) = bar
                            .and_then(|node| node.kind.acts_on())
                            .filter(|action| Some(*action) != self.popover_anchor)
                        {
                            return Some(action);
                        }
                    }
                    return dismisses.then_some(ActionId::BACK);
                }
                // A tap inside the panel that missed its controls is not a
                // miss of the panel. Reported as Back, a tap on a stepper's
                // track closed the book in an app that reads Back as leave.
                LayoutKind::Overlay => return None,
                kind => match kind.acts_on() {
                    Some(action) => action,
                    None => continue,
                },
            };
            return Some(action);
        }
        None
    }

    /// Whether the tap landed on a control that exists but cannot act.
    fn hit_inert_control(&self, x: i32, y: i32) -> bool {
        for node in self.nodes.iter().rev() {
            if !node.rect.contains(x, y) {
                continue;
            }
            // A modal's scrim swallows the tap rather than letting it become a
            // page turn underneath, on the same reasoning as a disabled
            // control: what the reader touched was not the page.
            if matches!(
                node.kind,
                LayoutKind::Button(_, ControlState::Disabled, _)
                    | LayoutKind::Tile(_, ControlState::Disabled)
                    | LayoutKind::Toggle(_, ControlState::Disabled)
                    | LayoutKind::Scrim { .. }
            ) {
                return true;
            }
        }
        false
    }

    /// The smallest rectangle covering every node, for a targeted refresh.
    #[must_use]
    pub fn bounds(&self) -> Option<Rect> {
        let mut bounds: Option<Rect> = None;
        for node in &self.nodes {
            bounds = Some(match bounds {
                None => node.rect,
                Some(current) => {
                    let x = min(current.x, node.rect.x);
                    let y = min(current.y, node.rect.y);
                    let right = max(current.x + current.width, node.rect.x + node.rect.width);
                    let bottom = max(current.y + current.height, node.rect.y + node.rect.height);
                    Rect {
                        x,
                        y,
                        width: right - x,
                        height: bottom - y,
                    }
                }
            });
        }
        bounds
    }

    /// The rectangle covering a single node, for patching one row rather than
    /// repainting the screen. Selecting an option should cost one small
    /// refresh, not a full flash of the panel.
    #[must_use]
    pub fn rect_of_action(&self, action: ActionId) -> Option<Rect> {
        self.nodes
            .iter()
            .find(|node| node.kind.acts_on() == Some(action))
            .map(|node| node.rect)
    }
}

/// The largest `source` can be drawn inside `max_width` by `max_height` without
/// changing its proportions.
///
/// A picture is never enlarged. Upscaling a small cover to fill a tile turns a
/// sharp thumbnail into a soft one, and on a panel with sixteen greys softness
/// is the one thing that reads as broken.
fn fit_within(source: (u32, u32), max_width: i32, max_height: i32) -> (i32, i32) {
    let max_width = max(0, max_width);
    let max_height = max(0, max_height);
    let width = i32::try_from(source.0).unwrap_or(i32::MAX);
    let height = i32::try_from(source.1).unwrap_or(i32::MAX);
    if width <= 0 || height <= 0 || max_width == 0 || max_height == 0 {
        return (0, 0);
    }
    if width <= max_width && height <= max_height {
        return (width, height);
    }
    let by_width = (
        max_width,
        max(
            1,
            (i64::from(max_width) * i64::from(height) / i64::from(width)) as i32,
        ),
    );
    if by_width.1 <= max_height {
        return by_width;
    }
    (
        max(
            1,
            (i64::from(max_height) * i64::from(width) / i64::from(height)) as i32,
        ),
        max_height,
    )
}

/// The first line of `text`, marked with an ellipsis when there was more.
///
/// A label cut at a word boundary with nothing to show for it reads as a
/// rendering fault rather than as an abbreviation, and under a book cover
/// almost every title is longer than the tile is wide.
///
/// Public because a list of headlines wants it as much as a tile does: a story
/// title that wraps makes its row a different height from the one above, and a
/// list whose rows all differ is one the eye has to re-measure on every line.
#[must_use]
pub fn one_line(text: &str, width: i32, size: FontSize) -> String {
    let lines = wrap_text(text, width, size);
    let mut first = lines.first().cloned().unwrap_or_default();
    // `wrap_text` breaks on an average advance, which is the right trade for
    // paragraphs and the wrong one for a single label: a line of wide letters
    // measures over the estimate and runs out of its tile, which is how "AI
    // Command Center" reached both borders of a cell it was supposed to sit
    // inside. One line can afford to be measured properly.
    if lines.len() <= 1 && measure_text(&first, size).0 <= width {
        return first;
    }
    // Room has to be made for the ellipsis, or the mark itself wraps and is
    // never seen.
    while !first.is_empty() && measure_text(&format!("{first}\u{2026}"), size).0 > width {
        first.pop();
    }
    format!("{}\u{2026}", first.trim_end())
}

/// `text` cut to at most `lines` wrapped lines, ellipsised if it did not fit.
///
/// One line is the tidiest a list can look and, for anything written by
/// somebody else, the least useful: a Hacker News headline averages well over
/// a line on this panel, so a one-line list is a column of sentences that all
/// stop before they have said anything. Two lines carry almost every real
/// headline whole, at the cost of a list whose rows differ in height, which is
/// the right trade, because a row's height is not information and its title
/// is.
///
/// Returns a plain string rather than lines, because the layout engine wraps
/// the title itself and would only have to join them back together.
#[must_use]
pub fn clamp_lines(text: &str, width: i32, size: FontSize, lines: usize) -> String {
    let lines = lines.max(1);
    if lines == 1 {
        return one_line(text, width, size);
    }
    let wrapped = wrap_text(text, width, size);
    if wrapped.len() <= lines {
        return text.trim().to_string();
    }
    let mut kept = wrapped[..lines].join(" ");
    // Take words off the end until the ellipsis fits inside the allowance too,
    // or the mark lands on a line nobody will see.
    while !kept.is_empty()
        && wrap_text(&format!("{}\u{2026}", kept.trim_end()), width, size).len() > lines
    {
        kept.pop();
    }
    format!("{}\u{2026}", kept.trim_end())
}

/// How wide a node wants to be when nothing is forcing it wider.
///
/// Only the nodes that have an honest answer give one. Everything else says
/// "all of it", which makes [`SlotWidth::Natural`] on a complicated node behave
/// exactly like [`SlotWidth::Fill`] rather than guessing a number and being
/// quietly wrong about it.
fn intrinsic_width(node: &Node, available: i32, metrics: &DisplayMetrics, prose: Face) -> i32 {
    match node {
        Node::Heading { text, level, .. } => {
            measure_text(text, FontSize::for_heading_level(*level)).0
        }
        Node::Text { text, .. } => measure_text_in(text, FontSize::Body, prose).0,
        Node::Secondary { text, .. } => measure_text(text, FontSize::Note).0,
        // The same padding the button lays itself out with, not a smaller one
        // that looks similar. A menu measured with two millimetres a side and
        // drawn with four is two words wide and four millimetres short, which
        // at the largest reader text settings is enough to break "Rename"
        // across two lines in the middle of the word.
        Node::Button { label, .. } => measure_text(label, FontSize::Body)
            .0
            .saturating_add(2 * metrics.tenth_mm(BUTTON_HORIZONTAL_PADDING_TENTH_MM)),
        // A list knows exactly how wide it wants to be, and a menu is a list.
        // The arithmetic is the inverse of `row_text_width`: a row always
        // reserves the lead column whether or not it has a lead, so that a
        // list of rows with mixed leads keeps one text margin.
        Node::Rows { rows, .. } => rows
            .iter()
            .map(|row| {
                // The title in the face it is wrapped and drawn in, which on
                // a reading screen is the book's.
                let mut text = max(
                    measure_text_in(&row.title, FontSize::Body, prose).0,
                    measure_text(&row.summary, FontSize::Caption).0,
                );
                if let Some(trailing) = &row.trailing {
                    text = text
                        .saturating_add(measure_text(trailing, FontSize::Caption).0)
                        .saturating_add(metrics.space(Space::Small));
                }
                if row.menu.is_some() {
                    text = text.saturating_add(metrics.touch_target_default());
                }
                if let Some(button) = row.button.as_ref().filter(|_| row.source_link().is_none()) {
                    text = text
                        .saturating_add(measure_text(&button.label, FontSize::Body).0)
                        .saturating_add(3 * metrics.space(Space::Small));
                }
                if row.badge.is_some() {
                    text = text
                        .saturating_add(row_badge_width(metrics))
                        .saturating_add(metrics.space(Space::Small));
                }
                text.saturating_add(row_mark_column(metrics))
                    .saturating_add(2 * metrics.space(Space::Small))
            })
            .max()
            .unwrap_or(available),
        // As wide as the run is on one line, so a clock or a single command
        // in a natural slot sits against the band's far edge. Without an
        // answer here a run of chips asked for the whole band, which stacked
        // it under the text it was meant to sit beside. Two or more are
        // measured as the segmented control a band slot draws them as: every
        // segment as wide as the widest label.
        Node::Chips { chips, .. } => {
            let pad = metrics.space(Space::Small);
            let widths: Vec<i32> = chips
                .iter()
                .take(MAX_CHIPS)
                .map(|chip| chip_label_width(&chip.label) + pad * 2)
                .collect();
            let count = widths.len() as i32;
            let run = if (2..=MAX_SEGMENTS).contains(&widths.len()) {
                let widest = widths.iter().copied().max().unwrap_or(0);
                widest * count + metrics.space(Space::Small) * (count - 1)
            } else {
                widths.iter().sum::<i32>() + metrics.space(Space::Tight) * max(0, count - 1)
            };
            min(available, run)
        }
        Node::Picture {
            source,
            max_height_tenths_mm,
            ..
        } => {
            let height = metrics.tenth_mm(i32::from(*max_height_tenths_mm));
            let (source_width, source_height) = *source;
            if source_height == 0 {
                available
            } else {
                // Its own shape at the tallest it is allowed to be, which is
                // the width it will actually be drawn at.
                i32::try_from(u64::from(source_width) * height as u64 / u64::from(source_height))
                    .unwrap_or(available)
            }
        }
        _ => available,
    }
}

/// Where a row's lead is drawn inside the column reserved for it.
///
/// The column is always a touch target wide, so that every row in the system
/// keeps one text margin whatever leads it. What goes in the column is not.
///
/// A picture fills it: a cover is the content of its row and wants every pixel
/// the column has. An icon does not. An icon is a label for the row, and drawn
/// at the full width of the column it is roughly nine millimetres tall beside a
/// three and a half millimetre title, which is what makes a list of icons read
/// as clip art next to the text it belongs to. The stroke cannot fix that on
/// its own, because the stroke scales with the box: however thinly it is drawn,
/// an icon four times the height of the words beside it is the loudest thing on
/// the row. So it is drawn at the size of the type instead, centred in the
/// column it no longer fills.
///
/// A fifth again the title's em. Not the title's line height, which includes
/// the leading and would put the icon back where it started, and not its cap
/// height either: the artwork only fills about three quarters of its own box,
/// so a box the size of a capital letter draws an icon smaller than one.
/// The gutter in front of a row's text.
///
/// It was a touch target wide, on the reasoning that a row should line up with
/// every other tappable thing in the system. Nothing in that gutter is
/// tappable: the target is the whole row, and the lead is a mark sitting
/// inside it at the size the type sets it, about a third of the width. So a
/// finger's width of empty paper ran down the left of every list in the
/// system, and in front of a ranked list it was worse, because a rank is two
/// characters of caption text. On a 1072 pixel panel that is a tenth of the
/// measure spent on nothing, which is exactly what it looked like.
///
/// It is now sized to what actually sits in it, which is where `UIKit` and
/// Material both put it: Material's list item leads with a 24dp icon and
/// starts its text at 56dp, not at the 48dp touch target.
///
/// A cover is the exception, and one cover widens the column for the whole
/// list. A cover is the content of its row rather than a label on it, and at
/// the width of a mark it would be a postage stamp. Widening every row rather
/// than only the ones with artwork is deliberate: a list where some titles
/// start further left than others is worse than a wide gutter.
fn row_lead_column(metrics: &DisplayMetrics, rows: &[Row]) -> i32 {
    let target = metrics.touch_target_default();
    let mut column = 0;
    for row in rows.iter().take(MAX_ROWS) {
        column = max(
            column,
            match row.lead {
                RowLead::Picture(..) => target,
                RowLead::Icon(_) => row_mark_column(metrics),
                RowLead::Number(number) => row_rank_column(metrics, number),
            },
        );
        // A box needs a mark's column even in a ranked list, whose digits
        // would otherwise leave it too narrow to hold one.
        if row.state.is_check() {
            column = max(column, row_mark_column(metrics));
        }
    }
    if column == 0 {
        row_mark_column(metrics)
    } else {
        min(target, column)
    }
}

/// The column a list of marks needs, and the one every measure outside the
/// layout engine assumes.
///
/// A ranked list comes out narrower than this and a list with artwork comes
/// out wider. Narrower is harmless: the real title has more room than it was
/// paginated for, so a page under-fills rather than spilling. Wider is not,
/// which is why nothing that paginates leads with a cover, and why the one
/// application that does sets a fixed number of results per page.
/// The column the digits of a ranked list need.
///
/// Narrower than a mark, and the layout engine has drawn it that way since the
/// gutter was sized to what sits in it. Anything measuring a ranked row has to
/// ask for it too, or it hands every title less width than it will be drawn
/// with and wraps headlines that would have fitted on one line.
///
/// Measured on the fixed digit advance the ranks are drawn on rather than on
/// what the face would set them at, because a column measured for a
/// proportional eleven is nearly twenty pixels too narrow for a tabular one
/// and the rank spills into the title.
#[must_use]
pub fn row_rank_column(metrics: &DisplayMetrics, highest: u16) -> i32 {
    min(
        metrics.touch_target_default(),
        figures_width(&highest.to_string(), FontSize::Caption, Face::Text),
    )
}

fn row_mark_column(metrics: &DisplayMetrics) -> i32 {
    min(
        metrics.touch_target_default(),
        metrics.tenth_mm(FontSize::Body.tenth_mm() * 6 / 5),
    )
}

/// The pitch of one stand-in row, which has to be the pitch of the real row it
/// stands in for. Drawn as paragraph lines it was under half the height of the
/// list it preceded, so every screen that showed one jumped when the content
/// arrived, which is the one thing a placeholder exists to prevent. The
/// arithmetic is the `Node::Rows` arm's, and if that changes this must.
fn skeleton_band(metrics: &DisplayMetrics) -> i32 {
    max(
        metrics.touch_target_default(),
        FontSize::Body
            .line_height()
            .saturating_add(FontSize::Caption.line_height())
            .saturating_add(metrics.space(Space::Small) * 2),
    )
}

/// What sits between two stand-in rows, which is what sits between two real
/// ones: a gap, the separator, and a gap again.
fn skeleton_gap(metrics: &DisplayMetrics) -> i32 {
    metrics.space(Space::Tight) * 2
}

/// How wide each stand-in title runs, as a percentage of the column. Real
/// headlines do not all end in the same place; a stack of identical full width
/// bars reads as a loading graphic rather than as the list that is coming. The
/// pattern is fixed rather than random so that a placeholder redrawn mid-fetch
/// does not shuffle under the reader.
const SKELETON_TITLE_WIDTHS: [i32; 6] = [100, 84, 96, 72, 91, 79];

/// The same for the line under it, which stands in for a source or a date and
/// is always short.
const SKELETON_UNDER_WIDTHS: [i32; 6] = [38, 27, 45, 31, 24, 41];

/// A number keeps the whole column, and sits on the first line of the title
/// rather than in the middle of the row. It is already type, set at caption
/// size, so boxing it smaller would only risk a three digit rank running out of
/// one; but centred against the row it floated beside a two line title while
/// every other rank in the list sat beside a one line one, and a column of
/// ranks at four different heights is what made a numbered list look
/// unfinished. Bottom aligned to the title's first line rather than baseline
/// aligned, because the two sizes' descenders are close enough at these sizes
/// that the difference is under a pixel and the renderer has no ascent to ask
/// for.
fn lead_rect(
    metrics: &DisplayMetrics,
    lead: RowLead,
    x: i32,
    y: i32,
    column: i32,
    height: i32,
    text_y: i32,
) -> Rect {
    if let RowLead::Number(_) = lead {
        let line = FontSize::Caption.line_height();
        return Rect {
            x,
            y: text_y.saturating_add(FontSize::Body.line_height() - line),
            width: column,
            height: line,
        };
    }
    let side = match lead {
        // A cover is the content of its row and wants every pixel the column
        // has.
        RowLead::Picture(..) | RowLead::Number(_) => column,
        RowLead::Icon(_) => min(column, metrics.tenth_mm(FontSize::Body.tenth_mm() * 6 / 5)),
    };
    let top = match lead {
        // A cover is the row's content rather than a label on it, so it sits
        // against the whole row the way a picture beside a paragraph does.
        RowLead::Picture(..) => y.saturating_add((height - side) / 2),
        // A mark labels the row, and what it labels is the title. Centred on
        // the row instead it sinks the moment a summary wraps to a second
        // line, until it sits against the summary and reads as a mark on
        // that. A rank has always been set against the title for the same
        // reason; this is the rest of the marks agreeing with it.
        RowLead::Icon(_) | RowLead::Number(_) => {
            text_y.saturating_add((FontSize::Body.line_height() - side) / 2)
        }
    };
    Rect {
        x: x.saturating_add((column - side) / 2),
        y: top,
        width: side,
        height: side,
    }
}

fn rich_run_at(start: usize, line_end: usize, spans: &[RichTextSpan]) -> (usize, TextPresentation) {
    for span in spans.iter().take(MAX_RICH_TEXT_SPANS) {
        if span.start <= start && start < span.end {
            return (span.end.min(line_end).max(start + 1), span.presentation);
        }
        if span.start > start {
            return (
                span.start.min(line_end).max(start + 1),
                TextPresentation::default(),
            );
        }
    }
    (line_end.max(start + 1), TextPresentation::default())
}

/// How many keys across a command deck with `keys` keys is laid out.
///
/// Keep the grid close to the panel's aspect ratio. In portrait, eight
/// keys work better as three rows than two short rows across the top.
fn pad_deck_columns(keys: usize, requested: i32, landscape: bool) -> i32 {
    let columns = match keys {
        0..=2 => 2,
        3 if landscape => 3,
        3..=4 => 2,
        7..=8 if landscape => 4,
        5..=6 if !landscape => 2,
        5..=9 => 3,
        10 | 13.. if landscape => 5,
        _ => 4,
    };
    columns.min(requested)
}

/// Whether emphasis in `face` is set in a real italic here.
///
/// Only in [`Typography::Fine`]: an application at an older protocol measured
/// its emphasis upright, and setting it in a narrower italic would draw its
/// lines shorter than the lines it fitted to the page.
fn sets_true_italic(face: Face) -> bool {
    typography() >= Typography::Fine
        && with_typesetter(face, |typesetter| typesetter.has_italic(face)).unwrap_or(false)
}

/// The size a run of a paragraph set at `size` is drawn at: its own, or the
/// small one a raised or lowered run is set in.
const fn run_size(size: FontSize, styled: TextPresentation) -> FontSize {
    if styled.superscript || styled.subscript || styled.small_caps {
        FontSize::Caption
    } else {
        size
    }
}

/// The width of one run of a paragraph, in the cut and at the size its
/// style is drawn in.
///
/// A raised run is drawn small, and placed by the width it has small. It
/// was placed by the width it would have had at the size of the text, which
/// left a gap after every note's number wide enough to read as a space set
/// twice. The line is still broken by the full width, which only ever asks
/// for a little more room than the line then takes.
fn measure_run_in(run: &str, size: FontSize, face: Face, styled: TextPresentation) -> i32 {
    if let Some(font) = styled.book_font {
        return with_reading_font(Some(font), || {
            measure_run_in(
                run,
                size,
                face,
                TextPresentation {
                    book_font: None,
                    ..styled
                },
            )
        });
    }
    let caps;
    let run = if styled.small_caps {
        caps = run.to_uppercase();
        &caps
    } else {
        run
    };
    let size = run_size(size, styled);
    if styled.emphasis && sets_true_italic(face) {
        with_typesetter(face, |typesetter| {
            typesetter.measure_italic(run, size, face).0
        })
        .unwrap_or_else(|| measure_text_in(run, size, face).0)
    } else {
        measure_text_in(run, size, face).0
    }
}

/// The width of `text[from..to]` as a styled paragraph sets it: each run in
/// its own cut, a formula as its picture.
///
/// The same as [`measure_range_in`] wherever no run is set in an italic,
/// which is every paragraph before [`Typography::Fine`].
#[allow(clippy::too_many_arguments)]
fn measure_rich_range(
    text: &str,
    from: usize,
    to: usize,
    size: FontSize,
    face: Face,
    spans: &[RichTextSpan],
    formulae: &[InlineFormula],
    line_height: i32,
) -> i32 {
    let italic_inside = spans
        .iter()
        .take(MAX_RICH_TEXT_SPANS)
        .any(|span| span.presentation.emphasis && span.start < to && span.end > from);
    // A run of code is set in the fixed-advance face, which is wider than the
    // prose face it sits in. Measuring the line in prose and drawing the run in
    // mono is how a line of documentation ends up longer than the measure it
    // was broken at. The break has to be decided in the faces the words are
    // drawn in.
    let code_inside = spans.iter().take(MAX_RICH_TEXT_SPANS).any(|span| {
        (span.presentation.code
            || span.presentation.small_caps
            || span.presentation.book_font.is_some())
            && span.start < to
            && span.end > from
    });
    if (!italic_inside || !sets_true_italic(face)) && !code_inside {
        return measure_range_in(text, from, to, size, face, formulae, line_height);
    }
    let mut total = 0i32;
    let mut cursor = from;
    while cursor < to {
        let (mut end, styled) = rich_run_at(cursor, to, spans);
        if end <= cursor || end > to || !text.is_char_boundary(end) {
            end = text[cursor..to]
                .char_indices()
                .nth(1)
                .map_or(to, |(offset, _)| cursor + offset);
        }
        let run_face = if styled.code { Face::Mono } else { face };
        total = total.saturating_add(if styled.small_caps || styled.book_font.is_some() {
            measure_run_in(&text[cursor..end], size, run_face, styled)
        } else if styled.emphasis {
            measure_italic_range(text, cursor, end, size, run_face, formulae, line_height)
        } else {
            measure_range_in(text, cursor, end, size, run_face, formulae, line_height)
        });
        cursor = end;
    }
    total
}

/// One run of a line of rich text as it was placed on the panel.
struct PlacedRun {
    extra: i32,
    start: usize,
    end: usize,
    x: i32,
    width: i32,
    /// The run's style, or `None` for a formula drawn as a picture.
    styled: Option<TextPresentation>,
}

/// Stretch only ordinary inter-word spaces, within a modest limit. Short
/// lines and deliberate line breaks keep their natural spacing.
fn justification(line: &str, spare: i32, face: Face) -> i32 {
    if spare <= 0 || line.contains("  ") || line.contains('\t') || from_right::has_any(line) {
        return 0;
    }
    let gaps = line.matches(' ').count() as i32;
    let gap_width = measure_text_in(" ", FontSize::Body, face).0;
    // A nearly full line with a few long words also benefits from a
    // small adjustment. Keep very loose lines ragged to avoid rivers.
    let stretch = if gaps >= 3 {
        gap_width + gap_width / 2
    } else {
        gap_width / 2
    };
    if spare <= gaps.saturating_mul(stretch) {
        spare
    } else {
        0
    }
}

// Divide the spare pixels across the entire line, even when emphasis
// or a highlight splits it into several runs. Use the widths actually
// painted and move the corresponding link and selection targets with them.
fn justify_runs(
    line: &str,
    from: usize,
    spare: i32,
    face: Face,
    runs: &mut [PlacedRun],
    nodes: &mut [LayoutNode],
) {
    if runs
        .iter()
        .any(|run| run.styled.is_none_or(|style| style.code))
    {
        return;
    }
    let extra = justification(line, spare, face);
    if extra == 0 {
        return;
    }
    let mut shift = 0;
    for (run, node) in runs.iter_mut().zip(nodes) {
        let until = word_shift(line, run.end - from, extra);
        run.extra = until - shift;
        run.x += shift;
        run.width += run.extra;
        node.rect.x = run.x;
        node.rect.width = run.width;
        if let (Some(style), true) = (run.styled, run.extra > 0) {
            node.kind = LayoutKind::JustifiedText(style, run.extra);
        }
        shift = until;
    }
}

fn word_shift(line: &str, offset: usize, extra: i32) -> i32 {
    if extra == 0 {
        return 0;
    }
    let gaps = line.matches(' ').count().max(1) as i32;
    let before = line[..offset].matches(' ').count() as i32;
    (extra.saturating_mul(before) + gaps / 2) / gaps
}

/// Where `offset` falls on a line whose runs were placed as `placed`.
///
/// Inside a run, the run's own words up to the offset are measured in the
/// cut they are drawn in, which is the only measurement that agrees with the
/// letters on the panel. Inside a formula, which has no letters to stop
/// between, it is the picture's leading edge.
fn placed_x(text: &str, placed: &[PlacedRun], line_x: i32, offset: usize, face: Face) -> i32 {
    let Some(run) = placed.iter().find(|run| offset < run.end) else {
        return placed
            .last()
            .map_or(line_x, |run| run.x.saturating_add(run.width));
    };
    if offset <= run.start {
        return run.x;
    }
    match run.styled {
        Some(styled) if text.is_char_boundary(run.start) && text.is_char_boundary(offset) => {
            // The prefix is measured in the face the run was placed in, not in
            // the paragraph's. A run of code is placed in the fixed-advance
            // face, so measuring its prefix in prose put the end of every
            // target after it in the wrong place: a link inside inline code
            // underlined a span that started and ended somewhere else.
            let face = if styled.code { Face::Mono } else { face };
            run.x
                .saturating_add(word_shift(
                    &text[run.start..run.end],
                    offset - run.start,
                    run.extra,
                ))
                .saturating_add(measure_run_in(
                    &text[run.start..offset],
                    FontSize::Body,
                    face,
                    styled,
                ))
        }
        _ => run.x,
    }
}

/// A paragraph's first letter, set down into its opening lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct InitialLetter {
    /// Where the letter ends and the paragraph's text resumes.
    end: usize,
    /// How many lines are set beside it.
    lines: usize,
    /// The height of its capitals.
    cap: i32,
    /// The room it takes from the lines beside it, its own gap included.
    width: i32,
    /// From the top of a line to its baseline, for the lines beside it.
    ascent: i32,
}

/// Opening punctuation that travels with the letter it opens, so a poem that
/// begins with a quotation mark drops the mark and its letter together.
const fn opens_a_word(character: char) -> bool {
    matches!(
        character,
        '"' | '\'' | '\u{2018}' | '\u{201c}' | '(' | '[' | '\u{ab}'
    )
}

/// The initial a paragraph asks for, if it asks for one and it can be set.
fn initial_letter(
    text: &str,
    presentation: ParagraphPresentation,
    prose: Face,
    line_height: i32,
    formulae: &[InlineFormula],
) -> Option<InitialLetter> {
    if presentation.initial_lines < 2 || typography() < Typography::Fine || !formulae.is_empty() {
        return None;
    }
    let lines = usize::from(presentation.initial_lines.min(4));
    // Whole graphemes, so a letter written with a combining accent keeps its
    // accent at the letter's size instead of leaving it beside the initial.
    let mut graphemes = text.grapheme_indices(true);
    let (_, first) = graphemes.next()?;
    let opening = first.chars().next().is_some_and(opens_a_word);
    let (at, letter) = if opening {
        graphemes.next()?
    } else {
        (0, first)
    };
    if !letter.chars().next().is_some_and(char::is_alphanumeric) {
        return None;
    }
    // From Hebrew to Khmer a first letter is joined to the next, stands at the
    // other side of the page or goes beyond the height of capitals.
    if letter.contains(|c| matches!(c, '\u{590}'..='\u{109f}' | '\u{1780}'..='\u{17ff}')) {
        return None;
    }
    let end = at + letter.len();
    let letter = &text[..end];
    let (body_cap, ascent) = with_typesetter(prose, |typesetter| {
        Some((
            typesetter.cap_height(FontSize::Body, prose)?,
            typesetter.ascent(FontSize::Body, prose)?,
        ))
    })??;
    let cap = line_height
        .saturating_mul(i32::try_from(lines - 1).unwrap_or(0))
        .saturating_add(body_cap);
    let advance = with_typesetter(prose, |typesetter| {
        typesetter.measure_initial(letter, prose, cap)
    })??;
    // A word space after it, so the letter reads as the start of its word
    // and not as a picture beside the text.
    let gap = measure_text_in(" ", FontSize::Body, prose).0.max(1);
    Some(InitialLetter {
        end,
        lines,
        cap,
        width: advance.saturating_add(gap),
        ascent,
    })
}

/// Measure an opening paragraph using the same inset and initial as painting.
/// Keep the initial in the first source range so selection offsets survive.
#[must_use]
pub fn wrap_with_initial(
    text: &str,
    spans: &[RichTextSpan],
    style: ParagraphPresentation,
    width: i32,
    face: Face,
    height: i32,
    indent: i32,
) -> Vec<String> {
    let (mut ranges, _) = rich_text_lines(text, spans, &[], style, width, face, height, indent);
    if let Some(first) = ranges.first_mut() {
        first.0 = 0;
    }
    ranges
        .into_iter()
        .map(|(start, end)| text[start..end].to_owned())
        .collect()
}

/// How a paragraph breaks into lines in a column `width` wide, and the
/// initial it opens with: the one answer layout and the overflow check both
/// read, so the two cannot disagree about how many lines it takes.
#[allow(clippy::too_many_arguments)]
fn rich_text_lines(
    text: &str,
    spans: &[RichTextSpan],
    formulae: &[InlineFormula],
    presentation: ParagraphPresentation,
    width: i32,
    prose: Face,
    line_height: i32,
    indent: i32,
) -> (Vec<(usize, usize)>, Option<InitialLetter>) {
    let block = block_indent(presentation, prose);
    let initial = initial_letter(text, presentation, prose, line_height, formulae);
    // Chosen together only where there is nothing drawn into the lines: a
    // formula is a picture whose width the pieces cannot be added up from.
    if presentation.wrapping != Wrapping::LineByLine
        && formulae.is_empty()
        && !presentation.monospaced
    {
        let from = initial.map_or(0, |initial| initial.end);
        let widths = |line: usize| {
            let beside = initial
                .filter(|initial| line < initial.lines)
                .map_or(0, |initial| initial.width);
            let first = if line == 0 && initial.is_none() {
                indent.max(0)
            } else {
                0
            };
            width
                .saturating_sub(block)
                .saturating_sub(beside)
                .saturating_sub(first)
                .max(1)
        };
        if let Some(ranges) = balance::ranges(
            text,
            from,
            &widths,
            prose,
            spans,
            line_height,
            presentation.wrapping.language(),
            presentation.continues && presentation.alignment == ParagraphAlignment::Justify,
        ) {
            return (ranges, initial);
        }
    }
    let ranges = match initial {
        Some(initial) => wrap_ranges_from(
            text,
            initial.end,
            &|line| {
                let beside = if line < initial.lines {
                    initial.width
                } else {
                    0
                };
                width.saturating_sub(block).saturating_sub(beside).max(1)
            },
            FontSize::Body,
            prose,
            spans,
            formulae,
            line_height,
        ),
        None => wrap_indented_ranges(
            text,
            width.saturating_sub(block).max(1),
            indent,
            FontSize::Body,
            prose,
            spans,
            formulae,
            line_height,
        ),
    };
    (ranges, initial)
}

/// The block indent, in hundredths of an em, that centres a poem in a column
/// `column` pixels wide: its longest line sits in the middle and every other
/// line keeps its own ragged end, as a poem is set in a printed anthology.
///
/// `stanzas` are the poem's stanzas, line by line; `presentation` is how each
/// is set, and when it asks for an initial the first stanza's opening lines
/// are measured with the room the letter takes. Zero when a line would not
/// fit the column whole: a poem whose lines wrap is set from the margin, so
/// the wrapped lines have every pixel there is.
#[must_use]
pub fn verse_indent(
    stanzas: &[&[&str]],
    column: i32,
    presentation: ParagraphPresentation,
    prose: Face,
) -> u16 {
    let (line_height, ..) = rich_text_spacing(presentation, prose);
    let opening = stanzas
        .first()
        .map(|stanza| stanza.join("\n"))
        .unwrap_or_default();
    let initial = initial_letter(&opening, presentation, prose, line_height, &[]);
    let mut longest = 0i32;
    for (index, stanza) in stanzas.iter().enumerate() {
        for (row, line) in stanza.iter().enumerate() {
            let (text, beside) = match initial {
                Some(initial) if index == 0 && row < initial.lines => {
                    let text = if row == 0 {
                        line.get(initial.end..).unwrap_or_default()
                    } else {
                        line
                    };
                    (text, initial.width)
                }
                _ => (*line, 0),
            };
            let width = measure_text_in(text, FontSize::Body, prose)
                .0
                .saturating_add(beside);
            longest = longest.max(width);
        }
    }
    let em = measure_text_in("M", FontSize::Body, prose).0.max(1);
    if longest == 0 || longest > column {
        return 0;
    }
    // Rounded down, so the indent never pushes the longest line past the
    // column it was measured to fit.
    u16::try_from((column - longest) / 2 * 100 / em)
        .unwrap_or(0)
        .min(2_000)
}

/// How far every line of a paragraph stands in, in pixels.
fn block_indent(presentation: ParagraphPresentation, prose: Face) -> i32 {
    measure_text_in("M", FontSize::Body, prose)
        .0
        .saturating_mul(i32::from(presentation.start_indent_em.min(2000)))
        / 100
}

/// The width of `text[from..to]` set in the italic, with any formula in it
/// as its picture: the words between formulas in the italic, as layout draws
/// them, and each formula at the width of what stands for it.
fn measure_italic_range(
    text: &str,
    from: usize,
    to: usize,
    size: FontSize,
    face: Face,
    formulae: &[InlineFormula],
    line_height: i32,
) -> i32 {
    let italic = TextPresentation {
        emphasis: true,
        ..TextPresentation::default()
    };
    let mut total = 0i32;
    let mut cursor = from;
    while cursor < to {
        if let Some(formula) = formula_at(cursor, formulae) {
            let end = formula.end.min(to).max(cursor + 1);
            total = total.saturating_add(measure_range_in(
                text,
                cursor,
                end,
                size,
                face,
                formulae,
                line_height,
            ));
            cursor = end;
            continue;
        }
        let next = formulae
            .iter()
            .take(MAX_INLINE_FORMULAE)
            .map(|formula| formula.start)
            .filter(|start| *start > cursor)
            .min()
            .unwrap_or(to)
            .min(to);
        if text.is_char_boundary(cursor) && text.is_char_boundary(next) {
            total = total.saturating_add(measure_run_in(&text[cursor..next], size, face, italic));
        }
        cursor = next.max(cursor + 1);
    }
    total
}

fn rich_text_spacing(presentation: ParagraphPresentation, prose: Face) -> (i32, i32, i32, i32) {
    let natural = FontSize::Body.line_height_in(prose).max(1);
    let line_height =
        natural.saturating_mul(i32::from(presentation.line_height_percent.clamp(80, 250))) / 100;
    let before = natural.saturating_mul(i32::from(presentation.margin_before_em)) / 100;
    let after = natural.saturating_mul(i32::from(presentation.margin_after_em)) / 100;
    let indent = measure_text_in("M", FontSize::Body, prose)
        .0
        .saturating_mul(i32::from(presentation.first_line_indent_em))
        / 100;
    (line_height, before, after, indent)
}

/// Lays a block's authored runs out as one node per styled run per line.
///
/// The block's own node keeps its geometry and gives up its text, which is
/// what keeps a coloured heading the same height as a plain one and a
/// coloured quote's depth rules where they were. `kind` names the variant the
/// runs are drawn as, so a heading and a quote share this arithmetic without
/// sharing a type.
#[allow(clippy::too_many_arguments)]
fn push_coloured_runs(
    layout: &mut Layout,
    id: NodeId,
    text: &str,
    runs: &[RichTextSpan],
    x: i32,
    y: i32,
    width: i32,
    size: FontSize,
    face: Face,
    kind: impl Fn(TextPresentation) -> LayoutKind,
) {
    let line = size.line_height_in(face).max(1);
    for (index, (start, end)) in wrap_ranges(text, width, size, face).into_iter().enumerate() {
        let line_y = y.saturating_add(
            i32::try_from(index)
                .unwrap_or(i32::MAX)
                .saturating_mul(line),
        );
        let mut cursor = start;
        while cursor < end {
            if layout.nodes.len() >= MAX_LAYOUT_NODES {
                return;
            }
            let (mut run_end, styled) = rich_run_at(cursor, end, runs);
            if run_end <= cursor || run_end > end || !text.is_char_boundary(run_end) {
                run_end = end;
            }
            let before = measure_text_in(&text[start..cursor], size, face).0;
            let through = measure_text_in(&text[start..run_end], size, face).0;
            layout.nodes.push(LayoutNode {
                id,
                rect: Rect {
                    x: x.saturating_add(before),
                    y: line_y,
                    width: through.saturating_sub(before),
                    height: line,
                },
                kind: kind(styled),
                text_lines: vec![text[cursor..run_end].to_owned()],
            });
            cursor = run_end;
        }
    }
}

/// One table cell, drawn with its authored runs when it carries any.
///
/// A cell with no runs is one node of plain text, which is what every table on
/// the panel drew before runs existed, so its rendering is unchanged. A cell
/// with runs becomes one node per styled run per line, laid out inside the
/// cell's own rectangle. The wrapping is the same either way, so a coloured
/// cell is the same size as the plain one beside it and the columns do not
/// move when a cell is coloured.
///
/// Returns the height the cell took.
#[allow(clippy::too_many_arguments)]
fn layout_table_cell(
    layout: &mut Layout,
    id: NodeId,
    rect: Rect,
    header: bool,
    text: &str,
    spans: &[RichTextSpan],
    size: FontSize,
    face: Face,
) -> i32 {
    let line = size.line_height_in(face);
    let ranges = wrap_ranges(text, rect.width, size, face);
    if spans.is_empty() {
        let lines: Vec<String> = if ranges.is_empty() {
            vec![String::new()]
        } else {
            ranges
                .iter()
                .map(|(start, end)| text[*start..*end].to_owned())
                .collect()
        };
        let height = max(line, lines.len() as i32 * line);
        layout.nodes.push(LayoutNode {
            id,
            rect: Rect {
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height,
            },
            kind: if header {
                LayoutKind::TableHeaderCell
            } else {
                LayoutKind::TableCell
            },
            text_lines: lines,
        });
        return height;
    }
    for (index, (start, end)) in ranges.iter().enumerate() {
        let mut cursor = *start;
        let mut run_x = rect.x;
        while cursor < *end {
            if layout.nodes.len() >= MAX_LAYOUT_NODES {
                return max(line, ranges.len() as i32 * line);
            }
            let (mut run_end, styled) = rich_run_at(cursor, *end, spans);
            if run_end <= cursor || run_end > *end || !text.is_char_boundary(run_end) {
                run_end = *end;
            }
            let run = &text[cursor..run_end];
            let run_face = if styled.code { Face::Mono } else { face };
            let width = measure_run_in(run, size, run_face, styled);
            layout.nodes.push(LayoutNode {
                id,
                rect: Rect {
                    x: run_x,
                    y: rect.y.saturating_add(
                        i32::try_from(index)
                            .unwrap_or(i32::MAX)
                            .saturating_mul(line),
                    ),
                    width,
                    height: line,
                },
                kind: LayoutKind::RichText(styled),
                text_lines: vec![run.to_owned()],
            });
            run_x = run_x.saturating_add(width);
            cursor = run_end;
        }
    }
    max(line, ranges.len() as i32 * line)
}

#[allow(clippy::too_many_arguments)]
fn layout_flow_node(
    node: &Node,
    x: i32,
    y: i32,
    width: i32,
    bottom: i32,
    depth: usize,
    metrics: &DisplayMetrics,
    prose: Face,
    layout: &mut Layout,
) -> i32 {
    let maximum = if legacy_typography() {
        width
    } else {
        match node {
            Node::Heading { .. }
            | Node::Text { .. }
            | Node::RichText { .. }
            | Node::Secondary { .. }
            | Node::Quote { .. }
            | Node::Facts { .. }
            | Node::PagedList { .. }
            | Node::Banner { .. }
            | Node::Splash { .. }
            | Node::Skeleton { .. }
            | Node::Activity { .. } => width.min(metrics.readable_width()),
            Node::Section { .. }
            | Node::Button { .. }
            | Node::Field { .. }
            | Node::Chips { .. }
            | Node::Tabs { .. }
            | Node::Band { .. }
            | Node::Rows { .. }
            | Node::Progress { .. }
            | Node::Stepper { .. }
            | Node::Toggle { .. }
            | Node::SelectionBar { .. }
            | Node::Options { .. } => width.min(metrics.control_width()),
            Node::Steps { .. } => width.min(metrics.readable_width()),
            Node::Code { .. } => width,
            Node::Card { .. }
            | Node::Divider { .. }
            | Node::Spacer { .. }
            | Node::Flex { .. }
            | Node::Grid { .. }
            | Node::Board { .. }
            | Node::PencilBoard { .. }
            | Node::Table { .. }
            | Node::Picture { .. }
            | Node::TileGrid { .. }
            | Node::PageRail { .. }
            | Node::Choice { .. }
            | Node::Terminal { .. } => width,
        }
    }
    .max(0);
    let x = x.saturating_add(width.saturating_sub(maximum) / 2);
    layout_node(node, x, y, maximum, bottom, depth, metrics, prose, layout)
}

// The domain is already part of the metadata. Add only its tap target, using
// the same character ranges and font as the line underneath it.
fn place_source_link(
    layout: &mut Layout,
    id: NodeId,
    text: &str,
    ranges: &[(usize, usize)],
    link: TextLink,
    (x, y): (i32, i32),
    size: FontSize,
) {
    for (line, &(from, to)) in ranges.iter().enumerate() {
        let start = max(from, link.start);
        let end = min(to, link.end);
        if start >= end {
            continue;
        }
        let left = measure_text(&text[from..start], size).0;
        let right = measure_text(&text[from..end], size).0;
        layout.nodes.push(LayoutNode {
            id,
            rect: Rect {
                x: x.saturating_add(left),
                y: y.saturating_add(line as i32 * size.line_height()),
                width: right.saturating_sub(left),
                height: size.line_height(),
            },
            kind: LayoutKind::QuietLink(link.action),
            text_lines: Vec::new(),
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn layout_node(
    node: &Node,
    x: i32,
    y: i32,
    width: i32,
    // Where the content area ends. Only a splash reads it: everything else
    // measures itself and lets the caller stop when the cursor runs past the
    // bottom, which is what keeps layout a downward pass.
    bottom: i32,
    depth: usize,
    metrics: &DisplayMetrics,
    prose: Face,
    layout: &mut Layout,
) -> i32 {
    if depth > MAX_LAYOUT_DEPTH || layout.nodes.len() >= MAX_LAYOUT_NODES {
        return y;
    }
    let width = max(0, width);
    match node {
        Node::Heading { id, text, level } => {
            // Short panels can use the title size for an interface heading.
            let level = if landscape::compact(metrics)
                && prose == Face::Text
                && measure_text(text, FontSize::Heading).0 > width
            {
                (*level).max(2)
            } else {
                *level
            };
            let size = FontSize::for_heading_level(level);
            let lines = wrap_text(text, width, size);
            let height = max(36, lines.len() as i32 * size.line_height());
            let runs = layout.runs.get(id).cloned().unwrap_or_default();
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height,
                },
                kind: LayoutKind::Heading(level),
                // A heading with runs keeps its node for the space it takes
                // and its level, and hands its words to the runs.
                text_lines: if runs.is_empty() { lines } else { Vec::new() },
            });
            if !runs.is_empty() {
                push_coloured_runs(
                    layout,
                    *id,
                    text,
                    &runs,
                    x,
                    y,
                    width,
                    size,
                    Face::Text,
                    |style| LayoutKind::ColouredHeading(level, style),
                );
            }
            y.saturating_add(height)
        }
        Node::Text { id, text, links } => {
            let line_height = FontSize::Body.line_height_in(prose).max(1);
            let visible_lines = if legacy_typography() && !flow_height_bound() {
                usize::MAX
            } else {
                usize::try_from(max(0, bottom.saturating_sub(y)) / line_height).unwrap_or(0)
            };
            let mut ranges = wrap_ranges(text, width, FontSize::Body, prose);
            if ranges.len() > visible_lines {
                note_cut_short();
                ranges.truncate(visible_lines);
            }
            let lines: Vec<String> = if ranges.is_empty() {
                if text.is_empty() && visible_lines > 0 {
                    vec![String::new()]
                } else {
                    Vec::new()
                }
            } else {
                ranges
                    .iter()
                    .map(|line| text[line.0..line.1].to_owned())
                    .collect()
            };
            let natural_height = max(MIN_TEXT_HEIGHT, lines.len() as i32 * line_height);
            let height = if legacy_typography() && !flow_height_bound() {
                natural_height
            } else {
                min(natural_height, max(0, bottom.saturating_sub(y)))
            };
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height,
                },
                kind: LayoutKind::Text,
                text_lines: lines,
            });
            // After the paragraph, so the hit test -- which reads the nodes
            // backwards, on the principle that what is drawn last is what the
            // finger touched -- finds a link before the page turn underneath
            // it. A run split across a line break becomes two rectangles, both
            // naming the same action, which is what a link that wraps should
            // feel like.
            for link in links.iter().take(MAX_TEXT_LINKS) {
                for (index, &(from, to)) in ranges.iter().enumerate() {
                    let start = max(from, link.start);
                    let end = min(to, link.end);
                    if start >= end || !text.is_char_boundary(start) || !text.is_char_boundary(end)
                    {
                        continue;
                    }
                    let before = measure_text_in(&text[from..start], FontSize::Body, prose).0;
                    let through = measure_text_in(&text[from..end], FontSize::Body, prose).0;
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: Rect {
                            x: x.saturating_add(before),
                            y: y.saturating_add(index as i32 * line_height),
                            width: through.saturating_sub(before),
                            height: line_height,
                        },
                        kind: LayoutKind::InlineLink(link.action),
                        text_lines: Vec::new(),
                    });
                }
            }
            y.saturating_add(height)
        }
        Node::RichText {
            id,
            text,
            spans,
            links,
            presentation,
            selection,
            formulae,
        } => {
            // Rich text is emitted as one node per styled run, so keep one
            // empty run carrying the paragraph's actual layout bounds. It
            // draws nothing, but lets diagnostics distinguish several runs
            // on one line from wrapped lines discarded at the height bound.
            let rich_text_limit = MAX_LAYOUT_NODES.saturating_sub(1);
            let (line_height, before, after, indent) = rich_text_spacing(*presentation, prose);
            let block = block_indent(*presentation, prose);
            // A monospaced paragraph is wrapped in the face its runs are
            // drawn in, not in the prose face. Wrapping in one face and
            // drawing in another is how a code block ends up a line longer or
            // shorter than the page it was fitted to: the two cannot disagree
            // if the wrap is done in the face that draws.
            let wrap_face = if presentation.monospaced {
                Face::Mono
            } else {
                prose
            };
            let (ranges, initial) = rich_text_lines(
                text,
                spans,
                formulae,
                *presentation,
                width,
                wrap_face,
                line_height,
                indent,
            );
            let visible_lines = if legacy_typography() && !flow_height_bound() {
                usize::MAX
            } else {
                usize::try_from(
                    max(
                        0,
                        bottom
                            .saturating_sub(y)
                            .saturating_sub(before)
                            .saturating_sub(after),
                    ) / line_height.max(1),
                )
                .unwrap_or(0)
            };
            if ranges.len() > visible_lines {
                note_cut_short();
            }
            let mut line_y = y.saturating_add(before);
            // Most of the paragraph up to its last link is links: every word
            // is a way in, and none is singled out by being underlined.
            let quiet = {
                let shown = &links[..links.len().min(MAX_TEXT_LINKS)];
                let reach = shown.iter().map(|link| link.end).max().unwrap_or(0);
                let linked: usize = shown
                    .iter()
                    .map(|link| link.end.saturating_sub(link.start))
                    .sum();
                let letters = text.get(..reach.min(text.len())).map_or(0, |head| {
                    head.chars().filter(|c| !c.is_whitespace()).count()
                });
                shown.len() >= 8 && linked * 3 >= letters * 2
            };
            let initial_rect = initial.filter(|_| visible_lines > 0).map(|initial| Rect {
                x: x.saturating_add(block),
                y: line_y,
                width: initial.width,
                height: line_height.saturating_mul(i32::try_from(initial.lines).unwrap_or(1)),
            });
            if let (Some(initial), Some(rect)) = (initial, initial_rect) {
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect,
                    kind: LayoutKind::Initial {
                        cap: initial.cap,
                        baseline: line_height
                            .saturating_mul(i32::try_from(initial.lines).unwrap_or(1) - 1)
                            .saturating_add(initial.ascent),
                    },
                    text_lines: vec![text[..initial.end].to_owned()],
                });
                // The letter is still the start of the text: a link that
                // begins with it can be followed from it, and a word that is
                // the letter alone can be held to select it. A word the
                // letter only begins is selected from the first line below.
                for link in links.iter().take(MAX_TEXT_LINKS) {
                    if link.start < initial.end && layout.nodes.len() < rich_text_limit {
                        layout.nodes.push(LayoutNode {
                            id: *id,
                            rect,
                            kind: LayoutKind::InlineLink(link.action),
                            text_lines: Vec::new(),
                        });
                    }
                }
                let standalone = !text[initial.end..]
                    .chars()
                    .next()
                    .is_some_and(char::is_alphanumeric);
                if let (Some(selection), true) = (selection, standalone) {
                    if layout.text_hits.len() < MAX_TEXT_HITS {
                        layout.text_hits.push((
                            rect,
                            TextHit {
                                context: selection.context,
                                start: selection.offset,
                                end: selection
                                    .offset
                                    .saturating_add(u32::try_from(initial.end).unwrap_or(0)),
                            },
                        ));
                    }
                }
            }
            // Keep one logical range for both halves of a hyphenated word.
            // The rectangles remain on their own lines.
            let mut words = text.unicode_word_indices().peekable();
            let turned = presentation
                .right_to_left
                .unwrap_or_else(|| from_right::reads_from_right(text));
            for (line_index, &(from, to)) in ranges.iter().take(visible_lines).enumerate() {
                if layout.nodes.len() >= rich_text_limit {
                    break;
                }
                let line = &text[from..to];
                // A word broken at the end of the line carries its hyphen,
                // which is drawn after the last run and counted in the line.
                let hyphen = if line_index + 1 < ranges.len()
                    && balance::hyphenated_at(text, to, presentation.wrapping.language())
                {
                    measure_text_in("-", FontSize::Body, prose).0
                } else {
                    0
                };
                let line_width = measure_rich_range(
                    text,
                    from,
                    to,
                    FontSize::Body,
                    prose,
                    spans,
                    formulae,
                    line_height,
                )
                .saturating_add(hyphen);
                // An initial stands in for the first-line indent: the letter
                // is what marks the paragraph's start.
                let first_indent = if line_index == 0 && initial.is_none() {
                    indent
                } else {
                    0
                };
                let beside = initial
                    .filter(|initial| line_index < initial.lines)
                    .map_or(0, |initial| initial.width);
                let first_indent = first_indent.saturating_add(block).saturating_add(beside);
                let available = width.saturating_sub(first_indent.max(0));
                let aligned = match presentation.alignment {
                    ParagraphAlignment::Center => (available - line_width).max(0) / 2,
                    ParagraphAlignment::End => (available - line_width).max(0),
                    ParagraphAlignment::Start | ParagraphAlignment::Justify => 0,
                };
                let line_x = x.saturating_add(first_indent).saturating_add(aligned);
                let mut cursor = from;
                let mut run_x = line_x;
                // Where each run of this line went, so a link or a word held
                // to select it is found where its letters were drawn. Each
                // run is drawn on its own, so the space a face kerns across a
                // run boundary when it measures the whole line is not on the
                // panel, and a target measured over the whole line drifted off
                // its word by that much for every run before it.
                let first_node = layout.nodes.len();
                let mut placed: Vec<PlacedRun> = Vec::new();
                while cursor < to {
                    // Every slice below is by byte, and a paper is full of
                    // characters that take more than one of them. An offset
                    // that landed inside a "\u{3c0}" would take the whole
                    // application down with it, which on a reader means the
                    // panel going back to the stock software mid-sentence, so
                    // a stray offset walks forward to the next character
                    // instead of being trusted.
                    if !text.is_char_boundary(cursor) {
                        let Some(next) = (cursor..to).find(|at| text.is_char_boundary(*at)) else {
                            break;
                        };
                        cursor = next;
                        continue;
                    }
                    // A formula is drawn, not written, so it leaves the run
                    // machinery entirely: it takes its own width on the line
                    // and the words standing in for it are skipped over.
                    // Only while there is a node left to draw it with. Out of
                    // nodes, the formula falls through to the run machinery
                    // below and is set as the words it was written as, which
                    // is how it reads without a picture anywhere else. Skipping
                    // it here instead would take the mathematics off the page
                    // and leave the sentence with a hole in it.
                    if let Some(formula) = formula_at(cursor, formulae)
                        .filter(|_| layout.nodes.len().saturating_add(2) < MAX_LAYOUT_NODES)
                    {
                        let end = formula.end.min(to).max(cursor + 1);
                        if formula.start == cursor {
                            let (drawn_width, drawn_height) =
                                inline_formula_size(formula, line_height, prose);
                            // A single long formula can exceed the entire
                            // column. Scale the image uniformly inside it.
                            let room = (x + width - run_x).max(1);
                            let (drawn_width, drawn_height) = if drawn_width > room {
                                (
                                    room,
                                    (drawn_height.saturating_mul(room) / drawn_width).max(1),
                                )
                            } else {
                                (drawn_width, drawn_height)
                            };
                            // Centred on the line rather than sat on its top,
                            // because a formula is read against the middle of
                            // the letters beside it and a tall one has to
                            // stand out of the line evenly at both ends.
                            layout.nodes.push(LayoutNode {
                                id: *id,
                                rect: Rect {
                                    x: run_x,
                                    y: line_y + (line_height - drawn_height) / 2,
                                    width: drawn_width,
                                    height: drawn_height,
                                },
                                kind: LayoutKind::Picture(formula.handle),
                                text_lines: Vec::new(),
                            });
                            placed.push(PlacedRun {
                                extra: 0,
                                start: cursor,
                                end,
                                x: run_x,
                                width: drawn_width,
                                styled: None,
                            });
                            run_x = run_x.saturating_add(drawn_width);
                        }
                        cursor = end;
                        continue;
                    }
                    let (mut end, mut styled) = rich_run_at(cursor, to, spans);
                    // Never run a styled run across the start of a formula:
                    // the formula has to be reached at its own offset for the
                    // branch above to see it.
                    if let Some(next) = formulae
                        .iter()
                        .take(MAX_INLINE_FORMULAE)
                        .map(|formula| formula.start)
                        .filter(|start| *start > cursor && *start < end)
                        .min()
                    {
                        end = next;
                    }
                    if end <= cursor || end > to || !text.is_char_boundary(end) {
                        end = text[cursor..to]
                            .char_indices()
                            .nth(1)
                            .map_or(to, |(offset, _)| cursor + offset);
                    }
                    // One node per styled run per line. A block carrying the
                    // permitted number of runs would otherwise spend the whole
                    // page's node budget inside this one paragraph, and every
                    // block after it would be dropped without a word. The rest
                    // of the line goes out as a single plain run instead, which
                    // loses emphasis rather than losing the book.
                    if layout.nodes.len().saturating_add(2) >= MAX_LAYOUT_NODES {
                        end = to;
                        styled = TextPresentation::default();
                    }
                    // A paragraph set in the fixed-advance face resolves to a
                    // code run here, once, so measurement and painting read the
                    // same request instead of each deciding again what the
                    // paragraph meant. A run marked as code inside an ordinary
                    // paragraph arrives already marked.
                    if presentation.monospaced {
                        styled.code = true;
                    }
                    let run_face = if styled.code { Face::Mono } else { prose };
                    let run = &text[cursor..end];
                    let run_width = measure_run_in(run, FontSize::Body, run_face, styled);
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: Rect {
                            x: run_x,
                            y: line_y,
                            width: run_width,
                            height: line_height,
                        },
                        kind: LayoutKind::RichText(styled),
                        text_lines: vec![if turned {
                            from_right::within(run)
                        } else {
                            run.to_owned()
                        }],
                    });
                    placed.push(PlacedRun {
                        extra: 0,
                        start: cursor,
                        end,
                        x: run_x,
                        width: run_width,
                        styled: Some(styled),
                    });
                    run_x = run_x.saturating_add(run_width);
                    cursor = end;
                }
                let flows_on = ranges
                    .get(line_index + 1)
                    .map_or(presentation.continues, |&(next, _)| {
                        !text[to..next].chars().any(is_line_separator)
                    });
                if presentation.alignment == ParagraphAlignment::Justify && flows_on {
                    let used = run_x.saturating_sub(line_x).saturating_add(hyphen);
                    justify_runs(
                        line,
                        from,
                        available.saturating_sub(used),
                        prose,
                        &mut placed,
                        &mut layout.nodes[first_node..],
                    );
                }
                if hyphen > 0 {
                    if let Some(node) = layout.nodes.last_mut().filter(|node| {
                        node.id == *id
                            && node.rect.y == line_y
                            && matches!(
                                node.kind,
                                LayoutKind::RichText(_) | LayoutKind::JustifiedText(..)
                            )
                    }) {
                        if let Some(drawn) = node.text_lines.first_mut() {
                            drawn.push('-');
                            node.rect.width = node.rect.width.saturating_add(hyphen);
                        }
                    }
                }
                // The room a line from right to left has on its own side, and
                // the indent of its first line, are at the right.
                let edge = turned.then(|| match presentation.alignment {
                    ParagraphAlignment::Start | ParagraphAlignment::Justify => {
                        x.saturating_add(width).saturating_sub(first_indent.max(0))
                    }
                    ParagraphAlignment::Center => line_x.saturating_add(line_width),
                    ParagraphAlignment::End => x.saturating_add(line_width),
                });
                if let Some(edge) = edge {
                    from_right::turn(line_x, edge, &mut placed, &mut layout.nodes[first_node..]);
                }
                let x_at = |offset: usize| match edge {
                    Some(edge) => from_right::placed_x(text, &placed, edge, offset, prose),
                    None => placed_x(text, &placed, line_x, offset, prose),
                };
                for link in links.iter().take(MAX_TEXT_LINKS) {
                    if layout.nodes.len() >= rich_text_limit {
                        break;
                    }
                    let start = max(from, link.start);
                    let end = min(to, link.end);
                    if start < end && text.is_char_boundary(start) && text.is_char_boundary(end) {
                        // Found the way the line is set, not the way it was
                        // written: a formula earlier on the line takes the width
                        // of its picture, and measuring the words it stands for
                        // instead puts every target after it in the wrong place.
                        let (start, end) = (x_at(start), x_at(end));
                        let (left, right) = (min(start, end), max(start, end));
                        layout.nodes.push(LayoutNode {
                            id: *id,
                            rect: Rect {
                                x: left,
                                y: line_y,
                                width: right.saturating_sub(left),
                                height: line_height,
                            },
                            kind: if quiet {
                                LayoutKind::QuietLink(link.action)
                            } else {
                                LayoutKind::InlineLink(link.action)
                            },
                            text_lines: Vec::new(),
                        });
                    }
                }
                if let Some(selection) = selection {
                    // The word the initial begins, on the first line beside
                    // it: held, it selects the whole word, initial included.
                    let continued = initial_rect.filter(|_| {
                        line_index == 0 && initial.is_some_and(|initial| initial.end == from)
                    });
                    for (relative, word) in line.unicode_word_indices() {
                        if layout.text_hits.len() >= MAX_TEXT_HITS {
                            break;
                        }
                        let joined = continued.filter(|_| relative == 0);
                        let start = if joined.is_some() {
                            0
                        } else {
                            from.saturating_add(relative)
                        };
                        let end = from.saturating_add(relative).saturating_add(word.len());
                        let mut selection_range = (start, end);
                        if presentation.wrapping.language().is_some()
                            && (relative == 0 || end == to)
                        {
                            while words
                                .peek()
                                .is_some_and(|(at, word)| at + word.len() <= start)
                            {
                                words.next();
                            }
                            if let Some(&(at, whole)) = words.peek() {
                                if at <= start && end <= at + whole.len() {
                                    selection_range = (at, at + whole.len());
                                }
                            }
                        }
                        let (Ok(start_offset), Ok(end_offset)) = (
                            u32::try_from(selection_range.0),
                            u32::try_from(selection_range.1),
                        ) else {
                            continue;
                        };
                        let left = joined.map_or_else(|| x_at(start.max(from)), |rect| rect.x);
                        let right = x_at(end);
                        layout.text_hits.push((
                            Rect {
                                x: min(left, right),
                                y: line_y,
                                width: if edge.is_some() {
                                    left.saturating_sub(right).max(1)
                                } else {
                                    right.saturating_sub(left).max(1)
                                },
                                height: line_height,
                            },
                            TextHit {
                                context: selection.context,
                                start: selection.offset.saturating_add(start_offset),
                                end: selection.offset.saturating_add(end_offset),
                            },
                        ));
                    }
                }
                line_y = line_y.saturating_add(line_height);
            }
            // A paragraph shorter than its initial still makes room for all of
            // the letter, or the next paragraph would be set over its foot.
            if let Some(initial) = initial.filter(|_| visible_lines > 0) {
                let lines = i32::try_from(initial.lines.min(visible_lines)).unwrap_or(1);
                line_y = line_y.max(
                    y.saturating_add(before)
                        .saturating_add(line_height.saturating_mul(lines)),
                );
            }
            let end = if legacy_typography() && !flow_height_bound() {
                line_y.saturating_add(after)
            } else {
                min(line_y.saturating_add(after), bottom)
            };
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height: end.saturating_sub(y),
                },
                kind: LayoutKind::RichText(TextPresentation::default()),
                text_lines: Vec::new(),
            });
            end
        }
        Node::Secondary { id, text } => {
            // Measured at its own size, and with no minimum height. The floor
            // in MIN_TEXT_HEIGHT is there so a control is never smaller than a
            // finger; metadata is not touched, and applying it puts a blank
            // line between a caption and the thing it captions.
            let lines = wrap_text(text, width, FontSize::Note);
            let height = lines.len() as i32 * FontSize::Note.line_height();
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height,
                },
                kind: LayoutKind::Secondary,
                text_lines: lines,
            });
            y.saturating_add(height)
        }
        // When the title itself is the destination, keep its value alongside
        // it. A trailing action would repeat the title and hide the value.
        Node::Section {
            id,
            title,
            value: Some(value),
            link: Some(link),
        } if !title.is_empty() && link.label == *title => {
            let text = format!("{title} · {value}");
            let size = FontSize::Note;
            let ranges = wrap_ranges(&text, width, size, Face::Text);
            let height = ranges.len() as i32 * size.line_height();
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height,
                },
                kind: LayoutKind::Secondary,
                text_lines: ranges
                    .iter()
                    .map(|&(from, to)| text[from..to].to_owned())
                    .collect(),
            });
            place_source_link(
                layout,
                *id,
                &text,
                &ranges,
                TextLink {
                    action: link.action,
                    start: 0,
                    end: title.len(),
                },
                (x, y),
                size,
            );
            y.saturating_add(height)
        }
        Node::Section {
            id,
            title,
            value,
            link,
        } => {
            let lead = section_lead(metrics);
            let trail = metrics.space(Space::Tight);
            let line = FontSize::Caption.line_height();
            let gap = metrics.space(Space::Tight);
            // The value is measured first and the title clamped against what
            // is left, so a long name gives up its own hairline rather than
            // pushing a total off the right margin.
            let trailing = link
                .as_ref()
                .map(|link| one_line(&link.label, width / 2, FontSize::Caption))
                .or_else(|| {
                    value.as_ref().map(|value| {
                        one_line(
                            value,
                            if legacy_typography() {
                                width
                            } else {
                                width / 2
                            },
                            FontSize::Caption,
                        )
                    })
                });
            let trailing_width = trailing
                .as_ref()
                .map_or(0, |value| measure_text(value, FontSize::Caption).0);
            let reserved = trailing_width
                .saturating_add(if trailing_width > 0 { gap } else { 0 })
                .saturating_add(gap)
                .saturating_add(metrics.tenth_mm(MIN_SECTION_RULE_TENTH_MM));
            let title = one_line(
                title,
                max(0, width.saturating_sub(reserved)),
                FontSize::Caption,
            );
            let mut text_lines = vec![title];
            if link.is_none() {
                if let Some(value) = &trailing {
                    text_lines.push(value.clone());
                }
            }
            let section_width = if link.is_some() {
                width.saturating_sub(trailing_width).saturating_sub(gap)
            } else {
                width
            };
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y: y.saturating_add(lead),
                    width: section_width,
                    height: line,
                },
                kind: LayoutKind::Section,
                text_lines,
            });
            if let Some(link) = link {
                let target_width = trailing_width.max(metrics.touch_target_minimum());
                let target_height = line.max(metrics.touch_target_minimum());
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x: x.saturating_add(width).saturating_sub(target_width),
                        y: y.saturating_add(lead),
                        width: target_width,
                        height: target_height,
                    },
                    kind: LayoutKind::SectionLink(link.action),
                    text_lines: vec![trailing.unwrap_or_default()],
                });
            }
            y.saturating_add(lead)
                .saturating_add(if link.is_some() {
                    line.max(metrics.touch_target_minimum())
                } else {
                    line
                })
                .saturating_add(trail)
        }
        Node::Quote {
            id,
            depth,
            role,
            text,
            fold,
        } => {
            // A command answers nothing, so it has no depth to show.
            let depth = if *role == QuoteRole::Command {
                0
            } else {
                (*depth).min(MAX_QUOTE_DEPTH)
            };
            let (offset, full_width) = quote_offsets(metrics, width, depth);
            let text_x = x.saturating_add(offset);
            let size = role.size();
            let face = role.face(prose);
            // Only a byline folds, and only a byline gives up room for the
            // mark. A body that shortened its measure to leave space for a
            // control it does not have would ragged the whole comment.
            let fold = match role {
                QuoteRole::Byline => *fold,
                QuoteRole::Body | QuoteRole::Command => None,
            };
            let mark = fold.map_or(0, |_| fold_mark_width(metrics));
            let inset = if *role == QuoteRole::Command {
                command_inset(metrics).0
            } else {
                0
            };
            let text_width = max(1, full_width - mark - 2 * inset);
            let lines = if *role == QuoteRole::Command {
                wrap_command(text, text_width, size)
            } else {
                wrap_text_in(text, text_width, size, face)
            };
            // A byline is one short line and is allowed to be shorter than a
            // finger: it is not a control, and forcing it to the minimum text
            // height is what put a comment's author a whole blank line away
            // from the comment.
            let measured = lines.len() as i32 * size.line_height_in(face);
            let height = match role {
                QuoteRole::Body => max(MIN_TEXT_HEIGHT, measured),
                QuoteRole::Byline => byline_height(measured, metrics),
                QuoteRole::Command => command_height(measured, metrics),
            };
            let runs = layout.runs.get(id).cloned().unwrap_or_default();
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x: text_x,
                    y,
                    // The whole column, even when the words were fitted to
                    // less of it. The band a byline is drawn on has to reach
                    // the fold mark at the far edge, or the mark floats on
                    // bare paper next to a grey strip and reads as belonging
                    // to neither. The lines were already wrapped, so a wider
                    // rectangle moves nothing.
                    width: full_width,
                    height,
                },
                kind: LayoutKind::Quote(depth, *role),
                // A quote with runs keeps its node for its depth rules and
                // gives up its words, which the runs draw over it.
                text_lines: if runs.is_empty() { lines } else { Vec::new() },
            });
            if !runs.is_empty() {
                let top = match role {
                    QuoteRole::Byline => metrics.space(Space::Tight),
                    QuoteRole::Body | QuoteRole::Command => 0,
                };
                push_coloured_runs(
                    layout,
                    *id,
                    text,
                    &runs,
                    text_x.saturating_add(inset),
                    y.saturating_add(top),
                    text_width,
                    size,
                    face,
                    |style| LayoutKind::ColouredQuoteText(*role, style),
                );
            }
            if let Some(fold) = fold {
                // The whole strip, not just the mark. A ten-point plus sign is
                // not something a finger can be asked to find on a panel this
                // size, and the byline is already a band the reader can see.
                // Pushed after the quote so it is drawn over the tint and hit
                // before it.
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x: text_x,
                        y,
                        width: full_width,
                        height,
                    },
                    kind: LayoutKind::QuoteFold(fold.action, fold.collapsed),
                    // A bare figure beside the plus, not "12 replies": the
                    // words would be four times as wide as the number and
                    // would have to be taken out of the byline, and "+12"
                    // beside a fold is not something a reader has to be told.
                    text_lines: if fold.collapsed && fold.hidden > 0 {
                        vec![fold.hidden.to_string()]
                    } else {
                        Vec::new()
                    },
                });
            }
            y.saturating_add(height)
        }
        Node::Button {
            id,
            action,
            label,
            state,
            emphasis,
        } => {
            // A control is never smaller than a finger, by construction. The
            // author never gets to choose a height at all.
            let finger = max(
                metrics.touch_target_minimum(),
                metrics.touch_target_default(),
            );
            let legacy = legacy_typography();
            let padding = if legacy {
                16
            } else {
                metrics.tenth_mm(BUTTON_HORIZONTAL_PADDING_TENTH_MM)
            };
            // Inline actions take only the width of their label, with the
            // same minimum touch dimensions as a boxed control.
            let inline = *emphasis == Emphasis::Inline;
            let button_width = if *emphasis == Emphasis::CompactPrimary {
                measure_text(label, FontSize::Body)
                    .0
                    .saturating_add(padding.saturating_mul(2))
                    .max(finger)
                    .min(width)
            } else if inline {
                measure_text(label, FontSize::Body).0.max(finger).min(width)
            } else {
                width
            };
            let button_x = x;
            let lines = wrap_text(
                label,
                if inline {
                    button_width
                } else {
                    button_width.saturating_sub(padding.saturating_mul(2))
                },
                FontSize::Body,
            );
            // Tall enough for the words on it. A finger is the floor, not the
            // ceiling: at the larger reader text settings a two word label
            // beside another control wraps, and a button drawn one line tall
            // around two lines of text is a screen the renderer refuses
            // outright, so the whole panel went blank rather than one label
            // being a little taller than its neighbour.
            // Exactly what the words need, and never less than a finger. No
            // padding on top of that: a button that grew by a few pixels on
            // every screen would take the room something else had already
            // been measured into, which on a board game is the board.
            let wrapped =
                i32::try_from(lines.len()).unwrap_or(1).max(1) * FontSize::Body.line_height();
            let height = max(finger, wrapped);
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x: button_x,
                    y,
                    width: button_width,
                    height,
                },
                kind: LayoutKind::Button(*action, *state, *emphasis),
                text_lines: lines,
            });
            y.saturating_add(height)
        }
        Node::Field {
            id,
            action,
            value,
            placeholder,
            clear,
            label,
            hint,
            error,
            kind,
        } => {
            let height = max(
                metrics.touch_target_minimum(),
                metrics.touch_target_default(),
            );
            let inset = metrics.space(Space::Small);
            let caption = FontSize::Caption.line_height();
            let tight = metrics.space(Space::Tight);
            let mut y = y;
            if let Some(label) = label.as_deref().filter(|label| !label.is_empty()) {
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x,
                        y,
                        width,
                        height: caption,
                    },
                    kind: LayoutKind::FieldLabel,
                    text_lines: vec![one_line(label, width, FontSize::Caption)],
                });
                y = y.saturating_add(caption).saturating_add(tight);
            }
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height,
                },
                kind: LayoutKind::Field(*action, error.is_some()),
                text_lines: Vec::new(),
            });
            // The cross is a control in its own right and must clear a finger,
            // so it takes a square the height of the field rather than the
            // caption-sized chip a tile badge gets away with.
            let clear_width = if clear.is_some() { height } else { 0 };
            let text_width = max_i32(1, width - inset * 2 - clear_width);
            let empty = value.is_empty();
            let shown = if empty { placeholder } else { value };
            let line = FontSize::Body.line_height();
            let value_rect = Rect {
                x: x + inset,
                y: y + (height - line) / 2,
                width: text_width,
                height: line,
            };
            if *kind == FieldKind::Secret && !empty {
                // Dots rather than the characters, and only as many as fit,
                // so the length of a token shows without the token. Drawn as
                // marks rather than set as a bullet character, so the mask
                // does not depend on what the installed face happens to hold.
                let fits = text_width / secret_dot_pitch(metrics).max(1);
                let dots = value
                    .chars()
                    .count()
                    .min(usize::try_from(fits).unwrap_or(0));
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: value_rect,
                    kind: LayoutKind::FieldSecret(u16::try_from(dots).unwrap_or(u16::MAX)),
                    text_lines: Vec::new(),
                });
            } else {
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: value_rect,
                    kind: LayoutKind::FieldValue(empty),
                    text_lines: vec![one_line(shown, text_width, FontSize::Body)],
                });
            }
            if let Some(clear) = clear {
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x: x + width - height,
                        y,
                        width: height,
                        height,
                    },
                    kind: LayoutKind::FieldClear(*clear),
                    text_lines: Vec::new(),
                });
            }
            let mut y = y.saturating_add(height);
            let shown_note = error
                .as_deref()
                .filter(|error| !error.is_empty())
                .map(|error| (error, true))
                .or_else(|| {
                    hint.as_deref()
                        .filter(|hint| !hint.is_empty())
                        .map(|hint| (hint, false))
                });
            let lines = field_note_lines(hint.as_deref(), error.as_deref(), width);
            if lines > 0 {
                let (text, is_error) = shown_note.unwrap_or_default();
                y = y.saturating_add(tight);
                let height = i32::try_from(lines).unwrap_or(1) * caption;
                let wrapped = wrap_text(text, width, FontSize::Caption);
                let text_lines = if wrapped.len() <= lines {
                    wrapped
                } else {
                    wrap_text(
                        &clamp_lines(text, width, FontSize::Caption, lines),
                        width,
                        FontSize::Caption,
                    )
                    .into_iter()
                    .take(lines)
                    .collect()
                };
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x,
                        y,
                        width,
                        height,
                    },
                    kind: LayoutKind::FieldNote(is_error),
                    text_lines,
                });
                y = y.saturating_add(height);
            }
            y
        }
        Node::Chips { id, chips } => {
            let gap = metrics.space(Space::Tight);
            // A chip is a control, so it is never shorter than a finger. That
            // is also why a run of them is capped: sixteen at this height is
            // already four rows on the Clara.
            let height = max(
                metrics.touch_target_minimum(),
                metrics.touch_target_default(),
            );
            let pad = metrics.space(Space::Small);
            let index = layout.nodes.len();
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height: 0,
                },
                kind: LayoutKind::Spacer,
                text_lines: Vec::new(),
            });
            // Inside a band slot a run of chips is one choice among a few, the
            // segmented control of both phone platforms: one row, every
            // segment the same width, the chosen one inverted. Equal widths
            // are what make it read as a single control with a current value
            // rather than as tags that happen to sit together. Only when every
            // label fits its share; otherwise the run wraps as it always has,
            // because a truncated option is not one anybody can choose.
            let shown = chips.len().min(MAX_CHIPS);
            if in_band_slot() && (2..=MAX_SEGMENTS).contains(&shown) {
                let gap = metrics.space(Space::Small);
                let count = shown as i32;
                let each = width.saturating_sub(gap * (count - 1)) / count;
                let fits = each >= metrics.touch_target_minimum()
                    && chips
                        .iter()
                        .take(shown)
                        .all(|chip| chip_label_width(&chip.label) + pad * 2 <= each);
                if fits {
                    for (position, chip) in chips.iter().take(shown).enumerate() {
                        if layout.nodes.len() >= MAX_LAYOUT_NODES {
                            break;
                        }
                        let segment_x = x + (each + gap) * position as i32;
                        // The last segment takes the rounding, so the row
                        // always ends exactly at the slot's edge.
                        let segment_width = if position + 1 == shown {
                            x + width - segment_x
                        } else {
                            each
                        };
                        layout.nodes.push(LayoutNode {
                            id: *id,
                            rect: Rect {
                                x: segment_x,
                                y,
                                width: segment_width,
                                height,
                            },
                            kind: LayoutKind::Chip(chip.action, chip.selected),
                            text_lines: vec![chip.label.clone()],
                        });
                    }
                    layout.nodes[index].rect.height = height;
                    return y.saturating_add(height);
                }
            }
            let mut cursor_x = x;
            let mut cursor_y = y;
            let mut rows = 1;
            for chip in chips.iter().take(MAX_CHIPS) {
                if layout.nodes.len() >= MAX_LAYOUT_NODES {
                    break;
                }
                let label = one_line(&chip.label, max_i32(1, width - pad * 2), FontSize::Caption);
                let chip_width = (chip_label_width(&label) + pad * 2).min(width);
                // Wrapped by the renderer, which is the whole point: an
                // application that had to place these itself would be choosing
                // coordinates, and a subject cloud is exactly the content whose
                // width nobody can predict.
                if cursor_x > x && cursor_x + chip_width > x + width {
                    cursor_x = x;
                    cursor_y = cursor_y.saturating_add(height + gap);
                    rows += 1;
                }
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x: cursor_x,
                        y: cursor_y,
                        width: chip_width,
                        height,
                    },
                    kind: LayoutKind::Chip(chip.action, chip.selected),
                    text_lines: vec![label],
                });
                cursor_x = cursor_x.saturating_add(chip_width + gap);
            }
            let total = rows * height + (rows - 1) * gap;
            layout.nodes[index].rect.height = total;
            y.saturating_add(total)
        }
        Node::Tabs { id, tabs, selected } => {
            let shown = tabs.len().min(MAX_TABS);
            if shown == 0 {
                return y;
            }
            let height = max(
                metrics.touch_target_minimum(),
                metrics.touch_target_default(),
            );
            let rule = metrics.rule_thickness();
            let current = if *selected < shown { *selected } else { 0 };
            let each = width / shown as i32;
            for (position, tab) in tabs.iter().take(shown).enumerate() {
                if layout.nodes.len() >= MAX_LAYOUT_NODES {
                    break;
                }
                // The last tab takes the rounding remainder so the strip always
                // sums to the panel width, exactly as a band's last fill slot
                // does.
                let tab_x = x + each * position as i32;
                let tab_width = if position + 1 == shown {
                    x + width - tab_x
                } else {
                    each
                };
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x: tab_x,
                        y,
                        width: tab_width,
                        height,
                    },
                    kind: LayoutKind::Tab(tab.action, position == current),
                    text_lines: vec![one_line(
                        &tab.label,
                        max_i32(1, tab_width - metrics.space(Space::Tight) * 2),
                        FontSize::Caption,
                    )],
                });
            }
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y: y.saturating_add(height),
                    width,
                    height: rule,
                },
                kind: LayoutKind::TabRule,
                text_lines: Vec::new(),
            });
            y.saturating_add(height + rule)
        }
        Node::Card { id, children } => {
            let index = layout.nodes.len();
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height: 0,
                },
                kind: LayoutKind::Card,
                text_lines: Vec::new(),
            });
            let padding = metrics.space(Space::Small);
            let inner_gap = metrics.space(Space::Tight);
            let mut cursor = y.saturating_add(padding);
            let child_width = width.saturating_sub(2 * padding);
            for (position, child) in children.iter().enumerate() {
                if layout.nodes.len() >= MAX_LAYOUT_NODES {
                    break;
                }
                let child_bottom = flow_node_bottom(
                    child,
                    &children[position + 1..],
                    x.saturating_add(padding),
                    child_width,
                    bottom,
                    metrics,
                    prose,
                    inner_gap,
                    layout.book_margins,
                    false,
                );
                cursor = with_flow_height_bound(child_bottom < bottom, || {
                    layout_flow_node(
                        child,
                        x.saturating_add(padding),
                        cursor,
                        child_width,
                        child_bottom,
                        depth + 1,
                        metrics,
                        prose,
                        layout,
                    )
                })
                .saturating_add(inner_gap);
            }
            let height = max(
                2 * padding,
                cursor.saturating_sub(y).saturating_add(inner_gap),
            );
            layout.nodes[index].rect.height = height;
            y.saturating_add(height)
        }
        Node::Band { id, align, slots } => {
            let slots = &slots[..min(slots.len(), MAX_BAND_SLOTS)];
            if slots.is_empty() {
                return y;
            }
            let index = layout.nodes.len();
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height: 0,
                },
                kind: LayoutKind::Band,
                text_lines: Vec::new(),
            });
            let gap = metrics.space(Space::Small);
            let count = slots.len() as i32;
            let available = max(0, width.saturating_sub(gap.saturating_mul(count - 1)));

            // Natural and fixed slots are served first and the fills divide
            // what survives. That order is the whole reason this node exists:
            // it is what lets a title give way to its own count rather than
            // pushing the count off the margin.
            let mut widths = vec![0; slots.len()];
            let mut fills = Vec::new();
            let mut taken: i32 = 0;
            for (slot_index, slot) in slots.iter().enumerate() {
                let measured = match slot.width {
                    SlotWidth::Fixed(tenths) => min(available, metrics.tenth_mm(i32::from(tenths))),
                    SlotWidth::Natural => {
                        // The widest line in the column, since a column is only
                        // as narrow as its longest unbreakable member.
                        let widest = slot
                            .nodes
                            .iter()
                            .map(|node| intrinsic_width(node, available, metrics, prose))
                            .max()
                            .unwrap_or(0);
                        min(available, widest)
                    }
                    SlotWidth::Fill => {
                        fills.push(slot_index);
                        continue;
                    }
                };
                widths[slot_index] = measured;
                taken = taken.saturating_add(measured);
            }
            let remainder = max(0, available.saturating_sub(taken));
            if !fills.is_empty() {
                let share = remainder / fills.len() as i32;
                let mut handed = 0;
                for (nth, &slot_index) in fills.iter().enumerate() {
                    // The last fill takes the rounding, so two columns always
                    // add up to the panel rather than leaving a stray pixel.
                    widths[slot_index] = if nth + 1 == fills.len() {
                        remainder.saturating_sub(handed)
                    } else {
                        share
                    };
                    handed = handed.saturating_add(share);
                }
            }

            // The floor guards the fills and only the fills. A natural slot
            // holding the word "32" is two characters wide because that is
            // what it asked for, and stacking the band around it would be the
            // node second-guessing a measurement it was given. A fill is where
            // prose ends up, and prose below twelve millimetres is a ladder of
            // fragments.
            let minimum = metrics.tenth_mm(MIN_BAND_SLOT_TENTH_MM);
            // Inline actions only occupy their label and touch target. In a
            // narrow column let a longer label borrow unused space from its
            // neighbours before wrapping a single word.
            if landscape::compact(metrics) && fills.len() == slots.len() && slots.len() > 1 {
                let needed: Option<Vec<_>> = slots
                    .iter()
                    .map(|slot| match slot.nodes.as_slice() {
                        [Node::Button {
                            label,
                            emphasis: Emphasis::Inline,
                            ..
                        }] => Some(
                            measure_text(label, FontSize::Body)
                                .0
                                .max(minimum)
                                .max(metrics.touch_target_default()),
                        ),
                        _ => None,
                    })
                    .collect();
                if let Some(needed) = needed {
                    widths = shared_slot_widths(&needed, available);
                }
            }
            let stacked =
                taken > available || fills.iter().any(|&slot_index| widths[slot_index] < minimum);
            let mut cursor = y;
            if stacked {
                for slot in slots {
                    for (position, node) in slot.nodes.iter().enumerate() {
                        if layout.nodes.len() >= MAX_LAYOUT_NODES {
                            break;
                        }
                        let node_bottom = flow_node_bottom(
                            node,
                            &slot.nodes[position + 1..],
                            x,
                            width,
                            bottom,
                            metrics,
                            prose,
                            gap,
                            layout.book_margins,
                            false,
                        );
                        cursor = with_flow_height_bound(node_bottom < bottom, || {
                            with_band_slot(|| {
                                layout_flow_node(
                                    node,
                                    x,
                                    cursor,
                                    width,
                                    node_bottom,
                                    depth + 1,
                                    metrics,
                                    prose,
                                    layout,
                                )
                            })
                        });
                    }
                }
            } else {
                let mut slot_x = x;
                let mut placed = Vec::with_capacity(slots.len());
                for (slot_index, slot) in slots.iter().enumerate() {
                    if layout.nodes.len() >= MAX_LAYOUT_NODES {
                        break;
                    }
                    let first = layout.nodes.len();
                    let mut end = y;
                    for (position, node) in slot.nodes.iter().enumerate() {
                        if layout.nodes.len() >= MAX_LAYOUT_NODES {
                            break;
                        }
                        let node_bottom = flow_node_bottom(
                            node,
                            &slot.nodes[position + 1..],
                            slot_x,
                            widths[slot_index],
                            bottom,
                            metrics,
                            prose,
                            gap,
                            layout.book_margins,
                            false,
                        );
                        end = with_flow_height_bound(node_bottom < bottom, || {
                            with_band_slot(|| {
                                layout_flow_node(
                                    node,
                                    slot_x,
                                    end,
                                    widths[slot_index],
                                    node_bottom,
                                    depth + 1,
                                    metrics,
                                    prose,
                                    layout,
                                )
                            })
                        });
                    }
                    placed.push((first, layout.nodes.len(), end.saturating_sub(y)));
                    cursor = max(cursor, end);
                    slot_x = slot_x
                        .saturating_add(widths[slot_index])
                        .saturating_add(gap);
                }
                // Cross-axis alignment is applied afterwards by shifting the
                // nodes each slot produced. Measuring twice to find the tallest
                // first would mean laying every slot out twice, and layout runs
                // on every repaint.
                let tallest = placed
                    .iter()
                    .map(|(_, _, height)| *height)
                    .max()
                    .unwrap_or(0);
                if *align != BandAlign::Top {
                    for (first, last, height) in placed {
                        let slack = tallest.saturating_sub(height);
                        let offset = match align {
                            BandAlign::Top => 0,
                            BandAlign::Middle => slack / 2,
                            BandAlign::Bottom => slack,
                        };
                        if offset == 0 {
                            continue;
                        }
                        for node in &mut layout.nodes[first..last] {
                            node.rect.y = node.rect.y.saturating_add(offset);
                        }
                    }
                }
            }
            let height = cursor.saturating_sub(y);
            layout.nodes[index].rect.height = height;
            y.saturating_add(height)
        }
        Node::Table { id, rows, weights } => {
            let rows = &rows[..min(rows.len(), MAX_TABLE_ROWS)];
            let columns = min(
                rows.iter().map(|row| row.cells.len()).max().unwrap_or(0),
                MAX_TABLE_COLUMNS,
            );
            if columns == 0 {
                return y;
            }
            // A column is only told apart from the next one by the space
            // between them, so the gap has to be wider than a word space or
            // two columns of prose read as one ragged paragraph.
            let gap = metrics.space(Space::Small);
            let size = FontSize::Body;
            let line = size.line_height_in(prose);
            let between = gap.saturating_mul(i32::try_from(columns).unwrap_or(1) - 1);
            let usable = max(0, width.saturating_sub(between));
            let minimum = metrics.tenth_mm(MIN_TABLE_COLUMN_TENTH_MM);

            // One measurement for the whole table. A column is as wide as its
            // widest cell wants to be, and the columns are then squeezed in
            // proportion to those wants until they fit -- so a table of one
            // long sentence and two numbers gives the sentence the room and
            // does not give a two character column a third of the panel.
            let mut wants = vec![0_i32; columns];
            for row in rows {
                for (column, cell) in row.cells.iter().take(columns).enumerate() {
                    wants[column] = max(wants[column], measure_text_in(cell, size, prose).0);
                }
            }
            for (column, want) in wants.iter_mut().enumerate() {
                if let Some(weight) = weights.get(column) {
                    *want = i32::from(*weight);
                }
            }
            // Prefer intact short headings over an extra word in a wide
            // prose column. Keep the normal floor if the labels do not fit.
            // A reader that supplied weights already paginated the table
            // with those widths, including pages with no heading row.
            let heading_min = rows
                .first()
                .filter(|r| weights.is_empty() && r.header)
                .into_iter()
                .flat_map(|r| r.cells.iter().take(columns))
                .flat_map(|label| label.split_whitespace())
                .map(|word| measure_text_in(word, size, prose).0)
                .max()
                .unwrap_or(0)
                .min(minimum.saturating_mul(2));
            let preferred = minimum.max(heading_min);
            let minimum = if wants
                .iter()
                .map(|&w| w.min(preferred))
                .fold(0_i32, i32::saturating_add)
                <= usable
            {
                preferred
            } else {
                minimum
            };
            let (widths, stacked) = table_column_widths(&wants, usable, minimum);

            // Squeezing has a floor, and past it a table is not a table any
            // more. Rather than draw columns four characters wide, each row
            // is stacked as its own lines, which is always readable.
            if stacked {
                // The first row of a table on this screen is the row that
                // names its columns -- the reader repeats it at the top of
                // every page a long table runs onto -- so each value below it
                // can be written with the heading it sat under.
                // A table that is only that row has no values to write its
                // headings beside, and is drawn as the one row it is rather
                // than as nothing.
                let labels = rows
                    .first()
                    .filter(|first| first.header && rows.len() > 1)
                    .map_or(&[][..], |first| first.cells.as_slice());
                let mut cursor = y;
                for (index, row) in rows.iter().enumerate() {
                    // The heading row is not drawn on its own: every value
                    // below carries its heading beside it, so setting the
                    // headings again above them is eight lines saying what
                    // the next eighty already say.
                    if index == 0 && !labels.is_empty() {
                        continue;
                    }
                    for (column, cell) in row.cells.iter().take(columns).enumerate() {
                        if cell.trim().is_empty() || layout.nodes.len() >= MAX_LAYOUT_NODES {
                            continue;
                        }
                        let labelled = stacked_cell(labels, index, column, cell);
                        let cell = labelled.as_deref().unwrap_or(cell);
                        // No runs on a stacked cell: its runs are indexed
                        // against the value alone, and a stacked cell is the
                        // value with its heading written beside it, so drawing
                        // them here would colour whatever happened to sit at
                        // the same offsets in the longer string.
                        let height = layout_table_cell(
                            layout,
                            *id,
                            Rect {
                                x,
                                y: cursor,
                                width,
                                height: line,
                            },
                            row.header,
                            cell,
                            &[],
                            size,
                            prose,
                        );
                        cursor = cursor.saturating_add(height);
                    }
                    cursor = cursor.saturating_add(gap);
                }
                return cursor;
            }

            let mut cursor = y;
            for row in rows {
                let mut tallest = line;
                let mut column_x = x;
                for (column, width) in widths.iter().enumerate() {
                    let cell = row.cells.get(column).map_or("", String::as_str);
                    if !cell.is_empty() && layout.nodes.len() < MAX_LAYOUT_NODES {
                        let runs = row.spans.get(column).map_or(&[][..], Vec::as_slice);
                        let height = layout_table_cell(
                            layout,
                            *id,
                            Rect {
                                x: column_x,
                                y: cursor,
                                width: *width,
                                height: line,
                            },
                            row.header,
                            cell,
                            runs,
                            size,
                            prose,
                        );
                        tallest = max(tallest, height);
                    }
                    column_x = column_x.saturating_add(*width).saturating_add(gap);
                }
                cursor = cursor.saturating_add(tallest);
                // The rule belongs under the headings, where it says the
                // table has started rather than that a section has ended.
                if row.header && layout.nodes.len() < MAX_LAYOUT_NODES {
                    let thickness = metrics.rule_thickness();
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: Rect {
                            x,
                            y: cursor.saturating_add(gap / 2),
                            width,
                            height: thickness,
                        },
                        kind: LayoutKind::TableRule,
                        text_lines: Vec::new(),
                    });
                    cursor = cursor.saturating_add(gap).saturating_add(thickness);
                }
                cursor = cursor.saturating_add(gap / 2);
            }
            cursor
        }
        Node::Facts { id, entries } => {
            let entries = &entries[..min(entries.len(), MAX_FACTS)];
            if entries.is_empty() {
                return y;
            }
            let gap = metrics.space(Space::Small);
            let label_size = FontSize::Caption;
            let value_size = FontSize::Body;
            // One measurement for the whole block. Measuring per row is what
            // makes a definition list step raggedly down the panel instead of
            // reading as two columns.
            let widest = entries
                .iter()
                .map(|(label, _)| measure_text(label, label_size).0)
                .max()
                .unwrap_or(0);
            // A block on the page itself takes the column every block there
            // shares; one inside a band, card or dialog keeps its own.
            let widest = if depth == 0 && !in_band_slot() {
                max(widest, SHARED_FACT_LABEL.with(std::cell::Cell::get))
            } else {
                widest
            };
            let column = min(widest, width * FACTS_LABEL_LIMIT_EIGHTHS / 8);
            let value_x = x.saturating_add(column).saturating_add(gap);
            let value_width = max(0, width.saturating_sub(column).saturating_sub(gap));
            // The label rides down to sit on the first line of its value, so a
            // caption beside body text shares a baseline rather than floating
            // above it. By the faces' own ascents where the typesetter can
            // give them: lowering the label by the difference in line heights
            // aligned the foot of the two line boxes, and a caption's box
            // carries proportionally more room under its baseline than body
            // text's, so every label sat a few pixels below its value.
            let baseline = with_typesetter(Face::Text, |typesetter| {
                label_drop(
                    typesetter.ascent(value_size, Face::Text),
                    typesetter.ascent(label_size, Face::Text),
                    value_size.line_height() - label_size.line_height(),
                )
            })
            .unwrap_or_else(|| max(0, value_size.line_height() - label_size.line_height()));
            let mut cursor = y;
            for (label, value) in entries {
                if layout.nodes.len() + 2 > MAX_LAYOUT_NODES {
                    break;
                }
                let lines = wrap_text(value, value_width, value_size);
                let height = max(
                    value_size.line_height(),
                    lines.len() as i32 * value_size.line_height(),
                );
                // What every node does when it runs out of panel: the facts
                // that cannot fit whole are dropped, never drawn half-cut.
                if cursor.saturating_add(height) > bottom {
                    note_cut_short();
                    break;
                }
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x,
                        y: cursor.saturating_add(baseline),
                        width: column,
                        height: label_size.line_height(),
                    },
                    kind: LayoutKind::FactLabel,
                    text_lines: vec![one_line(label, column, label_size)],
                });
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x: value_x,
                        y: cursor,
                        width: value_width,
                        height,
                    },
                    kind: LayoutKind::FactValue,
                    text_lines: lines,
                });
                cursor = cursor.saturating_add(height).saturating_add(gap / 2);
            }
            // The half gap is between two facts, not after the last. Counted
            // after it too, a list whose last fact fitted ran its node past
            // the bound it was fitted to by those few pixels, and a band
            // holding it was clipped at the foot of the panel.
            if typography() >= Typography::Quiet && cursor > y {
                cursor.saturating_sub(gap / 2)
            } else {
                cursor
            }
        }
        // Nothing is drawn and nothing is reserved. The screen loop has
        // already moved the cursor down; anywhere else -- inside a card, an
        // overlay, a band -- there is no foot to push anything to, so it is
        // simply nothing.
        Node::Flex { .. } => y,
        Node::Divider { id } => {
            let thickness = metrics.rule_thickness();
            let inset = metrics.space(Space::Tight);
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y: y.saturating_add(inset),
                    width,
                    height: thickness,
                },
                kind: LayoutKind::Divider,
                text_lines: Vec::new(),
            });
            y.saturating_add(2 * inset + thickness)
        }
        Node::Spacer { id, space } => {
            let height = metrics.space(*space);
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height,
                },
                kind: LayoutKind::Spacer,
                text_lines: Vec::new(),
            });
            y.saturating_add(height)
        }
        Node::Progress { id, value } => {
            let height = metrics.tenth_mm(20);
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height,
                },
                kind: LayoutKind::Progress,
                text_lines: vec![value.to_string()],
            });
            y.saturating_add(height)
        }
        Node::PagedList { id, page, items } => {
            let per_page = 8_usize;
            let start = usize::from(*page).saturating_mul(per_page);
            let line_height = FontSize::Body.line_height().max(1);
            let visible_lines = if legacy_typography() && !flow_height_bound() {
                usize::MAX
            } else {
                usize::try_from(max(0, bottom.saturating_sub(y)) / line_height).unwrap_or(0)
            };
            let mut lines = items
                .iter()
                .skip(start)
                .take(per_page)
                .flat_map(|item| wrap_text(item, width, FontSize::Body))
                .collect::<Vec<_>>();
            if lines.len() > visible_lines {
                note_cut_short();
                lines.truncate(visible_lines);
            }
            let natural_height = max(MIN_TEXT_HEIGHT, lines.len() as i32 * line_height);
            let height = if legacy_typography() && !flow_height_bound() {
                natural_height
            } else {
                min(natural_height, max(0, bottom.saturating_sub(y)))
            };
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height,
                },
                kind: LayoutKind::PagedList,
                text_lines: lines,
            });
            y.saturating_add(height)
        }
        Node::PencilBoard { id, board } => pencil::layout(
            *id,
            board,
            Rect {
                x,
                y,
                width,
                height: bottom.saturating_sub(y),
            },
            metrics,
            layout,
        ),
        Node::Board { id, surface } => board::layout(
            *id,
            surface,
            Rect {
                x,
                y,
                width,
                height: bottom.saturating_sub(y),
            },
            metrics,
            layout,
        ),
        Node::Grid {
            id,
            columns,
            square,
            cells,
        } => {
            let requested = i32::from((*columns).clamp(1, MAX_COLUMNS));
            let mut tight = metrics.space(Space::Tight);
            if !square && landscape::compact(metrics) && requested > 1 {
                let slack = width - requested * metrics.touch_target_minimum();
                if slack >= 0 {
                    tight = tight.min(slack / (requested - 1));
                }
            }
            let backgammon_board = *square
                && requested == 12
                && cells.len() == 24
                && cells.iter().all(|cell| cell.label.starts_with("Point "));
            // A board whose points carry their numbers is laid out whole here.
            // One without them came from an application that draws its own
            // numbers in pictures matched to the old columns, and keeps them.
            if backgammon_board
                && !legacy_typography()
                && cells.iter().any(|cell| cell.corner.is_some())
            {
                return layout_numbered_backgammon(
                    *id,
                    cells,
                    Rect {
                        x,
                        y,
                        width,
                        height: bottom.saturating_sub(y),
                    },
                    metrics,
                    layout,
                );
            }
            // Two rows of six pits between two stores, as a sowing game's
            // board is carved: eight squares a row, with a store at each end
            // of the row that holds it and nothing in the other row's place.
            if is_mancala(*square, *columns, cells) {
                return layout_mancala(
                    *id,
                    cells,
                    Rect {
                        x,
                        y,
                        width,
                        height: bottom.saturating_sub(y),
                    },
                    metrics,
                    layout,
                );
            }
            // A row of word-game tiles is five squares too, and is a board.
            let pad_deck = *square
                && requested == 5
                && cells.len() <= 15
                && cells.iter().all(|cell| cell.tone == CellTone::Plain);
            // Draughts and reversi are joined boards, like a chess board: the
            // squares meet, and the board is ruled rather than tiled.
            let draughts_squares = *square
                && matches!(requested, 8 | 10)
                && cells.iter().any(|cell| {
                    matches!(
                        cell.glyph,
                        Some(
                            Glyph::BlackDraughtsMan
                                | Glyph::WhiteDraughtsMan
                                | Glyph::BlackDraughtsKing
                                | Glyph::WhiteDraughtsKing
                        )
                    )
                });
            let reversi_board = *square
                && requested == 8
                && cells.len() == 64
                && !draughts_squares
                && cells
                    .iter()
                    .any(|cell| matches!(cell.glyph, Some(Glyph::BlackDisc | Glyph::WhiteDisc)));
            // Noughts and crosses is drawn as the # it is played on: three by
            // three squares that meet, with only the four rules between them.
            let hash_board = *square
                && requested == 3
                && cells.len() == 9
                && cells.iter().all(|cell| {
                    cell.corner.is_none()
                        && cell.tone == CellTone::Plain
                        && matches!(cell.glyph, None | Some(Glyph::Circle | Glyph::Close))
                });
            let mine_field = is_mine_field(*square, requested, cells);
            let chess_board = *square
                && requested == 8
                && cells.len() == 64
                && cells
                    .iter()
                    .any(|cell| cell.glyph.and_then(vector::chess_side).is_some());
            // A board's column count is the board, so narrowing it to the touch
            // target would deal a different game. Only free-form grids shrink.
            let columns = if pad_deck && !legacy_typography() {
                pad_deck_columns(cells.len(), requested, metrics.width > metrics.height)
            } else if legacy_typography() || *square {
                requested
            } else {
                let fits = width
                    .saturating_add(tight)
                    .checked_div(metrics.touch_target_minimum().saturating_add(tight).max(1))
                    .unwrap_or(1)
                    .max(1);
                // A single line of digit keys can become a square pad in a
                // narrow column. Avoid a short last row when it does.
                if landscape::compact(metrics)
                    && cells.len() == 9
                    && requested == 9
                    && (3..9).contains(&fits)
                {
                    3
                } else {
                    requested.min(fits)
                }
            };
            let (mut x, mut width, gutter) = if backgammon_board {
                (0, metrics.width, 0)
            } else if chess_board
                || mine_field
                || hash_board
                || draughts_squares
                || reversi_board
                || (*square && cells.iter().any(|cell| cell.corner.is_some()))
            {
                (x, width, 0)
            } else if pad_deck {
                // Sparse pages have room for a little more separation.
                let gap = if legacy_typography() {
                    metrics.space(Space::Small)
                } else {
                    metrics.tenth_mm(match columns {
                        2 => 32,
                        3 => 23,
                        _ => 16,
                    })
                };
                (x, width, gap)
            } else {
                (x, width, tight)
            };
            let crossword_squares = *square && cells.iter().any(|cell| cell.corner.is_some());
            let block_extra =
                if *square && columns == 9 && cells.len() >= 27 && cells.len() % 27 == 0 {
                    gutter
                } else {
                    0
                };
            let mut cell_width = (width - gutter * (columns - 1) - block_extra * 2) / columns;
            if *square && !legacy_typography() && !backgammon_board && !cells.is_empty() {
                let rows = i32::try_from(
                    cells
                        .len()
                        .min(MAX_CELLS)
                        .div_ceil(usize::try_from(columns).unwrap_or(1)),
                )
                .unwrap_or(i32::MAX);
                let vertical_gaps = gutter * (rows - 1) + ((rows - 1) / 3) * block_extra;
                let fits_height = bottom.saturating_sub(y).saturating_sub(vertical_gaps) / rows;
                cell_width = cell_width.min(fits_height.max(metrics.touch_target_minimum()));
                if pad_deck {
                    // Two large keys should still feel like keys on larger readers.
                    cell_width = cell_width.min(metrics.tenth_mm(370));
                }
                // A printed crossword square is about a centimetre across
                // whether the puzzle is a five square mini or a fifteen square
                // daily. Given the whole panel a small grid stretched every
                // square to two centimetres and read as a toy; the cap is what
                // makes a mini look like a mini. A large grid is still bound by
                // the panel, so nothing here shrinks below what fits.
                if crossword_squares {
                    cell_width =
                        cell_width.min(metrics.tenth_mm(110).max(metrics.touch_target_minimum()));
                }
                let board_width = cell_width * columns + gutter * (columns - 1) + block_extra * 2;
                x = x.saturating_add((width - board_width).max(0) / 2);
                width = board_width;
            }
            // A square cell is what makes a board read as a board. A grid that
            // is not square is a keyboard, and there one row of touch target
            // is exactly right and anything taller wastes the panel.
            // A row whose every cell carries a picture is a row of actions,
            // not a keyboard, and it is drawn as the pictures alone.
            let key_height =
                if !legacy_typography() && metrics.width > metrics.height && columns >= 7 {
                    metrics.touch_target_minimum()
                } else {
                    metrics.touch_target_default()
                };
            let (cell_height, style) = if backgammon_board {
                (cell_width.saturating_mul(3), CellStyle::BackgammonTop)
            } else if pad_deck {
                (cell_width, CellStyle::Pad)
            } else if *square {
                (cell_width, CellStyle::Board)
            } else if cells.iter().all(|cell| cell.glyph.is_some()) {
                (metrics.touch_target_default(), CellStyle::Plain)
            } else {
                (key_height, CellStyle::Key)
            };
            let morris_board = *square
                && columns == 7
                && cells.len() == 49
                && cells
                    .iter()
                    .any(|cell| matches!(cell.glyph, Some(Glyph::BoardPoint | Glyph::LegalPoint)));
            let crossword_board = crossword_squares;
            let index = layout.nodes.len();
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height: 0,
                },
                kind: if backgammon_board {
                    LayoutKind::BackgammonBoard
                } else if reversi_board {
                    LayoutKind::RuledBoard
                } else if morris_board {
                    LayoutKind::MorrisBoard
                } else if crossword_board {
                    LayoutKind::CrosswordBoard
                } else {
                    LayoutKind::Spacer
                },
                text_lines: Vec::new(),
            });
            let mut rows = 0;
            let draughts_board = *square
                && matches!(columns, 8 | 10)
                && cells.iter().any(|cell| {
                    matches!(
                        cell.glyph,
                        Some(
                            Glyph::BlackDraughtsMan
                                | Glyph::WhiteDraughtsMan
                                | Glyph::BlackDraughtsKing
                                | Glyph::WhiteDraughtsKing
                        )
                    )
                });
            // A page keypad keeps the full key targets on plain paper.
            // Set the active submit label in the same strong type as the
            // digits so it stands out without outlining the key.
            let page_keypad = prose == Face::Reading
                && style == CellStyle::Key
                && columns == 3
                && cells.len() == 12
                && cells
                    .iter()
                    .filter(|cell| matches!(cell.label.as_bytes(), [b'0'..=b'9']))
                    .count()
                    == 10;
            for (position, cell) in cells.iter().take(MAX_CELLS).enumerate() {
                if layout.nodes.len() + if pad_deck { 4 } else { 3 } > MAX_LAYOUT_NODES {
                    break;
                }
                let position = i32::try_from(position).unwrap_or(0);
                let column = position % columns;
                let row = position / columns;
                let style = if backgammon_board {
                    if row == 0 {
                        CellStyle::BackgammonTop
                    } else {
                        CellStyle::BackgammonBottom
                    }
                } else if crossword_board && cell.label == "#" {
                    CellStyle::CrosswordBlock
                } else if crossword_board && cell.tone == CellTone::Struck {
                    CellStyle::CrosswordStruck
                } else if crossword_board {
                    CellStyle::Crossword
                } else if morris_board {
                    CellStyle::Plain
                } else if reversi_board {
                    CellStyle::Ruled
                } else if mine_field {
                    CellStyle::Field {
                        top: row == 0,
                        left: column == 0,
                        right: column == columns - 1,
                        bottom: (position + columns) >= i32::try_from(cells.len()).unwrap_or(0),
                        struck: FieldMark::of(&cell.label) == Some(FieldMark::Mine),
                    }
                } else if hash_board {
                    CellStyle::Hash {
                        right: column < 2,
                        bottom: row < 2,
                    }
                } else if (draughts_board || chess_board) && (row + column) % 2 == 1 {
                    CellStyle::BoardDark
                } else if draughts_board || chess_board {
                    CellStyle::BoardLight
                } else {
                    style
                };
                rows = row + 1;
                let row_offset = if pad_deck && !legacy_typography() {
                    let remaining = i32::try_from(cells.len()).unwrap_or(columns) - row * columns;
                    (columns - remaining).max(0) * (cell_width + gutter) / 2
                } else {
                    0
                };
                let rect = Rect {
                    x: x.saturating_add(
                        row_offset + column * (cell_width + gutter) + column / 3 * block_extra,
                    ),
                    y: y.saturating_add(row * (cell_height + gutter) + row / 3 * block_extra),
                    width: cell_width,
                    height: cell_height,
                };
                // A pad with neither a word nor a picture on it is a place
                // rather than a key, and is drawn as one.
                let style = if style == CellStyle::Pad
                    && cell.glyph.is_none()
                    && cell.label.trim().is_empty()
                {
                    CellStyle::EmptyPad
                } else if cell.tone.tints_tile() && cell.glyph.is_none() {
                    // Only a plain square or a key takes a tone. The other
                    // boards already say what their squares are with the
                    // colour of the square itself.
                    match style {
                        CellStyle::Board => CellStyle::Tile(cell.tone),
                        CellStyle::Key => CellStyle::KeyTile(cell.tone),
                        other => other,
                    }
                } else {
                    style
                };
                let style = if page_keypad { CellStyle::Plain } else { style };
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect,
                    kind: LayoutKind::Cell(cell.action, style, cell.selected),
                    text_lines: Vec::new(),
                });
                // A cell with a picture is drawn as the picture alone. The
                // label is still carried, because it is the action's name and
                // the only thing a reader could be told out loud, but setting
                // both is the worst of the two: an icon that has to be checked
                // against a word underneath it is slower to read than either.
                //
                // So the mark has to be large enough to be the whole control,
                // not the thumbnail that sat above a caption.
                if backgammon_board {
                    if let Some(glyph) = cell.glyph {
                        let count = cell
                            .label
                            .split_whitespace()
                            .nth(3)
                            .and_then(|count| count.parse::<u8>().ok())
                            .unwrap_or(1)
                            .clamp(1, 15);
                        layout.nodes.push(LayoutNode {
                            id: *id,
                            rect,
                            kind: LayoutKind::BackgammonStack(
                                glyph,
                                count,
                                matches!(style, CellStyle::BackgammonTop),
                            ),
                            text_lines: vec![cell.label.clone()],
                        });
                    }
                } else {
                    match cell.glyph {
                        Some(glyph) if style == CellStyle::Pad => {
                            let inset = cell_width / 10;
                            let mark = cell_width * 2 / 5;
                            let left = rect.x + inset;
                            let top = rect.y + inset;
                            layout.nodes.push(LayoutNode {
                                id: *id,
                                rect: Rect {
                                    x: left,
                                    y: top,
                                    width: mark,
                                    height: mark,
                                },
                                kind: LayoutKind::InlineGlyph(glyph, cell.selected),
                                text_lines: vec![cell.label.clone()],
                            });
                            let number_width = cell_width / 4;
                            layout.nodes.push(LayoutNode {
                                id: *id,
                                rect: Rect {
                                    x: rect.x + cell_width - inset - number_width,
                                    y: top,
                                    width: number_width,
                                    height: (cell_height / 6).min(FontSize::Caption.line_height()),
                                },
                                kind: LayoutKind::PencilNote(cell.selected),
                                text_lines: vec![format!("{:02}", position + 1)],
                            });
                            if !cell.label.is_empty() {
                                let width = cell_width - inset * 2;
                                let height = cell_height - mark - inset * 2;
                                let (size, scale, lines, used) =
                                    deck_icons::caption(&cell.label, width, height);
                                layout.nodes.push(LayoutNode {
                                    id: *id,
                                    rect: Rect {
                                        x: left,
                                        y: rect.y + cell_height - inset - used,
                                        width,
                                        height: used,
                                    },
                                    kind: LayoutKind::PadLabel(cell.selected, size, scale),
                                    text_lines: lines,
                                });
                            }
                        }
                        Some(glyph) => {
                            // A piece nearly fills its square, as on a real
                            // board; a mark on an empty square stays small.
                            let piece = (chess_board && vector::chess_side(glyph).is_some())
                                || matches!(
                                    glyph,
                                    Glyph::BlackDisc
                                        | Glyph::WhiteDisc
                                        | Glyph::BlackDraughtsMan
                                        | Glyph::WhiteDraughtsMan
                                        | Glyph::BlackDraughtsKing
                                        | Glyph::WhiteDraughtsKing
                                ) && *square;
                            let mark = min(cell_height, cell_width) * if piece { 9 } else { 3 }
                                / if piece { 10 } else { 5 };
                            // A plain cell has no ground to fill, so a
                            // selected one is ringed: the last move on a
                            // Morris board, the piece being slid. Drawn
                            // first, so the piece sits inside its ring.
                            if cell.selected
                                && style == CellStyle::Plain
                                && vector::held(glyph).is_none()
                            {
                                let side = min(cell_height, cell_width);
                                layout.nodes.push(LayoutNode {
                                    id: *id,
                                    rect: Rect {
                                        x: rect.x.saturating_add((cell_width - side) / 2),
                                        y: rect.y.saturating_add((cell_height - side) / 2),
                                        width: side,
                                        height: side,
                                    },
                                    kind: LayoutKind::SelectionRing,
                                    text_lines: Vec::new(),
                                });
                            }
                            layout.nodes.push(LayoutNode {
                                id: *id,
                                rect: Rect {
                                    x: rect.x.saturating_add((cell_width - mark).max(0) / 2),
                                    y: rect.y.saturating_add((cell_height - mark).max(0) / 2),
                                    width: mark,
                                    height: mark,
                                },
                                // Inverted only where the cell is actually
                                // drawn on ink. Every other selected cell is
                                // filled with paper or the surface tone, and a
                                // paper glyph on either of those is a mark
                                // nobody can see: a won line of noughts came
                                // out as three empty squares. A selected
                                // control whose mark has a filled form shows
                                // it, since its cell draws no ground at all.
                                kind: if cell.selected
                                    && style == CellStyle::Plain
                                    && vector::held(glyph).is_some()
                                {
                                    LayoutKind::HeldGlyph(glyph)
                                } else {
                                    LayoutKind::InlineGlyph(
                                        glyph,
                                        cell.selected && style == CellStyle::CrosswordBlock,
                                    )
                                },
                                text_lines: vec![cell.label.clone()],
                            });
                        }
                        // A count is set in the interface face, about half
                        // the height of its square; see `field_count_style`.
                        // A flag or a mine is drawn, not typed.
                        None if matches!(style, CellStyle::Field { .. }) => {
                            if let Some(mark) = FieldMark::of(&cell.label) {
                                let size = min(cell_height, cell_width) * 2 / 3;
                                layout.nodes.push(LayoutNode {
                                    id: *id,
                                    rect: Rect {
                                        x: rect.x.saturating_add((cell_width - size) / 2),
                                        y: rect.y.saturating_add((cell_height - size) / 2),
                                        width: size,
                                        height: size,
                                    },
                                    kind: LayoutKind::FieldMark(
                                        mark,
                                        matches!(style, CellStyle::Field { struck: true, .. }),
                                    ),
                                    text_lines: vec![cell.label.clone()],
                                });
                            } else if !cell.label.is_empty() {
                                layout.nodes.push(LayoutNode {
                                    id: *id,
                                    rect,
                                    kind: LayoutKind::FieldCount,
                                    text_lines: vec![cell.label.clone()],
                                });
                            }
                        }
                        None if style == CellStyle::CrosswordBlock => (),
                        None => {
                            // A letter in a crossword square is set the size a
                            // newspaper sets it: a little over half the square,
                            // leaving the corner number its own air. Given the
                            // whole square it took the largest size that fit,
                            // which is a headline in a box and left the grid
                            // looking like a toy rather than a puzzle.
                            // The corner number keeps the top fifth; the
                            // letter has the rest but a tenth at the foot, so
                            // it is set as large as a filled-in letter is
                            // written, a little below the middle.
                            let letter = if matches!(
                                style,
                                CellStyle::Crossword | CellStyle::CrosswordStruck
                            ) {
                                let inset = rect.height / 5;
                                Rect {
                                    x: rect.x,
                                    y: rect.y.saturating_add(inset),
                                    width: rect.width,
                                    height: rect
                                        .height
                                        .saturating_sub(inset + rect.height / 10)
                                        .max(1),
                                }
                            } else if matches!(style, CellStyle::Key | CellStyle::KeyTile(_))
                                && cell_width >= 2 * metrics.touch_target_default()
                            {
                                // A key as wide as a button is set like one,
                                // with the button's padding each side. Without
                                // it a long label ran from edge to edge of the
                                // key. Keyboard keys are narrower than this and
                                // keep every pixel for their letter.
                                let pad = metrics.tenth_mm(BUTTON_HORIZONTAL_PADDING_TENTH_MM);
                                Rect {
                                    x: rect.x.saturating_add(pad),
                                    width: rect.width.saturating_sub(2 * pad).max(1),
                                    ..rect
                                }
                            } else {
                                rect
                            };
                            layout.nodes.push(LayoutNode {
                                id: *id,
                                rect: letter,
                                kind: match style {
                                    CellStyle::Tile(tone) => LayoutKind::ToneLabel(tone, true),
                                    CellStyle::KeyTile(tone) => LayoutKind::ToneLabel(tone, false),
                                    _ => LayoutKind::CellLabel(
                                        (page_keypad
                                            && (cell.selected
                                                || matches!(cell.label.as_bytes(), [b'0'..=b'9'])))
                                            || matches!(
                                                style,
                                                CellStyle::Board
                                                    | CellStyle::BoardDark
                                                    | CellStyle::Crossword
                                                    | CellStyle::CrosswordStruck
                                            ),
                                    ),
                                },
                                text_lines: vec![cell.label.clone()],
                            });
                            if let Some(number) = cell.corner.filter(|n| (1..=99).contains(n)) {
                                let inset = metrics.rule_thickness() * 2;
                                layout.nodes.push(LayoutNode {
                                    id: *id,
                                    rect: Rect {
                                        x: rect.x + inset,
                                        y: rect.y + inset,
                                        width: rect.width / 4,
                                        height: (rect.height / 6)
                                            .max(with_text_scale(TextScale::Smallest, || {
                                                FontSize::Caption.line_height()
                                            })),
                                    },
                                    kind: LayoutKind::CellLabel(true),
                                    text_lines: vec![number.to_string()],
                                });
                            }
                        }
                    }
                }
            }
            let height = if rows == 0 {
                0
            } else {
                let block_gaps = if block_extra == 0 {
                    0
                } else {
                    (rows - 1) / 3 * block_extra
                };
                rows * cell_height + (rows - 1) * gutter + block_gaps
            };
            layout.nodes[index].rect.height = height;
            // A chess or draughts board is its squares, light and dark edge to
            // edge, inside one thin frame. Nothing is ruled between squares:
            // a rule round every square turned the board into a grid of tiles.
            if (chess_board || draughts_board) && layout.nodes.len() < MAX_LAYOUT_NODES {
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: layout.nodes[index].rect,
                    kind: LayoutKind::CheckeredFrame,
                    text_lines: Vec::new(),
                });
            }
            y.saturating_add(height)
        }
        Node::Rows { id, rows } => {
            let padding = metrics.space(Space::Small);
            let compact = layout.book_margins || landscape::compact(metrics);
            let gap = if layout.book_margins {
                metrics.tenth_mm(2)
            } else if compact {
                metrics.tenth_mm(5)
            } else {
                metrics.space(Space::Tight)
            };
            let icon = row_lead_column(metrics, rows);
            let text_x = x.saturating_add(icon).saturating_add(padding);
            let text_width = max(1, width - icon - padding * 2);
            let mut cursor = y;
            for (position, row) in rows.iter().take(MAX_ROWS).enumerate() {
                if layout.nodes.len() + 9 > MAX_LAYOUT_NODES {
                    break;
                }
                // Separators go between rows, never after the last one. A
                // trailing rule collides with whatever the screen puts next and
                // reads as a mistake, which it was.
                //
                // Inset to the text margin and drawn at the weaker hairline,
                // because a line between two rows is not doing the same job as
                // the line under the top bar. Run full width at full weight
                // they came out as one more identical rule per row and the
                // screen read as ruled paper.
                if position > 0 {
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: Rect {
                            x: text_x,
                            y: cursor,
                            width: max(1, width - icon - padding),
                            height: metrics.rule_thickness(),
                        },
                        kind: LayoutKind::RowRule,
                        text_lines: Vec::new(),
                    });
                    cursor = cursor.saturating_add(gap);
                }
                // The overflow mark is measured before anything else, because
                // it is the one part of a row whose width is fixed: the title,
                // the summary and the value all wrap or clamp into what is
                // left over, and none of them may run under it.
                // The overflow mark is a target in its own right, so it keeps
                // a finger's width whatever the lead column came out at.
                let menu_column = if row.menu.is_some() {
                    metrics.touch_target_default()
                } else {
                    0
                };
                let text_width = max(1, text_width - menu_column);
                // The button and the badge are measured next, for the same
                // reason: each has a width the title must not run under.
                let source = row.source_link();
                let button = row
                    .button
                    .as_ref()
                    .filter(|_| source.is_none())
                    .map(|button| {
                        let label = one_line(&button.label, max(1, width / 3), FontSize::Body);
                        let wide = measure_text(&label, FontSize::Body)
                            .0
                            .saturating_add(2 * padding)
                            .max(metrics.touch_target_minimum());
                        (button.action, label, wide)
                    });
                let button_column = button
                    .as_ref()
                    .map_or(0, |(_, _, wide)| wide.saturating_add(padding));
                let badge_column = if row.badge.is_some() {
                    row_badge_width(metrics).saturating_add(padding)
                } else {
                    0
                };
                let text_width = max(1, text_width - button_column - badge_column);
                // Measured before the title is wrapped, so the value keeps its
                // room and the title gives up its own instead.
                let trailing =
                    row.trailing
                        .as_ref()
                        .filter(|value| !value.is_empty())
                        .map(|value| {
                            let value = one_line(value, text_width, FontSize::Caption);
                            let measured = measure_text(&value, FontSize::Caption).0;
                            (value, measured)
                        });
                let text_width = trailing.as_ref().map_or(text_width, |(_, measured)| {
                    max(1, text_width - measured - padding)
                });
                // Keep the hierarchy of a book's contents on wrapped lines.
                // The word wrapper discards leading spaces, so reserve the
                // inset before wrapping and leave the page number aligned.
                let title = if layout.prose_face == Face::Reading {
                    row.title.trim_start_matches('\u{2003}')
                } else {
                    &row.title
                };
                let depth = (row.title.len() - title.len()) / '\u{2003}'.len_utf8();
                let inset = (depth.min(3) as i32
                    * FontSize::Body.line_height_in(layout.prose_face))
                .min(text_width / 3);
                let text_x = text_x + inset;
                let text_width = text_width - inset;
                let title_lines =
                    wrap_text_in(title, text_width, FontSize::Body, layout.prose_face);
                // Use the same line breaks to draw the summary and locate its link.
                let summary_ranges =
                    wrap_ranges(&row.summary, text_width, FontSize::Caption, Face::Text);
                let mut summary_lines: Vec<_> = summary_ranges
                    .iter()
                    .map(|&(from, to)| row.summary[from..to].to_owned())
                    .collect();
                let title_height =
                    title_lines.len() as i32 * FontSize::Body.line_height_in(layout.prose_face);
                let inset = if compact
                    && source.is_none()
                    && title_lines.len() == 1
                    && !summary_lines.is_empty()
                {
                    landscape::summary_inset(
                        row,
                        text_width,
                        padding,
                        layout.prose_face,
                        &mut summary_lines,
                    )
                } else {
                    0
                };
                let summary_height = summary_lines.len() as i32 * FontSize::Caption.line_height();
                let content = if inset > 0 {
                    title_height.max(summary_height)
                } else {
                    title_height.saturating_add(summary_height)
                };
                let height = if compact {
                    max(
                        metrics.touch_target_minimum(),
                        content.saturating_add(gap * 2),
                    )
                } else {
                    max(
                        metrics.touch_target_default(),
                        content.saturating_add(padding * 2),
                    )
                };
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x,
                        y: cursor,
                        width,
                        height,
                    },
                    kind: LayoutKind::Row(row.action),
                    text_lines: Vec::new(),
                });
                if let Some(menu) = row.menu {
                    layout.context_actions.push((
                        Rect {
                            x,
                            y: cursor,
                            width,
                            height,
                        },
                        menu,
                    ));
                }
                let text_y = cursor
                    .saturating_add((height - if inset > 0 { title_height } else { content }) / 2);
                if row.state.is_check() {
                    // The box stands where an icon would, and at an icon's
                    // size, so it marks the title rather than the row.
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: lead_rect(
                            metrics,
                            RowLead::Icon(Glyph::Check),
                            x,
                            cursor,
                            icon,
                            height,
                            text_y,
                        ),
                        kind: LayoutKind::RowCheck(row.state),
                        text_lines: Vec::new(),
                    });
                } else {
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: lead_rect(metrics, row.lead, x, cursor, icon, height, text_y),
                        kind: LayoutKind::RowLead(row.lead),
                        text_lines: Vec::new(),
                    });
                }
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x: text_x,
                        y: text_y,
                        width: if inset > 0 {
                            inset - padding
                        } else {
                            text_width
                        },
                        height: title_height,
                    },
                    kind: match row.state {
                        RowState::Done => LayoutKind::RowTitleDone,
                        RowState::Open
                        | RowState::Checked
                        | RowState::Unchecked
                        | RowState::Mixed => LayoutKind::RowTitle,
                    },
                    text_lines: title_lines,
                });
                if summary_height > 0 {
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: Rect {
                            x: text_x + inset,
                            y: if inset > 0 {
                                cursor + (height - summary_height) / 2
                            } else {
                                text_y.saturating_add(title_height)
                            },
                            width: text_width - inset,
                            height: summary_height,
                        },
                        kind: LayoutKind::RowSummary,
                        text_lines: summary_lines,
                    });
                    if let Some(link) = source {
                        place_source_link(
                            layout,
                            *id,
                            &row.summary,
                            &summary_ranges,
                            link,
                            (text_x, text_y.saturating_add(title_height)),
                            FontSize::Caption,
                        );
                    }
                }
                if let Some((value, measured)) = trailing {
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: Rect {
                            // Against the same right margin the row itself
                            // ends at, not the text column's.
                            x: x.saturating_add(width)
                                .saturating_sub(padding)
                                .saturating_sub(menu_column)
                                .saturating_sub(button_column)
                                .saturating_sub(badge_column)
                                .saturating_sub(measured),
                            y: if layout.book_margins {
                                text_y
                                    + (FontSize::Body.line_height_in(prose)
                                        - FontSize::Caption.line_height())
                                        / 2
                            } else {
                                text_y
                            },
                            width: measured,
                            height: FontSize::Caption.line_height(),
                        },
                        kind: LayoutKind::RowTrailing,
                        text_lines: vec![value],
                    });
                }
                if let Some(count) = row.badge {
                    let badge = row_badge_width(metrics);
                    let line = FontSize::Caption.line_height();
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: Rect {
                            x: x.saturating_add(width)
                                .saturating_sub(padding)
                                .saturating_sub(menu_column)
                                .saturating_sub(button_column)
                                .saturating_sub(badge),
                            y: cursor.saturating_add((height - line) / 2),
                            width: badge,
                            height: line,
                        },
                        kind: LayoutKind::RowBadge,
                        text_lines: vec![badge_text(count)],
                    });
                }
                if let Some((action, label, wide)) = button {
                    // The whole height of the row is the target, as the
                    // overflow mark's is. Centre the underlined label in it.
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: Rect {
                            x: x.saturating_add(width)
                                .saturating_sub(padding)
                                .saturating_sub(menu_column)
                                .saturating_sub(wide),
                            y: cursor,
                            width: wide,
                            height,
                        },
                        kind: LayoutKind::RowButton(action),
                        text_lines: vec![label],
                    });
                }
                if let Some(action) = row.menu {
                    // Pushed after the row's own target, so the backwards hit
                    // test finds the mark first. A tap on the dots is not a
                    // tap on the row, and the two must never both fire.
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: Rect {
                            x: x.saturating_add(width).saturating_sub(menu_column),
                            y: cursor,
                            width: menu_column,
                            height,
                        },
                        kind: LayoutKind::RowMenu(action),
                        text_lines: Vec::new(),
                    });
                }
                cursor = cursor.saturating_add(height).saturating_add(gap);
            }
            cursor.saturating_sub(gap)
        }
        Node::Picture {
            id,
            handle,
            source,
            max_height_tenths_mm,
            framed,
            bleed,
            links,
        } => {
            // Against the panel, not the column. Pulled up to the top edge
            // only when nothing has been placed above it: a picture that
            // follows a heading bleeds sideways but must not climb over what
            // it follows.
            let (x, width, y, bottom) = if *bleed {
                let top = if y <= metrics.screen_margin() { 0 } else { y };
                (0, metrics.width, top, metrics.height)
            } else {
                (x, width, y, bottom)
            };
            let ceiling = metrics
                .tenth_mm(i32::from(*max_height_tenths_mm))
                .min(bottom.saturating_sub(y).max(0));
            let (drawn_width, drawn_height) = fit_within(*source, width, ceiling);
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x: x + (width - drawn_width) / 2,
                    y,
                    width: drawn_width,
                    height: drawn_height,
                },
                kind: if *framed {
                    LayoutKind::FramedPicture(*handle)
                } else {
                    LayoutKind::Picture(*handle)
                },
                text_lines: Vec::new(),
            });
            if source.0 > 0 && source.1 > 0 {
                let origin = x + (width - drawn_width) / 2;
                let scale = |n: u32, total: u32, drawn: i32| {
                    ((u64::from(n) * drawn.max(0) as u64) / u64::from(total)) as i32
                };
                for link in links.iter().take(MAX_PICTURE_LINKS) {
                    if layout.nodes.len() >= MAX_LAYOUT_NODES || !link.fits(*source) {
                        continue;
                    }
                    let left = scale(link.x, source.0, drawn_width);
                    let top = scale(link.y, source.1, drawn_height);
                    let rect = Rect {
                        x: origin + left,
                        y: y + top,
                        width: scale(link.x + link.width, source.0, drawn_width) - left,
                        height: scale(link.y + link.height, source.1, drawn_height) - top,
                    };
                    if rect.width > 0 && rect.height > 0 {
                        layout.nodes.push(LayoutNode {
                            id: *id,
                            rect,
                            kind: LayoutKind::QuietLink(link.action),
                            text_lines: Vec::new(),
                        });
                    }
                }
            }
            y.saturating_add(drawn_height)
        }
        Node::TileGrid { id, tiles, shape } => {
            let columns = if legacy_typography() {
                metrics.grid_columns(*shape)
            } else {
                metrics.grid_columns_for_width(*shape, width)
            } as i32;
            let gutter = metrics.space(Space::Small);
            // Give the next row of covers space below the author line.
            let covers =
                *shape == TileShape::Portrait && tiles.iter().any(|tile| tile.picture.is_some());
            let row_gap = metrics.space(shape.row_gap());
            let cell = (width - gutter * (columns - 1)) / columns;
            // The body, plus a band beneath for the label. A tile shorter than
            // it is wide reads as a button, not a destination.
            let body = cell * shape.eighths() / 8;
            // Measured across the whole grid, not per tile. Cells in a grid are
            // the same height by definition, so one tile with a second line
            // gives every tile the room for one. The alternative is a ragged
            // bottom edge, which stops reading as a grid at all.
            let subtitled = tiles.iter().any(|tile| !tile.subtitle.is_empty());
            let valued = tiles.iter().any(|tile| !tile.value.is_empty());
            let caption = FontSize::Caption.line_height();
            // How many lines the longest title needs, up to two. One line
            // ellipsises real titles mid-phrase -- "Crime and..." names no
            // book -- and two is where the returns stop: a third line on a
            // six inch panel costs a whole row of the shelf.
            //
            // Measured across the whole grid for the same reason the subtitle
            // is: cells in a grid are the same height by definition, so one
            // tile needing a second line gives every tile the room for one,
            // and the alternative is a ragged bottom edge.
            let label_inset = if covers {
                0
            } else {
                metrics.space(Space::Tight)
            };
            let title_width = max_i32(
                1,
                (width - gutter * (columns - 1)) / columns - label_inset * 2,
            );
            let title_size = if *shape == TileShape::Card {
                FontSize::Body
            } else {
                FontSize::Caption
            };
            let title_lines = tiles
                .iter()
                .map(|tile| {
                    let width = tile_label_width(
                        &tile.label,
                        title_width.saturating_add(label_inset * 2),
                        label_inset,
                        title_size,
                        *shape == TileShape::Card,
                    );
                    tile_label_lines(&tile.label, width, title_size, 2).len()
                })
                .max()
                .unwrap_or(1)
                .clamp(1, 2) as i32;
            let label_band = title_size.line_height() * title_lines
                + caption * (i32::from(subtitled) + i32::from(valued))
                + metrics.space(Space::Tight);
            // A cell's width is derived from the width the grid is given. Its
            // height was derived from that width alone, which was right until
            // something took a band out from under the content: a page
            // position under a shelf of six covers left the grid 28 pixels
            // short, and the grid drew the rows anyway, so the last row of
            // captions and the "1 of 6" beneath it were printed through each
            // other. A grid is a fixed set of cells on a panel that does not
            // scroll, so the room it has vertically is as much a constraint on
            // a cell as the room it has across.
            //
            // The label band is text and does not shrink; only the body does,
            // and only as far as a mark that is still a target. Past that the
            // rows that cannot fit are dropped, which is what every other node
            // does when it runs out of panel.
            let across = max_i32(1, columns);
            let rows_needed = max_i32(1, (tiles.len() as i32 + across - 1) / across);
            let room = bottom.saturating_sub(y);
            let body = if rows_needed > 0 {
                let per_cell = (room - row_gap * (rows_needed - 1)) / rows_needed;
                body.min(max_i32(
                    metrics.touch_target_minimum(),
                    per_cell - label_band,
                ))
            } else {
                body
            };
            let cell_height = body.saturating_add(label_band);
            let index = layout.nodes.len();
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height: 0,
                },
                kind: LayoutKind::Spacer,
                text_lines: Vec::new(),
            });
            let mut rows = 0;
            for (position, tile) in tiles.iter().enumerate() {
                // Tile, outline, mark, label, subtitle, value, state, badge:
                // eight is what one tile can put down now that every shape but
                // the legacy one is outlined.
                if layout.nodes.len() + 8 > MAX_LAYOUT_NODES {
                    break;
                }
                let column = position as i32 % columns;
                let row = position as i32 / columns;
                let cell_x = x.saturating_add(column * (cell + gutter));
                let cell_y = y.saturating_add(row * (cell_height + row_gap));
                // The clamp above fits the rows whenever a readable cell can
                // fit them. When it cannot, the grid stops rather than drawing
                // over whatever the band was reserved for.
                if cell_y.saturating_add(cell_height) > bottom {
                    note_cut_short();
                    break;
                }
                rows = row + 1;
                let state = if tile.state.is_tappable() {
                    ControlState::Enabled
                } else {
                    ControlState::Disabled
                };
                // A light hairline groups the title and caption of a card.
                // The launcher and square tiles keep their open margins.
                let outlined = *shape == TileShape::Card;
                let muted = outlined && state == ControlState::Disabled;
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x: cell_x,
                        y: cell_y,
                        width: cell,
                        height: cell_height,
                    },
                    kind: LayoutKind::Tile(tile.action, state),
                    text_lines: Vec::new(),
                });
                if outlined {
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: Rect {
                            x: cell_x,
                            y: cell_y,
                            width: cell,
                            height: cell_height,
                        },
                        kind: LayoutKind::TileOutline(state),
                        text_lines: Vec::new(),
                    });
                }
                if tile.state.is_tappable() {
                    if let Some(menu) = tile.menu {
                        layout.context_actions.push((
                            Rect {
                                x: cell_x,
                                y: cell_y,
                                width: cell,
                                height: cell_height,
                            },
                            menu,
                        ));
                    }
                }
                // Fitted inside the body and centred, so a cover that is not
                // exactly the tile's proportion is letterboxed rather than
                // stretched. A stretched face is worse than a smaller one.
                let (mark, mark_width, mark_height) = if let Some(picture) = tile.picture {
                    let (width, height) = fit_within(picture.source, cell, body);
                    // A square destination is a composition on the page. Its
                    // individual covers already have their own paper edges.
                    let kind = if *shape == TileShape::Square {
                        LayoutKind::Picture(picture.handle)
                    } else {
                        LayoutKind::FramedPicture(picture.handle)
                    };
                    (kind, width, height)
                } else {
                    let size = if legacy_typography() {
                        metrics.tenth_mm(110)
                    } else if *shape == TileShape::Card || *shape == TileShape::Square {
                        metrics.tenth_mm(55)
                    } else {
                        metrics.tenth_mm(70)
                    };
                    (
                        if muted {
                            LayoutKind::TileGlyphMuted(tile.glyph)
                        } else {
                            LayoutKind::TileGlyph(tile.glyph)
                        },
                        size,
                        size,
                    )
                };
                let inset = metrics.space(Space::Tight);
                // Mark and name are one object, centred together, rather than
                // a mark centred in the body with the name pinned to the cell's
                // bottom edge. Those are the same thing only when the mark
                // fills the body: a glyph is barely a third of it, so the name
                // ended up stranded a finger's width below its own icon and
                // hard against the tile's rule. Every phone home screen sets an
                // icon and its label as a pair for the same reason.
                let names = title_size.line_height() * title_lines
                    + caption * (i32::from(subtitled) + i32::from(valued));
                let group = mark_height
                    .saturating_add(inset)
                    .saturating_add(names)
                    .min(cell_height);
                let group_y = cell_y.saturating_add((cell_height - group) / 2);
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x: cell_x + (cell - mark_width) / 2,
                        y: group_y,
                        width: mark_width,
                        height: mark_height,
                    },
                    kind: mark,
                    text_lines: Vec::new(),
                });
                // Inset by the same tight step the label sits below the mark,
                // so a name that fills its tile is ellipsised with a margin
                // rather than run flush into the cell border.
                // A tall comic strip can fit into just a few pixels. Centre its
                // page label in the tile when the picture takes less than half
                // the cell, so even a narrow preview has a readable caption.
                let cover = covers && tile.picture.is_some() && mark_width >= cell / 2;
                let label_width = if cover {
                    mark_width
                } else {
                    tile_label_width(&tile.label, cell, inset, title_size, outlined)
                };
                let label =
                    tile_label_lines(&tile.label, label_width, title_size, title_lines as usize);
                // Keep the author with the title, even in a row with longer neighbours.
                let byline_offset = if cover {
                    label.len() as i32
                } else {
                    title_lines
                };
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x: cell_x + (cell - label_width) / 2,
                        y: group_y.saturating_add(mark_height).saturating_add(inset),
                        width: label_width,
                        // Keep the reserved band above, but describe the
                        // actual text here so painting uses its measured size.
                        height: title_size.line_height()
                            * max_i32(1, i32::try_from(label.len()).unwrap_or(1)),
                    },
                    kind: if cover {
                        LayoutKind::CoverTitle
                    } else if muted {
                        LayoutKind::TileLabelMuted
                    } else {
                        LayoutKind::TileLabel
                    },
                    text_lines: label,
                });
                if subtitled {
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: Rect {
                            x: cell_x + (cell - label_width) / 2,
                            y: group_y
                                .saturating_add(mark_height)
                                .saturating_add(inset)
                                .saturating_add(title_size.line_height() * byline_offset),
                            width: label_width,
                            height: caption,
                        },
                        kind: if cover {
                            LayoutKind::CoverByline
                        } else {
                            LayoutKind::TileSubtitle
                        },
                        text_lines: vec![one_line(&tile.subtitle, label_width, FontSize::Caption)],
                    });
                }
                if valued {
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: Rect {
                            x: cell_x + (cell - label_width) / 2,
                            y: group_y
                                .saturating_add(mark_height)
                                .saturating_add(inset)
                                .saturating_add(title_size.line_height() * title_lines)
                                .saturating_add(caption * i32::from(subtitled)),
                            width: label_width,
                            height: caption,
                        },
                        kind: LayoutKind::TileValue,
                        text_lines: vec![one_line(&tile.value, label_width, FontSize::Caption)],
                    });
                }
                // Both corner chips are square and the same size, so a tile
                // that carries a badge and a state reads as one pair rather
                // than two unrelated stickers. They are placed against the
                // body's corners, not the cell's, because the label band below
                // is the one part of the tile that is certainly text.
                let chip = caption.saturating_add(inset);
                let chip_inset = metrics.rule_thickness().saturating_mul(2);
                // A muted card drops its chip: a grid of cards that cannot be
                // used yet is explained once by the screen rather than by a
                // cross on every one of them. A square tile stands among
                // working tiles, so it keeps the mark that says why it refuses
                // a tap; without it, it is just a tile that appears broken.
                let chip_muted = muted && *shape == TileShape::Card;
                if tile.state.glyph().is_some() && !chip_muted {
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: Rect {
                            x: cell_x + cell - chip - chip_inset,
                            y: cell_y + chip_inset,
                            width: chip,
                            height: chip,
                        },
                        kind: LayoutKind::TileState(tile.state),
                        text_lines: Vec::new(),
                    });
                }
                if !tile.badge.is_empty() {
                    let badge: String = tile.badge.chars().take(TILE_BADGE_LIMIT).collect();
                    // Keep an app's count close to its icon. A cover or
                    // a tile with a state keeps its paired corner chips.
                    let digits = badge.strip_suffix('+').unwrap_or(&badge);
                    let count = *shape == TileShape::Square
                        && tile.picture.is_none()
                        && tile.state == TileState::Normal
                        && !digits.is_empty()
                        && digits.bytes().all(|byte| byte.is_ascii_digit());
                    let height = if count { caption + inset / 2 } else { chip };
                    let width = if count && badge.len() == 1 {
                        height
                    } else {
                        max_i32(
                            height,
                            measure_text(&badge, FontSize::Caption).0 + inset * 2,
                        )
                    };
                    let beside = (cell - mark_width) / 2 + mark_width;
                    let (x, y) =
                        if count && beside + width + chip_inset <= cell && height <= mark_height {
                            (
                                cell_x + beside,
                                (group_y - height / 4).max(cell_y + chip_inset),
                            )
                        } else {
                            (cell_x + chip_inset, cell_y + chip_inset)
                        };
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: Rect {
                            x,
                            y,
                            width,
                            height,
                        },
                        kind: if count {
                            LayoutKind::TileCount
                        } else {
                            LayoutKind::TileBadge
                        },
                        text_lines: vec![badge],
                    });
                }
            }
            let height = if rows == 0 {
                0
            } else {
                rows * cell_height + (rows - 1) * row_gap
            };
            layout.nodes[index].rect.height = height;
            y.saturating_add(height)
        }
        Node::PageRail { id, page, of } => {
            if *of > 1 {
                let rail_width = metrics.tenth_mm(4).max(1);
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x: x.saturating_add(width)
                            .saturating_add(metrics.space(Space::Tight)),
                        y,
                        width: rail_width,
                        height: bottom.saturating_sub(y),
                    },
                    kind: LayoutKind::PageRail {
                        page: (*page).min(of.saturating_sub(1)),
                        of: *of,
                    },
                    text_lines: Vec::new(),
                });
            }
            y
        }
        Node::Stepper {
            id,
            label,
            less,
            more,
            less_state,
            more_state,
            fill,
        } => {
            // Square controls at both ends, the reading between them. Square
            // because a stepper is two targets side by side and a finger is
            // round: making them the height of the row and no wider is what
            // keeps the gap between minus and plus wide enough that neither is
            // hit by accident.
            let row = metrics.touch_target_default();
            let side = row.min(width / 3).max(1);
            let middle = width.saturating_sub(side.saturating_mul(2)).max(1);
            let control =
                |action: &BarAction, state: ControlState, fallback: Glyph, at: i32| LayoutNode {
                    id: *id,
                    rect: Rect {
                        x: at,
                        y,
                        width: side,
                        height: row,
                    },
                    kind: LayoutKind::StepperControl(
                        action.action,
                        state,
                        action.glyph.unwrap_or(fallback),
                    ),
                    text_lines: Vec::new(),
                };
            layout
                .nodes
                .push(control(less, *less_state, Glyph::Minus, x));
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x: x.saturating_add(side),
                    y,
                    width: middle,
                    height: row,
                },
                kind: LayoutKind::StepperValue,
                text_lines: vec![clamp_lines(label, middle, FontSize::Body, 1)],
            });
            layout.nodes.push(control(
                more,
                *more_state,
                Glyph::Plus,
                x.saturating_add(side).saturating_add(middle),
            ));
            let mut cursor = y.saturating_add(row);
            if let Some(fill) = fill {
                let track = metrics.tenth_mm(8);
                cursor = cursor.saturating_add(metrics.space(Space::Tight));
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x,
                        y: cursor,
                        width,
                        height: track,
                    },
                    kind: LayoutKind::StepperTrack(*fill),
                    text_lines: Vec::new(),
                });
                cursor = cursor.saturating_add(track);
            }
            cursor
        }
        Node::Choice {
            id,
            prompt,
            options,
            selected,
            freeform,
        } => {
            let gap = metrics.space(Space::Tight);
            let row_height = metrics.touch_target_default();
            let mut cursor = y;
            if !prompt.is_empty() {
                let lines = wrap_text(prompt, width, FontSize::Body);
                let height = lines.len() as i32 * FontSize::Body.line_height();
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x,
                        y: cursor,
                        width,
                        height,
                    },
                    kind: LayoutKind::ChoicePrompt,
                    text_lines: lines,
                });
                cursor = cursor
                    .saturating_add(height)
                    .saturating_add(metrics.space(Space::Small));
            }
            for (index, option) in options.iter().take(MAX_CHOICE_OPTIONS).enumerate() {
                if layout.nodes.len() >= MAX_LAYOUT_NODES {
                    break;
                }
                let chosen = selected.is_some_and(|selected| usize::from(selected) == index);
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x,
                        y: cursor,
                        width,
                        height: row_height,
                    },
                    kind: LayoutKind::ChoiceOption(option.action, chosen),
                    text_lines: vec![option.label.clone()],
                });
                cursor = cursor.saturating_add(row_height).saturating_add(gap);
            }
            if let Some(freeform) = freeform {
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x,
                        y: cursor,
                        width,
                        height: row_height,
                    },
                    kind: LayoutKind::ChoiceFreeform(freeform.action),
                    text_lines: vec![freeform.placeholder.clone()],
                });
                cursor = cursor.saturating_add(row_height).saturating_add(gap);
            }
            cursor.saturating_sub(gap)
        }
        Node::Banner {
            id,
            level,
            text,
            action,
        } => {
            let plan = plan_banner(
                text,
                *level,
                action.as_ref().map(|action| action.label.as_str()),
                width,
                metrics,
            );
            let padding = metrics.space(Space::Small);
            let fine = typography() >= Typography::Fine;
            let count = plan.lines.len();
            // From Fine the words are a node of their own, set in the middle
            // of the band they own: the whole banner when the action is
            // beside them or there is none, the part above the action when
            // it is under them. The banner is then only its surface.
            let words = fine.then(|| {
                let band = match &plan.action {
                    Some(button) if !button.beside => banner_height_for_lines(count, metrics),
                    _ => plan.height,
                };
                let tall = i32::try_from(count)
                    .unwrap_or(0)
                    .saturating_mul(FontSize::Body.line_height());
                LayoutNode {
                    id: *id,
                    rect: Rect {
                        x: x.saturating_add(padding),
                        y: y.saturating_add((band - tall) / 2),
                        width: max(1, width - 2 * padding),
                        height: tall,
                    },
                    kind: LayoutKind::BannerWords(*level, plan.marked),
                    text_lines: Vec::new(),
                }
            });
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height: plan.height,
                },
                kind: LayoutKind::Banner(*level),
                text_lines: if fine { Vec::new() } else { plan.lines.clone() },
            });
            if let Some(mut words) = words {
                words.text_lines = plan.lines;
                layout.nodes.push(words);
            }
            if let (Some(action), Some(button)) = (action, plan.action) {
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x: x.saturating_add(width)
                            .saturating_sub(padding + button.width),
                        y: if button.beside {
                            y.saturating_add((plan.height - button.height) / 2)
                        } else {
                            y.saturating_add(plan.height)
                                .saturating_sub(padding)
                                .saturating_sub(button.height)
                        },
                        width: button.width,
                        height: button.height,
                    },
                    kind: LayoutKind::BannerAction(action.action),
                    text_lines: vec![button.label],
                });
            }
            y.saturating_add(plan.height)
        }
        Node::Splash {
            id,
            glyph,
            title,
            summary,
        } => {
            // Give the instructions the full column before a following
            // command or field loses its space, even on a tall panel.
            let compact = typography() >= Typography::Fine && bar_room_given_up();
            let gap = metrics.space(if compact { Space::Tight } else { Space::Medium });
            let mark = metrics.tenth_mm(if legacy_typography() { 140 } else { 80 });
            let text_width = max(1, if compact { width } else { width * 3 / 4 });
            let title_lines = wrap_text(title, text_width, FontSize::Title);
            let title_height = title_lines.len() as i32 * FontSize::Title.line_height();
            let summary_lines = if summary.is_empty() {
                Vec::new()
            } else {
                wrap_text(summary, text_width, FontSize::Body)
            };
            let summary_height = summary_lines.len() as i32 * FontSize::Body.line_height();
            let mut stack = title_height;
            if summary_height > 0 {
                stack = stack.saturating_add(summary_height).saturating_add(gap);
            }
            // A decorative mark can give way. Keep the title, instructions
            // and every control at the requested size.
            let glyph =
                glyph.filter(|_| !compact || stack + mark + gap <= bottom.saturating_sub(y));
            if glyph.is_some() {
                stack = stack.saturating_add(mark).saturating_add(gap);
            }
            // The band it was handed, or its own height if that band turned
            // out to be smaller -- a splash that centred itself inside a
            // negative remainder would be drawn above the bar it was pushed
            // under.
            let band = max(stack, bottom.saturating_sub(y));
            let mut cursor = y.saturating_add((band - stack) / 2);
            let text_x = x.saturating_add((width - text_width) / 2);
            if let Some(glyph) = glyph {
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x: x.saturating_add((width - mark) / 2),
                        y: cursor,
                        width: mark,
                        height: mark,
                    },
                    kind: LayoutKind::SplashGlyph(glyph),
                    text_lines: Vec::new(),
                });
                cursor = cursor.saturating_add(mark).saturating_add(gap);
            }
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x: text_x,
                    y: cursor,
                    width: text_width,
                    height: title_height,
                },
                kind: LayoutKind::SplashTitle,
                text_lines: title_lines,
            });
            cursor = cursor.saturating_add(title_height);
            if summary_height > 0 {
                cursor = cursor.saturating_add(gap);
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x: text_x,
                        y: cursor,
                        width: text_width,
                        height: summary_height,
                    },
                    kind: LayoutKind::SplashText,
                    text_lines: summary_lines,
                });
                cursor = cursor.saturating_add(summary_height);
            }
            max(cursor, y.saturating_add(band))
        }
        Node::Skeleton { id, lines } => {
            let band = skeleton_band(metrics);
            let mut count = i32::from((*lines).clamp(1, 12));
            if landscape::compact(metrics) {
                // These are placeholders for pending rows. Draw only whole placeholders.
                let gap = skeleton_gap(metrics);
                count = count.min(((bottom - y + gap) / (band + gap).max(1)).max(1));
            }
            let height = count * band + (count - 1) * skeleton_gap(metrics);
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height,
                },
                kind: LayoutKind::Skeleton,
                text_lines: vec![count.to_string()],
            });
            y.saturating_add(height)
        }
        Node::Activity {
            id,
            label,
            progress,
            cancel,
            transferred,
            failure,
        } => {
            let gap = metrics.space(Space::Small);
            let mut cursor = y;
            let lines = wrap_text(label, width, FontSize::Body);
            let label_height = lines.len() as i32 * FontSize::Body.line_height();
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y: cursor,
                    width,
                    height: label_height,
                },
                kind: LayoutKind::ActivityLabel,
                text_lines: lines,
            });
            cursor = cursor.saturating_add(label_height).saturating_add(gap);
            if let Some(progress) = progress {
                let height = metrics.tenth_mm(20);
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x,
                        y: cursor,
                        width,
                        height,
                    },
                    kind: LayoutKind::ActivityProgress,
                    text_lines: vec![progress.coarse().to_string()],
                });
                cursor = cursor.saturating_add(height).saturating_add(gap);
            }
            // Under the bar, because it is the bar's caption. Set even when
            // there is no bar: "4.2 MB" alone is a truthful report of an
            // unknown-length download, and a fabricated percentage is not.
            if let Some((received, total)) = transferred {
                let text = match total {
                    Some(total) => format!("{} of {}", byte_size(*received), byte_size(*total)),
                    None => byte_size(*received),
                };
                let height = FontSize::Caption.line_height();
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x,
                        y: cursor,
                        width,
                        height,
                    },
                    kind: LayoutKind::ActivityBytes,
                    text_lines: vec![text],
                });
                cursor = cursor.saturating_add(height).saturating_add(gap);
            }
            if let Some(failure) = failure {
                let lines = wrap_text(&failure.reason, width, FontSize::Caption);
                let height = lines.len() as i32 * FontSize::Caption.line_height();
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x,
                        y: cursor,
                        width,
                        height,
                    },
                    kind: LayoutKind::ActivityFailure,
                    text_lines: lines,
                });
                cursor = cursor.saturating_add(height).saturating_add(gap);
            }
            if let Some(cancel) = cancel {
                let height = metrics.touch_target_default();
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x,
                        y: cursor,
                        width,
                        height,
                    },
                    kind: LayoutKind::ChoiceFreeform(cancel.action),
                    text_lines: vec![cancel.label.clone()],
                });
                cursor = cursor.saturating_add(height).saturating_add(gap);
            }
            cursor.saturating_sub(gap)
        }
        Node::Terminal {
            id,
            rows,
            cursor,
            look,
            styles,
        } => {
            let (cell_width, cell_height) = terminal_cell();
            let columns = (width / max(1, cell_width)).clamp(0, MAX_TERMINAL_COLUMNS as i32);
            let visible_rows = if legacy_typography() && !flow_height_bound() {
                usize::MAX
            } else {
                usize::try_from(max(0, bottom.saturating_sub(y)) / max(1, cell_height)).unwrap_or(0)
            };
            let lines: Vec<String> = rows
                .iter()
                .take(MAX_TERMINAL_ROWS)
                .take(visible_rows)
                // Clipped, never wrapped. A row that overflowed onto the next
                // one would shift every row below it and the grid would stop
                // being a grid.
                .map(|row| terminal_row_prefix(row, columns as usize))
                .collect();
            let height = lines.len() as i32 * cell_height;
            if *look != TerminalLook::Paper && height > 0 {
                // Edge to edge, not the grid's own width: a dark block inset
                // by the page margins reads as a picture of a terminal on a
                // sheet of paper rather than as the screen.
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x: 0,
                        y,
                        width: metrics.width,
                        height,
                    },
                    kind: LayoutKind::TerminalField(*look),
                    text_lines: Vec::new(),
                });
            }
            // Styled cells are left out of the grid and drawn by their runs,
            // so a coloured letter is not laid over a plain one.
            let plain: Vec<String> = lines
                .iter()
                .enumerate()
                .map(|(row, line)| {
                    let runs = styles.get(row).map_or(&[][..], Vec::as_slice);
                    terminal_blank_runs(line, runs)
                })
                .collect();
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width: columns * cell_width,
                    height,
                },
                kind: LayoutKind::TerminalGrid,
                text_lines: plain,
            });
            for (row, line) in lines.iter().enumerate() {
                for run in styles.get(row).map_or(&[][..], Vec::as_slice) {
                    if run.style.is_plain() || run.length == 0 {
                        continue;
                    }
                    let start = i32::from(run.start);
                    if start >= columns {
                        continue;
                    }
                    let length = i32::from(run.length).min(columns - start);
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: Rect {
                            x: x.saturating_add(start * cell_width),
                            y: y.saturating_add(row as i32 * cell_height),
                            width: length * cell_width,
                            height: cell_height,
                        },
                        kind: LayoutKind::TerminalRun(run.style),
                        text_lines: vec![terminal_columns(
                            line,
                            usize::from(run.start),
                            length as usize,
                        )],
                    });
                }
            }
            if let Some(caret) = cursor {
                let row = i32::from(caret.row);
                let column = i32::from(caret.column);
                if row < lines.len() as i32 && column < columns {
                    // The character underneath travels with the cursor so the
                    // cell can be repainted on its own: a cursor that needed
                    // its row redrawn would cost a refresh the width of the
                    // panel every time it moved one place.
                    let (under, under_width) = lines
                        .get(row as usize)
                        .map_or((' ', 1), |line| terminal_cell_at(line, column as usize));
                    layout.nodes.push(LayoutNode {
                        id: *id,
                        rect: Rect {
                            x: x.saturating_add(column * cell_width),
                            y: y.saturating_add(row * cell_height),
                            width: cell_width.saturating_mul(under_width as i32),
                            height: cell_height,
                        },
                        kind: LayoutKind::TerminalCursor,
                        text_lines: vec![under.to_string()],
                    });
                }
            }
            y.saturating_add(height)
        }
        Node::Toggle {
            id,
            action,
            label,
            summary,
            on,
            state,
        } => layout_toggle(
            *id,
            *action,
            (label, summary),
            *on,
            *state,
            Rect {
                x,
                y,
                width,
                height: 0,
            },
            metrics,
            layout,
        ),
        Node::SelectionBar { id, count, actions } => {
            layout_selection_bar(*id, *count, actions, x, y, width, metrics, layout)
        }
        Node::Options {
            id,
            prompt,
            options,
            selected,
            page,
            previous,
            next,
        } => layout_options(
            *id,
            prompt,
            options,
            (*selected, *page),
            (*previous, *next),
            Rect {
                x,
                y,
                width,
                height: 0,
            },
            metrics,
            layout,
        ),
        Node::Code {
            id,
            payload,
            caption,
        } => {
            let side = code_side(width, metrics);
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x: x.saturating_add((width - side) / 2),
                    y,
                    width: side,
                    height: side,
                },
                kind: LayoutKind::Code,
                text_lines: vec![payload.clone()],
            });
            let mut cursor = y.saturating_add(side);
            let lines = code_caption_lines(caption, width);
            if !lines.is_empty() {
                cursor = cursor.saturating_add(metrics.space(Space::Tight));
                let height =
                    i32::try_from(lines.len()).unwrap_or(1) * FontSize::Caption.line_height();
                layout.nodes.push(LayoutNode {
                    id: *id,
                    rect: Rect {
                        x,
                        y: cursor,
                        width,
                        height,
                    },
                    kind: LayoutKind::CodeCaption,
                    text_lines: lines,
                });
                cursor = cursor.saturating_add(height);
            }
            cursor
        }
        Node::Steps {
            id,
            current,
            total,
            labels,
        } => {
            let total = (*total).clamp(1, MAX_STEPS as u8);
            let current = (*current).min(total - 1);
            let line = FontSize::Caption.line_height();
            let marks = steps_marks_width(total, metrics);
            let text = one_line(
                &steps_text(current, total, labels),
                max(1, width - marks - metrics.space(Space::Small)),
                FontSize::Caption,
            );
            layout.nodes.push(LayoutNode {
                id: *id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height: line,
                },
                kind: LayoutKind::Steps(current, total),
                text_lines: vec![text],
            });
            y.saturating_add(line)
        }
    }
}

/// How tall a row of one line of label and, when there is one, one line of
/// summary is: the pitch a toggle and an option keep whatever their words.
///
/// The `Node::Rows` arithmetic for a row whose title and summary each fit on a
/// line, so a toggle set between two rows is the height of either of them.
#[must_use]
pub fn one_line_row_height(metrics: &DisplayMetrics, summary: bool) -> i32 {
    let content = FontSize::Body.line_height().saturating_add(if summary {
        FontSize::Caption.line_height()
    } else {
        0
    });
    max(
        metrics.touch_target_default(),
        content.saturating_add(metrics.space(Space::Small) * 2),
    )
}

/// The column the switch takes at a toggle's trailing edge: a finger wide,
/// whatever the text size, because the switch is a control and not type.
fn toggle_switch_column(metrics: &DisplayMetrics) -> i32 {
    metrics.touch_target_default()
}

/// The track a toggle's switch is drawn in, inside its column: nine
/// millimetres by five, set against the trailing edge and centred on the row.
fn toggle_track(column: Rect, metrics: &DisplayMetrics) -> Rect {
    let width = metrics.tenth_mm(90).min(column.width);
    let height = metrics.tenth_mm(50).min(column.height);
    Rect {
        x: column.x + column.width - width,
        y: column.y + (column.height - height) / 2,
        width,
        height,
    }
}

#[allow(clippy::too_many_arguments)]
fn layout_toggle(
    id: NodeId,
    action: ActionId,
    (label, summary): (&str, &str),
    on: bool,
    state: ControlState,
    at: Rect,
    metrics: &DisplayMetrics,
    layout: &mut Layout,
) -> i32 {
    let Rect { x, y, width, .. } = at;
    let has_summary = !summary.is_empty();
    let height = one_line_row_height(metrics, has_summary);
    let switch = toggle_switch_column(metrics);
    let text_width = max(1, width - switch - metrics.space(Space::Small));
    let title = FontSize::Body.line_height();
    let under = if has_summary {
        FontSize::Caption.line_height()
    } else {
        0
    };
    let text_y = y + (height - title - under) / 2;
    layout.nodes.push(LayoutNode {
        id,
        rect: Rect {
            x,
            y,
            width,
            height,
        },
        kind: LayoutKind::Toggle(action, state),
        text_lines: Vec::new(),
    });
    layout.nodes.push(LayoutNode {
        id,
        rect: Rect {
            x,
            y: text_y,
            width: text_width,
            height: title,
        },
        kind: LayoutKind::ToggleLabel(state),
        text_lines: vec![one_line(label, text_width, FontSize::Body)],
    });
    if has_summary {
        layout.nodes.push(LayoutNode {
            id,
            rect: Rect {
                x,
                y: text_y + title,
                width: text_width,
                height: under,
            },
            kind: LayoutKind::RowSummary,
            text_lines: vec![one_line(summary, text_width, FontSize::Caption)],
        });
    }
    layout.nodes.push(LayoutNode {
        id,
        rect: Rect {
            x: x + width - switch,
            y,
            width: switch,
            height,
        },
        kind: LayoutKind::ToggleSwitch(on, state),
        text_lines: Vec::new(),
    });
    y.saturating_add(height)
}

/// How tall the selection bar is: a finger, or a line of type and its air
/// when that is more.
#[must_use]
pub fn selection_bar_height(metrics: &DisplayMetrics) -> i32 {
    max(
        metrics.touch_target_default(),
        FontSize::Body
            .line_height()
            .saturating_add(metrics.space(Space::Small) * 2),
    )
}

/// What the selection bar says about its count.
fn selection_count_text(count: u32) -> String {
    if count == 0 {
        "None selected".to_owned()
    } else {
        format!("{count} selected")
    }
}

#[allow(clippy::too_many_arguments)]
fn layout_selection_bar(
    id: NodeId,
    count: u32,
    actions: &[BarAction],
    x: i32,
    y: i32,
    width: i32,
    metrics: &DisplayMetrics,
    layout: &mut Layout,
) -> i32 {
    let padding = metrics.space(Space::Small);
    let height = selection_bar_height(metrics);
    let actions = &actions[..actions.len().min(MAX_SELECTION_ACTIONS)];
    // The count is measured first and given at most half the bar, and the
    // verbs share what is left equally, so a long verb is ellipsised in its
    // own share rather than taking a neighbour's.
    let count_text = one_line(
        &selection_count_text(count),
        max(1, width / 2 - padding * 2),
        FontSize::Body,
    );
    let count_width = measure_text(&count_text, FontSize::Body)
        .0
        .saturating_add(padding * 2);
    layout.nodes.push(LayoutNode {
        id,
        rect: Rect {
            x,
            y,
            width,
            height,
        },
        kind: LayoutKind::SelectionBar,
        text_lines: vec![count_text],
    });
    let shown = i32::try_from(actions.len()).unwrap_or(1).max(1);
    let share = max(1, (width - count_width) / shown);
    let mut right = x.saturating_add(width);
    for action in actions.iter().rev() {
        let label = one_line(&action.label, max(1, share - padding * 2), FontSize::Body);
        let wide = measure_text(&label, FontSize::Body)
            .0
            .saturating_add(padding * 2)
            .max(metrics.touch_target_minimum())
            .min(share);
        right = right.saturating_sub(wide);
        layout.nodes.push(LayoutNode {
            id,
            rect: Rect {
                x: right,
                y,
                width: wide,
                height,
            },
            kind: LayoutKind::SelectionAction(action.action),
            text_lines: vec![label],
        });
    }
    y.saturating_add(height)
}

/// How many rows one page of an option list holds on this panel at this text
/// size.
///
/// A function of the panel and the text size alone, so an application can
/// work out which page holds its answer, and which page is the last, before
/// it builds a screen. Counted for the worst screen an option list is put on:
/// the status band, a top bar and its rule, a one line prompt, the pager and a
/// bottom bar or bottom action, so a list that fits there fits everywhere, and
/// a screen without a bottom bar has the bar's height left over for a line of
/// its own.
#[must_use]
pub fn options_per_page(metrics: &DisplayMetrics, summaries: bool) -> usize {
    with_text_scale(metrics.text_scale, || {
        options_per_page_at_current_scale(metrics, summaries)
    })
}

/// The same count, at whatever text size is in force. Layout calls this
/// rather than [`options_per_page`], because a screen may set a text size of
/// its own in place of the reader's, and the rows have to be counted at the
/// size they are drawn at.
fn options_per_page_at_current_scale(metrics: &DisplayMetrics, summaries: bool) -> usize {
    {
        let gap = metrics.space(Space::Tight);
        // The top bar is drawn with a rule under it, and content starts below
        // the rule. Leaving the rule out counted a few pixels the panel does
        // not have, which on the odd panel and size was the difference
        // between the pager and the bottom action sharing a line.
        let chrome = metrics
            .status_band_height()
            .saturating_add(metrics.top_bar_height())
            .saturating_add(metrics.rule_thickness())
            .saturating_add(metrics.below_top_bar(Face::Text))
            .saturating_add(metrics.nav_bar_height());
        let prompt = FontSize::Body
            .line_height()
            .saturating_add(metrics.space(Space::Small));
        let pager = options_pager_height(metrics).saturating_add(gap);
        let room = metrics
            .height
            .saturating_sub(chrome)
            .saturating_sub(prompt)
            .saturating_sub(pager);
        let pitch = one_line_row_height(metrics, summaries).saturating_add(gap * 2);
        let rows = room.saturating_add(gap * 2) / pitch.max(1);
        usize::try_from(rows)
            .unwrap_or(1)
            .clamp(1, MAX_OPTIONS_PER_PAGE)
    }
}

/// How many pages an option list of `count` answers takes on this panel.
#[must_use]
pub fn options_pages(count: usize, metrics: &DisplayMetrics, summaries: bool) -> usize {
    count
        .min(MAX_OPTIONS)
        .div_ceil(options_per_page(metrics, summaries))
        .max(1)
}

/// The band under an option list's rows that turns its pages.
fn options_pager_height(metrics: &DisplayMetrics) -> i32 {
    max(
        metrics.touch_target_default(),
        FontSize::Caption.line_height(),
    )
}

#[allow(clippy::too_many_arguments)]
fn layout_options(
    id: NodeId,
    prompt: &str,
    options: &[OptionRow],
    (selected, page): (Option<u16>, u16),
    (previous, next): (ActionId, ActionId),
    at: Rect,
    metrics: &DisplayMetrics,
    layout: &mut Layout,
) -> i32 {
    let Rect { x, y, width, .. } = at;
    let gap = metrics.space(Space::Tight);
    let padding = metrics.space(Space::Small);
    let options = &options[..options.len().min(MAX_OPTIONS)];
    let summaries = options.iter().any(|option| !option.summary.is_empty());
    let per_page = options_per_page_at_current_scale(metrics, summaries);
    let pages = options.len().div_ceil(per_page).max(1);
    let page = usize::from(page).min(pages - 1);
    let mut cursor = y;
    if !prompt.is_empty() {
        let line = FontSize::Body.line_height();
        layout.nodes.push(LayoutNode {
            id,
            rect: Rect {
                x,
                y: cursor,
                width,
                height: line,
            },
            kind: LayoutKind::ChoicePrompt,
            text_lines: vec![one_line(prompt, width, FontSize::Body)],
        });
        cursor = cursor.saturating_add(line).saturating_add(padding);
    }
    let height = one_line_row_height(metrics, summaries);
    let mark = row_mark_column(metrics);
    let text_x = x.saturating_add(mark).saturating_add(padding);
    let text_width = max(1, width - mark - padding * 2);
    let title = FontSize::Body.line_height();
    let under = if summaries {
        FontSize::Caption.line_height()
    } else {
        0
    };
    let first = page * per_page;
    let top = cursor;
    for (index, option) in options.iter().enumerate().skip(first).take(per_page) {
        if layout.nodes.len() + 8 > MAX_LAYOUT_NODES {
            break;
        }
        if index > first {
            layout.nodes.push(LayoutNode {
                id,
                rect: Rect {
                    x: text_x,
                    y: cursor,
                    width: max(1, width - mark - padding),
                    height: metrics.rule_thickness(),
                },
                kind: LayoutKind::RowRule,
                text_lines: Vec::new(),
            });
            cursor = cursor.saturating_add(gap);
        }
        let chosen = selected.is_some_and(|selected| usize::from(selected) == index);
        let text_y = cursor + (height - title - under) / 2;
        layout.nodes.push(LayoutNode {
            id,
            rect: Rect {
                x,
                y: cursor,
                width,
                height,
            },
            kind: LayoutKind::OptionRow(option.action, chosen),
            text_lines: Vec::new(),
        });
        layout.nodes.push(LayoutNode {
            id,
            rect: Rect {
                x: text_x,
                y: text_y,
                width: text_width,
                height: title,
            },
            kind: LayoutKind::OptionLabel,
            text_lines: vec![one_line(&option.label, text_width, FontSize::Body)],
        });
        if !option.summary.is_empty() {
            layout.nodes.push(LayoutNode {
                id,
                rect: Rect {
                    x: text_x,
                    y: text_y + title,
                    width: text_width,
                    height: under,
                },
                kind: LayoutKind::RowSummary,
                text_lines: vec![one_line(&option.summary, text_width, FontSize::Caption)],
            });
        }
        cursor = cursor.saturating_add(height).saturating_add(gap);
    }
    if pages == 1 {
        return cursor.saturating_sub(gap).max(top);
    }
    // A short last page keeps the room of a full one, so the pager stays
    // under the finger that turned to it instead of rising to meet the rows.
    let pitch = height.saturating_add(gap * 2);
    let rows = i32::try_from(per_page).unwrap_or(1);
    let band_y = top
        .saturating_add(pitch.saturating_mul(rows))
        .saturating_sub(gap);
    let band = Rect {
        x,
        y: band_y,
        width,
        height: options_pager_height(metrics),
    };
    layout.nodes.push(LayoutNode {
        id,
        rect: band,
        kind: LayoutKind::PagePosition,
        text_lines: vec![format!("{} of {pages}", page + 1)],
    });
    let side = min(metrics.touch_target_default(), width / 3);
    if page > 0 {
        layout.nodes.push(LayoutNode {
            id,
            rect: Rect {
                width: side,
                ..band
            },
            kind: LayoutKind::PagePrevious(previous),
            text_lines: Vec::new(),
        });
    }
    if page + 1 < pages {
        layout.nodes.push(LayoutNode {
            id,
            rect: Rect {
                x: band.x + band.width - side,
                width: side,
                ..band
            },
            kind: LayoutKind::PageNext(next),
            text_lines: Vec::new(),
        });
    }
    band_y.saturating_add(band.height)
}

/// The side of the square a code is drawn in: the column, up to
/// [`CODE_SIDE_TENTH_MM`].
#[must_use]
pub fn code_side(width: i32, metrics: &DisplayMetrics) -> i32 {
    max(0, width.min(metrics.tenth_mm(CODE_SIDE_TENTH_MM)))
}

/// A code's caption, wrapped to the column and cut at two lines.
fn code_caption_lines(caption: &str, width: i32) -> Vec<String> {
    if caption.is_empty() {
        return Vec::new();
    }
    let lines = wrap_text(caption, width, FontSize::Caption);
    if lines.len() <= 2 {
        return lines;
    }
    wrap_text(
        &clamp_lines(caption, width, FontSize::Caption, 2),
        width,
        FontSize::Caption,
    )
    .into_iter()
    .take(2)
    .collect()
}

/// The words a step indicator sets: "Step 2 of 4", and the step's name after
/// a colon when it has one.
fn steps_text(current: u8, total: u8, labels: &[String]) -> String {
    let position = format!("Step {} of {total}", u16::from(current) + 1);
    match labels
        .get(usize::from(current))
        .filter(|label| !label.is_empty())
    {
        Some(label) if labels.len() == usize::from(total) => format!("{position}: {label}"),
        _ => position,
    }
}

/// One step's mark, and the gap after it, in pixels. Physical rather than
/// scaled with the type, like every other mark that is not a letter.
fn steps_mark(metrics: &DisplayMetrics) -> (i32, i32) {
    (metrics.tenth_mm(16).max(2), metrics.tenth_mm(12).max(1))
}

/// The run of marks at a step indicator's trailing edge.
fn steps_marks_width(total: u8, metrics: &DisplayMetrics) -> i32 {
    let (mark, gap) = steps_mark(metrics);
    let total = i32::from(total);
    mark.saturating_mul(total)
        .saturating_add(gap.saturating_mul(total.saturating_sub(1)))
}

/// The width a row's badge takes whatever it says: the width of "999+" in
/// the caption figures, with air either side.
#[must_use]
pub fn row_badge_width(metrics: &DisplayMetrics) -> i32 {
    figures_width("999+", FontSize::Caption, Face::Text)
        .saturating_add(metrics.space(Space::Tight) * 2)
}

/// What a badge says. Past 999 the number stops being read and starts being
/// counted, so it stops there.
fn badge_text(count: u32) -> String {
    if count > 999 {
        "999+".to_owned()
    } else {
        count.to_string()
    }
}

/// The distance from one secret dot to the next.
fn secret_dot_pitch(metrics: &DisplayMetrics) -> i32 {
    let (dot, gap) = secret_dot(metrics);
    dot.saturating_add(gap)
}

/// A secret dot's diameter and the gap after it: a third of the body em, and
/// a little less again between them.
fn secret_dot(metrics: &DisplayMetrics) -> (i32, i32) {
    let em = FontSize::Body.em_in(Face::Text);
    let _ = metrics;
    (max(2, em / 3), max(1, em / 4))
}

/// How many caption lines the note under a field takes: the longer of the
/// hint and the error, and never more than two.
///
/// Measured across both rather than across whichever is showing, so an error
/// arriving in place of a hint of the same length moves nothing on the panel.
fn field_note_lines(hint: Option<&str>, error: Option<&str>, width: i32) -> usize {
    [hint, error]
        .into_iter()
        .flatten()
        .filter(|text| !text.is_empty())
        .map(|text| wrap_text(text, width, FontSize::Caption).len().max(1))
        .max()
        .unwrap_or(0)
        .min(2)
}

/// The height a banner's action takes: a finger, or a line of type when that
/// is taller.
fn banner_action_height(metrics: &DisplayMetrics) -> i32 {
    max(metrics.touch_target_default(), FontSize::Body.line_height())
}

/// The column a banner's mark takes ahead of its words.
fn notice_column(metrics: &DisplayMetrics) -> i32 {
    FontSize::Body
        .line_height()
        .saturating_add(metrics.space(Space::Tight))
}

/// The column a banner laid out before [`Typography::Fine`] gives its mark:
/// a success and an error had one, info and attention none.
fn banner_mark_column(level: BannerLevel, metrics: &DisplayMetrics) -> i32 {
    match level {
        BannerLevel::Info | BannerLevel::Attention => 0,
        BannerLevel::Success | BannerLevel::Error => notice_column(metrics),
    }
}

/// The mark a banner sets ahead of its words.
fn banner_mark(level: BannerLevel) -> Vec<vector::Shape> {
    match level {
        BannerLevel::Info => vector::notice(vector::NoticeMark::Note),
        BannerLevel::Attention => vector::notice(vector::NoticeMark::Caution),
        BannerLevel::Success => vector::shapes(Glyph::Check),
        BannerLevel::Error => vector::notice(vector::NoticeMark::Fault),
    }
}

/// How a banner is laid out: its words, its height, and where its action
/// goes.
struct BannerPlan {
    lines: Vec<String>,
    height: i32,
    action: Option<BannerButton>,
    /// Whether the words stand in from a column holding the level's mark.
    marked: bool,
}

struct BannerButton {
    label: String,
    width: i32,
    height: i32,
    /// At the end of the words rather than on a line under them.
    beside: bool,
}

/// Lays out a banner `width` wide, with an action labelled `label` if it has
/// one.
///
/// In [`Typography::Fine`] the action goes at the end of the words when they
/// still fit in two lines beside it, the way a notice on any other system
/// carries its one button. On a line of its own it made a grey slab twice the
/// height of a one-line notice, with a button floating in its far corner.
/// Words that need more than two lines beside it, or more than half the
/// banner's measure, keep the whole measure and the action goes under them:
/// "Sign in again" at the largest text size would otherwise leave the reason
/// three words a line.
fn plan_banner(
    text: &str,
    level: BannerLevel,
    label: Option<&str>,
    width: i32,
    metrics: &DisplayMetrics,
) -> BannerPlan {
    if typography() < Typography::Fine {
        return plan_banner_with(
            text,
            label,
            width,
            banner_mark_column(level, metrics),
            false,
            metrics,
        );
    }
    let column = notice_column(metrics);
    let marked = plan_banner_with(text, label, width, column, true, metrics);
    // A success and an error always carried their mark. Info and attention
    // gained one in Fine, and take it only where it costs no height: on a
    // small panel at the largest size, a column for the mark put the notice
    // a line taller and pushed the last row of a page off it.
    if matches!(level, BannerLevel::Info | BannerLevel::Attention) {
        let plain = plan_banner_with(text, label, width, 0, true, metrics);
        if plain.height < marked.height {
            return plain;
        }
    }
    marked
}

/// [`plan_banner`] with the mark's column decided: `column` wide, or none.
/// `beside` allows the action at the end of the words.
fn plan_banner_with(
    text: &str,
    label: Option<&str>,
    width: i32,
    column: i32,
    beside: bool,
    metrics: &DisplayMetrics,
) -> BannerPlan {
    let padding = metrics.space(Space::Small);
    let tight = metrics.space(Space::Tight);
    let measure = max(1, width - 2 * padding - column);
    let button = label.map(|label| {
        let inner = max(1, width - 2 * padding);
        let label = one_line(label, max(1, inner - 2 * padding), FontSize::Body);
        let wide = measure_text(&label, FontSize::Body)
            .0
            .saturating_add(2 * padding)
            .max(metrics.touch_target_minimum())
            .min(inner);
        (label, wide)
    });
    if let Some((label, wide)) = button.as_ref() {
        let room = measure - padding - wide;
        if beside && room * 2 >= measure {
            let lines = wrap_text(text, room, FontSize::Body);
            if lines.len() <= 2 {
                let words = banner_height_for_lines(lines.len(), metrics);
                // As tall as the words leave room for, so the button sits
                // inside the banner with the same margin above and below it,
                // and never shorter than a fingertip.
                let finger = words
                    .saturating_sub(2 * tight)
                    .max(metrics.touch_target_minimum())
                    .min(banner_action_height(metrics));
                return BannerPlan {
                    lines,
                    height: max(words, finger.saturating_add(2 * tight)),
                    action: Some(BannerButton {
                        label: label.clone(),
                        width: *wide,
                        height: finger,
                        beside: true,
                    }),
                    marked: column > 0,
                };
            }
        }
    }
    let lines = wrap_text(text, measure, FontSize::Body);
    let words = banner_height_for_lines(lines.len(), metrics);
    let finger = banner_action_height(metrics);
    BannerPlan {
        lines,
        height: if button.is_some() {
            words.saturating_add(finger).saturating_add(tight)
        } else {
            words
        },
        action: button.map(|(label, width)| BannerButton {
            label,
            width,
            height: finger,
            beside: false,
        }),
        marked: column > 0,
    }
}

/// The character grid a terminal on `screen` will actually be given.
///
/// An application feeding a pseudo-terminal has to know the grid *before* it
/// has any output to put in it, and it must be the same grid the panel will
/// show, or the shell wraps its lines in one place and the reader sees them
/// wrap in another. So the screen is laid out with an empty terminal and the
/// space left over is measured: the answer comes from the layout engine itself
/// rather than from an application's arithmetic about bars and keyboards.
///
/// Returns `(0, 0)` for a screen with no terminal on it.
#[must_use]
pub fn terminal_grid_for(screen: &Screen, metrics: &DisplayMetrics) -> (u16, u16) {
    // Measured with the status band in place, because it will be there when
    // the screen is drawn. Without it the grid came back two rows too tall,
    // and a terminal two rows too tall does not scroll: it pushes the keys it
    // shares the screen with off the bottom of the panel, which is where the
    // space bar went.
    // Back is asked for because a top bar with a control in it is never
    // shorter than one without, and only heights matter here.
    //
    // A reading screen is drawn with no band, always: the band is withheld
    // from it, and a reading screen that hides its top bar is laid out with
    // the bar drawn over the page rather than above it. Measured with a band
    // it never has, such a terminal is given rows short of the panel it is
    // drawn on, and the space the hidden bar gave back sits empty under it.
    //
    // Its bar, when it hides one, is measured as out of sight. Called back,
    // the bar is drawn over the top rows rather than pushing them down, so
    // the grid is the same either way, and a bar laid out last over the
    // page is not something under the terminal that ends it.
    let layout = if screen.reading {
        let mut bare;
        let measured = if screen.auto_hide_top_bar {
            bare = screen.clone();
            bare.top_bar = None;
            &bare
        } else {
            screen
        };
        measured.layout_with(metrics, &Chrome::with_back(true))
    } else {
        screen.layout_with(metrics, &Chrome::measuring(true))
    };
    let content = layout.content;
    let Some(terminal) = layout
        .nodes
        .iter()
        .find(|node| node.kind == LayoutKind::TerminalGrid)
    else {
        return (0, 0);
    };
    let bottom = content.y.saturating_add(content.height);
    // The room between the top of the terminal and whatever is under it,
    // rather than what is left at the bottom of the panel. Those were the same
    // number until the keys were anchored to the foot: now the last thing on
    // the screen always ends at the bottom edge, and measuring the remainder
    // there says a terminal gets no rows at all.
    // The flow gap between the terminal and that next node is not a terminal
    // row. Including it can negotiate one row more than layout can draw.
    let floor = layout
        .nodes
        .iter()
        .filter(|node| {
            !matches!(
                node.kind,
                LayoutKind::TerminalGrid
                    | LayoutKind::TerminalField(_)
                    | LayoutKind::TerminalCursor
            ) && node.rect.y >= terminal.rect.y.saturating_add(terminal.rect.height)
        })
        .map(|node| node.rect.y)
        .min();
    let available = floor.map_or_else(
        || bottom.saturating_sub(terminal.rect.y),
        |floor| {
            min(floor, bottom)
                .saturating_sub(terminal.rect.y)
                .saturating_sub(metrics.space(Space::Tight))
        },
    );
    // Counted in the cells the terminal is drawn in, which follow the
    // screen's own size when it has one.
    with_text_scale(screen.text_scale.unwrap_or(metrics.text_scale), || {
        terminal_grid(terminal.rect.width, available)
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FontSize {
    /// Dense monospace terminal text; interface labels retain their usual sizes.
    Terminal,
    Caption,
    /// A line about the content set beside it: [`Node::Secondary`], which
    /// applications use for metadata and for the sentence telling the owner
    /// what to do. The caption's size until protocol 17, and a step above it
    /// since; see [`FontSize::tenth_mm`].
    Note,
    Body,
    Title,
    Heading,
}

impl FontSize {
    /// The em size in tenths of a millimetre.
    ///
    /// Type is specified physically for the same reason every other measurement
    /// in this layer is: Kobo panels run from about 212 to 300 pixels per inch,
    /// so a pixel size would be a different physical size on every model.
    ///
    /// The scale used to be set against a printed paperback: body at 3.6 mm,
    /// heading at 6.8 mm. That was the wrong reference. A paperback is a page of
    /// running prose and nothing else; an interface is a page of labels, and
    /// every mainstream platform sets its interface well under book size. iOS
    /// body is 2.65 mm and its largest title 5.3 mm; Android's body-large is
    /// 2.82 mm and its headline-small 4.23 mm. Against those a 6.8 mm heading is
    /// not emphatic, it is a children's book, and it is the single loudest
    /// reason these screens read as toys.
    ///
    /// The deciding argument is that a reader who wants larger type already has
    /// it. [`TextScale`] offers 120% and 140%, so today's default *is* the large
    /// setting, and the two settings above it were merely larger still. Coming
    /// down restores the range: Large now lands where the default used to be.
    ///
    /// So the scale sits deliberately above iOS and Android rather than at them,
    /// because a reflective panel has no subpixel antialiasing and less contrast
    /// than glass, and then stops. The steps are tighter at the top than they
    /// were, because the top of a scale is where shouting starts.
    ///
    /// Title and Heading are now set in a bold cut, so weight rather than size
    /// says which of two lines is the heading. That is what lets these two
    /// numbers stay where they are instead of climbing again: a heavier
    /// heading at 5.4 mm separates from body far more clearly than a regular
    /// one did at 6.8 mm, and takes a third less of the panel doing it. The
    /// weight is chosen inside the typesetter from the size, so nothing here
    /// and nothing in an application asks for it.
    ///
    /// Protocol 17 took the top of the scale down again and the bottom up. A
    /// 5.4 mm bold serif under a 3.1 mm bar title gave most screens two titles,
    /// and the larger one was the page's least important line: "Pair with
    /// your computer" over the two commands that actually pair it. At 4.6 mm
    /// it still leads the page and no longer competes with the bar. Caption
    /// went the other way for a secondary line, from 2.4 to 2.7 mm, because
    /// applications set their instructions in one ("Tick the sightings to
    /// remove.") and at caption size in the muted tone those read as
    /// footnotes. Captions proper stay where they were: a tab, a chip, a
    /// destination's name and the number in the corner of a crossword square
    /// are fitted to the room they have, and are read at a glance. Body is
    /// unchanged: it is the size every line of every list is set in, and it
    /// was never the problem. A secondary line goes back to caption size on a
    /// screen that has to give room back (see [`Typography::Quiet`]), which
    /// is every screen built round a board: there the step was taken out of
    /// the squares. Screens measured against the earlier sizes keep them; see
    /// [`Typography`].
    #[must_use]
    pub fn tenth_mm(self) -> i32 {
        match (self, typography()) {
            (Self::Terminal, _) => 18,
            (Self::Caption, _) => 24,
            (Self::Note, Typography::Quiet | Typography::Fine) if !room_given_up() => 27,
            (Self::Note, _) => 24,
            (Self::Body, _) => 31,
            (Self::Title, Typography::Quiet | Typography::Fine) => 38,
            (Self::Title, _) => 42,
            (Self::Heading, Typography::Quiet | Typography::Fine) => 46,
            (Self::Heading, _) => 54,
        }
    }

    /// The size a heading at `level` is set at, counting levels from one.
    ///
    /// The one place this is decided. Pagination measures a heading and the
    /// renderer draws it, and when those two disagreed by a single step the
    /// line a heading was measured as two and drawn as three pushed the last
    /// line of the page over the page number.
    #[must_use]
    pub const fn for_heading_level(level: u8) -> Self {
        if level <= 1 {
            Self::Heading
        } else {
            // Level three is already small enough that going smaller again
            // would barely separate it from the text under it.
            Self::Title
        }
    }

    /// The legacy bitmap scale factor, used only by the built-in fallback.
    #[must_use]
    pub const fn scale(self) -> i32 {
        match self {
            Self::Terminal | Self::Caption | Self::Note => 2,
            Self::Body => 3,
            Self::Title => 4,
            Self::Heading => 5,
        }
    }

    /// The baseline-to-baseline distance in pixels.
    ///
    /// Layout and rendering must agree on this or text overlaps, so both go
    /// through here rather than each deciding for itself. It follows the
    /// installed typeface, which is why it cannot be `const`.
    #[must_use]
    pub fn line_height(self) -> i32 {
        self.line_height_in(Face::Text)
    }

    /// The baseline-to-baseline distance in pixels for one face.
    ///
    /// The two faces do not share a line height. A monospace face is typically
    /// taller for the same em, and a terminal that used the proportional line
    /// height would overlap its own rows.
    #[must_use]
    pub fn line_height_in(self, face: Face) -> i32 {
        with_typesetter(face, |typesetter| typesetter.line_height(self, face))
            .unwrap_or_else(|| self.fallback_line_height_in(face))
    }

    /// The em in pixels: the size the type is actually set at.
    ///
    /// What anything set beside the text rather than in it is scaled against.
    #[must_use]
    pub fn em_in(self, face: Face) -> i32 {
        with_typesetter(face, |typesetter| typesetter.em(self, face))
            .unwrap_or_else(|| self.fallback_line_height_in(face))
            .max(1)
    }

    /// From the top of a line to the baseline its letters stand on, when the
    /// typeface in use can say.
    ///
    /// For whatever is set beside words without being made of them: a formula
    /// that hangs even a few pixels off this looks dropped into the sentence.
    #[must_use]
    pub fn ascent_in(self, face: Face) -> Option<i32> {
        with_typesetter(face, |typesetter| typesetter.ascent(self, face)).flatten()
    }

    /// The built-in bitmap's line height, at the current type size.
    ///
    /// Scaled like the real one. Without this a host test could not tell two
    /// type sizes apart, and pagination is exactly the thing that has to be
    /// tested without hardware.
    #[must_use]
    pub fn fallback_line_height(self) -> i32 {
        self.fallback_line_height_in(Face::Text)
    }

    /// The same, for a named face, so prose follows the reading size and the
    /// interface around it does not.
    #[must_use]
    pub fn fallback_line_height_in(self, face: Face) -> i32 {
        (self.unscaled_fallback_line_height() * scale_percent(face) + 50) / 100
    }

    const fn unscaled_fallback_line_height(self) -> i32 {
        match self {
            Self::Terminal | Self::Caption | Self::Note => 18,
            Self::Body => 27,
            Self::Title => 36,
            Self::Heading => 45,
        }
    }
}

/// Which of the two system faces a run of text is set in.
///
/// This is an axis, not a font name. An application says what a piece of text
/// *is*, never which file to open, for the same reason it names a [`FontSize`]
/// rather than a pixel count: the runtime owns the answer and can change it for
/// a different panel without touching a line of application code.
///
/// A weight axis is still deliberately absent. It would multiply the faces the
/// runtime has to find, and on a panel with two usable tones bold buys far less
/// separation than size and space already do.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Face {
    /// Proportional. Everything a reader reads.
    #[default]
    Text,
    /// Fixed pitch, where column alignment carries meaning: a terminal, a hash,
    /// a file size. Every glyph has the same advance, so `n` characters are
    /// always exactly `n` cells wide.
    Mono,
    /// A book, read for an hour at a time.
    ///
    /// Distinct from [`Self::Text`] because the two jobs genuinely differ. The
    /// interface face is chosen so that a label glanced at once cannot be
    /// misread, that is why it is Atkinson Hyperlegible, drawn by the Braille
    /// Institute to keep similar letterforms apart. Prose is the opposite
    /// problem: nothing is glanced at, everything is read in sequence, and
    /// what matters is that the eye is carried along the line without noticing
    /// the type at all. Every dedicated reader answers that with a serif, and
    /// this one does too.
    Reading,
}

/// Supplies real type to the layout and the renderer.
///
/// This layer knows what a heading is; it does not know what a font file is.
/// The runtime installs one implementation at startup, which is why the
/// application-facing size is a semantic name rather than a pixel count and
/// why replacing the typeface changes no application code at all.
pub trait Typesetter: Send + Sync {
    /// The width and height in pixels that `text` will occupy.
    fn measure(&self, text: &str, size: FontSize, face: Face) -> (i32, i32);
    /// The baseline-to-baseline distance for a size.
    fn line_height(&self, size: FontSize, face: Face) -> i32;
    /// The em in pixels for a size: the size the type is actually set at.
    ///
    /// Distinct from the line height, which is the em plus whatever the face
    /// and the reader want between lines. Anything set alongside the text
    /// rather than in it -- a typeset formula, most of all -- has to be scaled
    /// against this or it comes out a fifth too large.
    ///
    /// The default is the line height, which is wrong but is the right shape:
    /// a typesetter that cannot say has to say something.
    fn em(&self, size: FontSize, face: Face) -> i32 {
        self.line_height(size, face)
    }
    /// Draws `text` with its top-left corner at `x`, `y`.
    ///
    /// Coverage runs from 0 for untouched to 255 for solid, so a renderer can
    /// antialias against whatever it is drawing onto.
    fn draw(
        &self,
        text: &str,
        x: i32,
        y: i32,
        size: FontSize,
        face: Face,
        plot: &mut dyn FnMut(i32, i32, u8),
    );

    /// [`Self::draw`], a row of coverage at a time: `row` is given where the
    /// row starts and the coverage of each pixel from there on.
    fn draw_rows(
        &self,
        text: &str,
        x: i32,
        y: i32,
        size: FontSize,
        face: Face,
        row: &mut dyn FnMut(i32, i32, &[u8]),
    ) {
        self.draw(text, x, y, size, face, &mut |x, y, coverage| {
            row(x, y, &[coverage]);
        });
    }

    /// Whether this face can actually draw `character`.
    ///
    /// The default is `true`, meaning "cannot tell": a typesetter that does not
    /// know its own coverage must not cause working text to be reported as
    /// undrawable.
    fn has_glyph(&self, _character: char, _face: Face) -> bool {
        true
    }

    /// Whether `face` has an italic cut to set emphasis in.
    ///
    /// The default is `false`, and then emphasis is the upright letters
    /// leant over as they are drawn, measured as the upright ones. A
    /// typesetter that says `true` measures and draws emphasis with
    /// [`Self::measure_italic`] and [`Self::draw_italic`] instead, in screens
    /// laid out in [`Typography::Fine`].
    fn has_italic(&self, _face: Face) -> bool {
        false
    }

    /// The width and height of `text` in the italic of `face`.
    fn measure_italic(&self, text: &str, size: FontSize, face: Face) -> (i32, i32) {
        self.measure(text, size, face)
    }

    /// The height of a capital letter at `size`, when the typesetter can say.
    ///
    /// `None`, the default, means it cannot set a letter at an arbitrary
    /// size, and a paragraph asking for an initial opens as usual instead.
    fn cap_height(&self, _size: FontSize, _face: Face) -> Option<i32> {
        None
    }

    /// The distance from the top of a line to its baseline at `size`.
    fn ascent(&self, _size: FontSize, _face: Face) -> Option<i32> {
        None
    }

    /// The advance of `text` set with its capitals `cap` pixels tall.
    fn measure_initial(&self, _text: &str, _face: Face, _cap: i32) -> Option<i32> {
        None
    }

    /// Draws `text` with its capitals `cap` pixels tall, standing on
    /// `baseline`.
    fn draw_initial(
        &self,
        _text: &str,
        _x: i32,
        _baseline: i32,
        _face: Face,
        _cap: i32,
        _plot: &mut dyn FnMut(i32, i32, u8),
    ) {
    }

    /// Draws `text` in the italic of `face`, as [`Self::draw`] does upright.
    fn draw_italic(
        &self,
        text: &str,
        x: i32,
        y: i32,
        size: FontSize,
        face: Face,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        self.draw(text, x, y, size, face, plot);
    }

    /// Unicode byte offsets after which a line may or must end.
    fn line_breaks(&self, text: &str) -> Vec<(usize, BreakOpportunity)> {
        fallback_line_breaks(text)
    }

    /// Byte offsets at the end of each user-perceived character.
    ///
    /// Used when one unbroken token is wider than the line, so combining
    /// sequences and emoji remain intact while wrapping still makes progress.
    fn grapheme_boundaries(&self, text: &str) -> Vec<usize> {
        text.char_indices()
            .map(|(offset, character)| offset + character.len_utf8())
            .collect()
    }

    /// The advance of a single [`Face::Mono`] cell.
    ///
    /// A grid of characters cannot be laid out by measuring strings: a terminal
    /// has to know the cell before it knows what will be in it, and every cell
    /// must land on the same column whatever it holds. Asking the face once is
    /// also what lets a partial repaint address one cell rather than one line.
    fn cell_width(&self, size: FontSize) -> i32 {
        let (width, _) = self.measure("0", size, Face::Mono);
        max(1, width)
    }
}

/// Whether a Unicode line-break position is optional or compulsory.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum BreakOpportunity {
    Allowed,
    Mandatory,
}

/// The one typeface for the device, installed once by the runtime.
///
/// A global is the honest model here: there is exactly one UI typeface, chosen
/// by the runtime and never by an application, in the same way a phone has one
/// system font. Keeping it out of every layout signature is what allows real
/// type to arrive without touching a single application or example.
static TYPESETTER: OnceLock<Box<dyn Typesetter>> = OnceLock::new();

/// Publisher faces uploaded by the active application.
///
/// Parsing remains outside this crate; it receives the same bounded
/// [`Typesetter`] interface as the system face. The map is intentionally
/// process-local and handles are namespaced by the runtime's application
/// session, so clearing it when an app leaves releases every glyph cache.
static BOOK_TYPESETTERS: OnceLock<Mutex<BTreeMap<FontHandle, Box<dyn Typesetter>>>> =
    OnceLock::new();

thread_local! {
    static SHARED_FACT_LABEL: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
}

/// The widest label of every block of facts set straight on a page, when
/// there are at least two such blocks; nothing otherwise.
fn shared_fact_label(nodes: &[Node]) -> i32 {
    let blocks = nodes
        .iter()
        .filter_map(|node| match node {
            Node::Facts { entries, .. } => Some(entries),
            _ => None,
        })
        .collect::<Vec<_>>();
    if blocks.len() < 2 {
        return 0;
    }
    blocks
        .iter()
        .flat_map(|entries| entries.iter().take(MAX_FACTS))
        .map(|(label, _)| measure_text(label, FontSize::Caption).0)
        .max()
        .unwrap_or(0)
}

/// Holds the page's shared fact label width while its flow is laid out.
struct SharedFactLabel(i32);
impl SharedFactLabel {
    fn enter(width: i32) -> Self {
        Self(SHARED_FACT_LABEL.with(|slot| slot.replace(width)))
    }
}
impl Drop for SharedFactLabel {
    fn drop(&mut self) {
        SHARED_FACT_LABEL.with(|slot| slot.set(self.0));
    }
}

thread_local! {
    static READING_FONT: std::cell::Cell<Option<FontHandle>> = const { std::cell::Cell::new(None) };
    static TYPOGRAPHY: std::cell::Cell<Typography> = const { std::cell::Cell::new(Typography::CURRENT) };
    static CUT_SHORT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static ROOM_GIVEN_UP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static BAR_ROOM_GIVEN_UP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FLOW_HEIGHT_BOUND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static IN_BAND_SLOT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Lays out one band slot with its buttons filling the slot.
///
/// A row of buttons is a set, and a set reads as one when its members are the
/// same size. Left at their own widths, "Solo round" and "How to play" each sat
/// in the middle of half a panel with different paper either side, so two rows
/// of two made a ragged pyramid rather than a grid, and a stacked band became
/// a column of boxes of four different widths.
fn with_band_slot<T>(body: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            IN_BAND_SLOT.with(|slot| slot.set(self.0));
        }
    }
    let previous = IN_BAND_SLOT.with(|slot| slot.replace(true));
    let _restore = Restore(previous);
    body()
}

fn in_band_slot() -> bool {
    IN_BAND_SLOT.with(std::cell::Cell::get)
}

fn with_flow_height_bound<T>(bounded: bool, body: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            FLOW_HEIGHT_BOUND.with(|slot| slot.set(self.0));
        }
    }
    let previous = FLOW_HEIGHT_BOUND.with(|slot| {
        let previous = slot.get();
        slot.set(bounded || previous);
        previous
    });
    let _restore = Restore(previous);
    body()
}

fn flow_height_bound() -> bool {
    FLOW_HEIGHT_BOUND.with(std::cell::Cell::get)
}

/// The generation of interface type and spacing a screen was measured in.
///
/// An application lays its screens out in its own process, with the kobo-ui it
/// was built against, and the runtime refuses a screen whose text it would
/// draw past the space the application fitted it to. So the runtime cannot
/// draw every screen in its newest type: a line an older application measured
/// at one size would be drawn at another, and its last line would land under
/// the button below it. Each edition is kept for the applications that
/// measured against it, and the protocol decoder chooses one from the version
/// a frame arrived in.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Typography {
    /// Protocol 11 and older: the Atkinson display cuts, and a scale set
    /// against a printed paperback.
    Paperback,
    /// Protocols 12 to 16: the Folio scale, with every block one millimetre
    /// from the next.
    Folio,
    /// Protocol 17: headings a step quieter, secondary lines large enough to
    /// carry an instruction, and room under the top bar, above a section and
    /// above a button. A screen that does not fit with that room is laid out
    /// again without it, the secondary lines back at caption size, before a
    /// line of it is lost; a screen built round a board always is. See
    /// [`FontSize::tenth_mm`] and [`DisplayMetrics::below_top_bar`].
    Quiet,
    /// Protocol 18: Quiet, with emphasis in prose set in the reading face's
    /// own italic where the typesetter has one, measured as it is drawn.
    /// See [`Typesetter::has_italic`].
    Fine,
}

impl Typography {
    /// The edition applications built against this crate measure in.
    pub const CURRENT: Self = Self::Fine;
}

impl Default for Typography {
    fn default() -> Self {
        Self::CURRENT
    }
}

/// Runs layout or painting in one edition of the interface type.
///
/// The protocol decoder chooses it for a decoded frame. Keeping the choice
/// scoped to one frame prevents an old app's local text measurements from
/// drifting when the runtime also renders screens of its own in the current
/// edition.
pub fn with_typography<T>(typography: Typography, body: impl FnOnce() -> T) -> T {
    struct Restore(Typography);
    impl Drop for Restore {
        fn drop(&mut self) {
            TYPOGRAPHY.with(|slot| slot.set(self.0));
        }
    }
    let previous = TYPOGRAPHY.with(|slot| slot.replace(typography));
    let _restore = Restore(previous);
    body()
}

/// The edition the frame being laid out or drawn was measured in.
#[must_use]
pub fn typography() -> Typography {
    TYPOGRAPHY.with(std::cell::Cell::get)
}

/// Runs layout or painting with pre-Folio interface typography selected, or
/// with the current edition when `legacy` is false.
pub fn with_legacy_typography<T>(legacy: bool, body: impl FnOnce() -> T) -> T {
    with_typography(
        if legacy {
            Typography::Paperback
        } else {
            Typography::CURRENT
        },
        body,
    )
}

/// Whether the currently laid-out frame must use protocol-11 type metrics.
#[must_use]
pub fn legacy_typography() -> bool {
    typography() == Typography::Paperback
}

/// Records that the frame being laid out did not hold everything it was
/// given: a paragraph lost lines at its bound, or a node found no room.
fn note_cut_short() {
    CUT_SHORT.with(|cut| cut.set(true));
}

/// Whether the quiet edition's extra room has been given back for this frame.
fn room_given_up() -> bool {
    ROOM_GIVEN_UP.with(std::cell::Cell::get)
}

/// Whether the room beside the bars has been given back for this frame.
///
/// Before [`Typography::Fine`] it went with the rest of the room. That moved
/// everything under the top bar up three millimetres on any screen that was
/// full, so of two pages behind one row of tabs, the crowded one had its tabs
/// a step higher than its neighbour's, and a reader turning between them saw
/// the strip jump. From Fine it is the last room a screen gives back: only
/// when the screen still does not fit with every other gap closed.
fn bar_room_given_up() -> bool {
    if typography() >= Typography::Fine {
        BAR_ROOM_GIVEN_UP.with(std::cell::Cell::get)
    } else {
        room_given_up()
    }
}

/// Runs `body` with the room the quiet edition adds taken back out: the space
/// under the top bar, above a section and above a button, and the step a
/// secondary line is set above caption size.
///
/// Layout does this by itself for a screen that does not fit with the room,
/// and for any screen built round a board. It is public for an application
/// that measures part of such a screen before it builds the rest: the
/// controls under a puzzle, laid out without the board to find how much of
/// the panel the board can have. Measured with the room, they claim more of
/// the panel than they will take, and the board is fitted smaller than the
/// screen it is drawn on.
pub fn with_room_given_up<T>(body: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            ROOM_GIVEN_UP.with(|slot| slot.set(self.0));
        }
    }
    let previous = ROOM_GIVEN_UP.with(|slot| slot.replace(true));
    let _restore = Restore(previous);
    body()
}

/// Runs `body` with the room beside the bars given back as well.
fn with_bar_room_given_up<T>(body: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            BAR_ROOM_GIVEN_UP.with(|slot| slot.set(self.0));
        }
    }
    let previous = BAR_ROOM_GIVEN_UP.with(|slot| slot.replace(true));
    let _restore = Restore(previous);
    body()
}

/// Installs or replaces one bounded publisher face.
pub fn put_book_typesetter(handle: FontHandle, typesetter: Box<dyn Typesetter>) {
    if let Ok(mut fonts) = BOOK_TYPESETTERS
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
    {
        fonts.insert(handle, typesetter);
        kept::faces_changed();
    }
}

/// Releases a publisher face and its raster cache.
pub fn drop_book_typesetter(handle: FontHandle) {
    if let Some(fonts) = BOOK_TYPESETTERS.get() {
        if let Ok(mut fonts) = fonts.lock() {
            fonts.remove(&handle);
            kept::faces_changed();
        }
    }
}

/// Runs layout or painting with one publisher face selected for reading prose.
pub fn with_reading_font<T>(font: Option<FontHandle>, body: impl FnOnce() -> T) -> T {
    struct Restore(Option<FontHandle>);
    impl Drop for Restore {
        fn drop(&mut self) {
            READING_FONT.with(|slot| slot.set(self.0));
        }
    }
    let previous = READING_FONT.with(|slot| {
        let previous = slot.get();
        slot.set(font);
        previous
    });
    let _restore = Restore(previous);
    body()
}

fn with_typesetter<T>(face: Face, body: impl FnOnce(&dyn Typesetter) -> T) -> Option<T> {
    if face == Face::Reading {
        if let Some(handle) = READING_FONT.with(std::cell::Cell::get) {
            if let Some(fonts) = BOOK_TYPESETTERS.get() {
                if let Ok(fonts) = fonts.lock() {
                    if let Some(typesetter) = fonts.get(&handle) {
                        return Some(body(typesetter.as_ref()));
                    }
                }
            }
        }
    }
    typesetter().map(body)
}

/// The installed typeface, for this thread to measure and draw with.
fn typesetter() -> Option<&'static dyn Typesetter> {
    let installed = TYPESETTER.get();
    #[cfg(debug_assertions)]
    if !steady_type::is_installed(installed.is_some()) {
        return None;
    }
    installed.map(AsRef::as_ref)
}

/// Keeps a thread in the type it first measured with, in a build with debug
/// checks.
///
/// Each test has a thread of its own and all of them share one typeface. One
/// that starts an application puts it in, and a test beside it that was
/// halfway through measuring a screen in the built-in bitmap went on in real
/// type, and failed for it one run in some hundreds. A thread that puts the
/// typeface in, or finds it in, measures with it from then on.
#[cfg(debug_assertions)]
mod steady_type {
    use std::cell::Cell;

    thread_local! {
        static INSTALLED: Cell<Option<bool>> = const { Cell::new(None) };
    }

    pub(super) fn is_installed(now: bool) -> bool {
        INSTALLED.with(|first| {
            let kept = first.get().unwrap_or(now);
            first.set(Some(kept));
            kept
        })
    }

    pub(super) fn put_in() {
        INSTALLED.with(|first| first.set(Some(true)));
    }
}

// The type size everything is currently being measured and drawn at.
//
// Why this is ambient rather than a parameter
// -------------------------------------------
//
// A reader adjusting the size of a book changes the size of the *type*, and
// every one of the dozens of places that measures a word, wraps a line, picks
// a line height or rasterises a glyph has to agree about what that size is.
// Threading a scale through all of them would work exactly until one call site
// was missed -- and the symptom of missing one is not a compile error, it is a
// page measured at one size and drawn at another, which loses its last lines
// off the bottom of the panel with nothing to say they were ever there.
//
// So it sits beside the typeface, which is ambient for the same reason and has
// been all along. A frame is laid out and drawn in one pass on one thread, and
// the scale is set at the top of that pass, so the whole of a frame is always
// measured at one size.
// It is per-thread rather than per-process for the same reason it exists at
// all: a second thread measuring a page at its own size would otherwise cut
// this one's page to a size it was never laid out at, and the result is the
// same lost lines by a different route. A frame belongs to the thread drawing
// it.
thread_local! {
    static TEXT_SCALE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    static READING_SCALE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

/// Sets the type size for everything measured or drawn after this.
///
/// The runtime calls this once per screen, from the scale the screen asked
/// for; an application paginating for that screen calls it with the same value
/// so that the two agree.
pub fn set_text_scale(scale: TextScale) {
    TEXT_SCALE.with(|slot| slot.set(scale.wire_value()));
}

/// The size text is currently being set at.
#[must_use]
pub fn text_scale() -> TextScale {
    TextScale::from_wire(TEXT_SCALE.with(std::cell::Cell::get)).unwrap_or_default()
}

/// Sets the size of book prose, and of nothing else.
///
/// Separate from [`set_text_scale`] because the two answer different people.
/// The text scale is an accessibility preference: somebody has said how large
/// they need an interface to be, and a title bar, a page number and a button
/// are all interface. The reading scale is a reader saying how large they want
/// *this book*, which is a decision about the page and not about the device.
///
/// They were one value until a reader on a Clara found that making a novel
/// larger also grew the book's name in the bar above it, took the height out
/// of the page to do it, and left less room for the larger type than there had
/// been for the smaller.
pub fn set_reading_scale(scale: TextScale) {
    READING_SCALE.with(|slot| slot.set(scale.wire_value()));
}

/// The size book prose is currently being set at.
#[must_use]
pub fn reading_scale() -> TextScale {
    TextScale::from_wire(READING_SCALE.with(std::cell::Cell::get)).unwrap_or_default()
}

/// The percentage in force for one face.
///
/// The single place that decides which of the two ambient sizes a face obeys,
/// so a new caller cannot get the answer half right.
#[must_use]
pub fn scale_percent(face: Face) -> i32 {
    match face {
        Face::Reading => reading_scale().percent(),
        Face::Text | Face::Mono => text_scale().percent(),
    }
}

/// Runs `body` with the type at `scale`, putting it back afterwards.
///
/// For measuring a page that is not the one on screen -- which is what an
/// application does the moment a reader touches A+, because it has to know how
/// the book breaks up at the new size before it can draw it.
///
/// The previous size is put back even if `body` panics, because a scale left
/// behind by a failure would quietly mis-set every screen after it.
pub fn with_text_scale<T>(scale: TextScale, body: impl FnOnce() -> T) -> T {
    struct Restore(TextScale);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_text_scale(self.0);
        }
    }
    let _restore = Restore(text_scale());
    set_text_scale(scale);
    body()
}

/// Runs `body` with book prose at `scale`, putting it back afterwards.
///
/// What an application calls to measure a book at a size it is not showing
/// yet, which is every repagination after the reader touches the stepper.
pub fn with_reading_scale<T>(scale: TextScale, body: impl FnOnce() -> T) -> T {
    struct Restore(TextScale);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_reading_scale(self.0);
        }
    }
    let _restore = Restore(reading_scale());
    set_reading_scale(scale);
    body()
}

/// Installs the typeface the runtime has chosen.
///
/// # Errors
///
/// Returns the argument back if a typeface was already installed. Swapping one
/// mid-run would change the size of text that has already been laid out.
pub fn install_typesetter(typesetter: Box<dyn Typesetter>) -> Result<(), Box<dyn Typesetter>> {
    let installed = TYPESETTER.set(typesetter);
    use_installed_typesetter();
    installed
}

/// What installing a typeface comes to when one is in already: this thread
/// measures with it from here on. Only a build with debug checks could have
/// been doing anything else.
pub fn use_installed_typesetter() {
    #[cfg(debug_assertions)]
    if TYPESETTER.get().is_some() {
        steady_type::put_in();
    }
}

/// Returns whether real type is in use rather than the built-in fallback.
#[must_use]
pub fn has_typesetter() -> bool {
    typesetter().is_some()
}

/// Returns integer pixel dimensions for the installed typeface.
///
/// Falls back to the built-in bitmap when no typeface is installed, so a
/// simulator or a test still renders something legible-shaped and layout stays
/// deterministic.
#[must_use]
pub fn measure_text(text: &str, size: FontSize) -> (i32, i32) {
    measure_text_in(text, size, Face::Text)
}

/// Returns integer pixel dimensions for one face of the installed typeface.
#[must_use]
pub fn measure_text_in(text: &str, size: FontSize, face: Face) -> (i32, i32) {
    if let Some(measured) = with_typesetter(face, |typesetter| typesetter.measure(text, size, face))
    {
        return measured;
    }
    let scale = size.scale();
    let glyphs = i32::try_from(text.chars().count()).unwrap_or(i32::MAX);
    let percent = scale_percent(face);
    let width = glyphs.saturating_mul(6).saturating_mul(scale);
    (
        (width.saturating_mul(percent) + 50) / 100,
        (7 * scale * percent + 50) / 100,
    )
}

/// The first character of `text` the installed face cannot draw, if any.
///
/// A character with no glyph is drawn as an empty box, which on a panel reads
/// as a rendering fault rather than as a missing character. This is what lets
/// an application's own tests refuse a label carrying a symbol the face never
/// had, instead of finding out by looking at hardware.
///
/// Returns `None` when no typeface is installed, because the built-in bitmap
/// fallback is not what anything is ultimately drawn with and answering from it
/// would condemn perfectly good text.
#[must_use]
pub fn undrawable_in(text: &str, face: Face) -> Option<char> {
    with_typesetter(face, |typesetter| {
        text.chars()
            .find(|character| !character.is_whitespace() && !typesetter.has_glyph(*character, face))
    })?
}

/// `text` with every character the installed face cannot draw put as a box
/// the face can.
///
/// For words that belong to someone else: a chapter title, a passage quoted
/// back from a book, a name on a shelf. [`undrawable_in`] is right to refuse a
/// symbol an application chose, but nobody here chose the Hebrew in Moby-Dick's
/// Etymology, and refusing the list that quotes it closes the book over a
/// letter. The page draws such a letter as the font's own empty box; this
/// draws the same box on purpose, so the list agrees with the page and the
/// check that guards an application's own labels stays on for everything else.
///
/// A white square where the face has one, and a question mark where it has
/// not. Unchanged, and not copied, when everything in it can be drawn.
#[must_use]
pub fn drawable_in(text: &str, face: Face) -> std::borrow::Cow<'_, str> {
    let replaced = with_typesetter(face, |typesetter| {
        let lacks =
            |character: char| !character.is_whitespace() && !typesetter.has_glyph(character, face);
        if !text.chars().any(lacks) {
            return None;
        }
        let stand_in = if lacks('\u{25a1}') { '?' } else { '\u{25a1}' };
        Some(
            text.chars()
                .map(|character| {
                    if lacks(character) {
                        stand_in
                    } else {
                        character
                    }
                })
                .collect::<String>(),
        )
    })
    .flatten();
    replaced.map_or(std::borrow::Cow::Borrowed(text), std::borrow::Cow::Owned)
}

/// The size of one monospace cell: what a character grid is built from.
///
/// Returns width and height together because a caller that needs one always
/// needs the other, and taking them from a single call means a grid can never
/// be sized from two different answers.
#[must_use]
pub fn mono_cell(size: FontSize) -> (i32, i32) {
    typesetter().map_or_else(
        || (6 * size.scale(), size.fallback_line_height_in(Face::Mono)),
        |typesetter| {
            (
                max(1, typesetter.cell_width(size)),
                max(1, typesetter.line_height(size, Face::Mono)),
            )
        },
    )
}

fn fallback_line_breaks(text: &str) -> Vec<(usize, BreakOpportunity)> {
    let mut breaks = Vec::new();
    let mut previous = None;
    for (offset, character) in text.char_indices() {
        let end = offset + character.len_utf8();
        let opportunity = if is_line_separator(character) {
            // A carriage return and the line feed after it are one separator,
            // not two. Breaking after both leaves an empty line between every
            // pair of lines, and text arriving over a network is full of them.
            if character == '\n' && previous == Some('\r') {
                breaks.pop();
            }
            Some(BreakOpportunity::Mandatory)
        } else if character.is_whitespace() || is_cjk(character) {
            Some(BreakOpportunity::Allowed)
        } else {
            None
        };
        if let Some(opportunity) = opportunity {
            breaks.push((end, opportunity));
        }
        previous = Some(character);
    }
    if breaks.last().map(|entry| entry.0) != Some(text.len()) {
        breaks.push((text.len(), BreakOpportunity::Mandatory));
    } else if let Some(last) = breaks.last_mut() {
        last.1 = BreakOpportunity::Mandatory;
    }
    breaks
}

const fn is_cjk(character: char) -> bool {
    matches!(
        character as u32,
        0x3040..=0x30ff
            | 0x3400..=0x4dbf
            | 0x4e00..=0x9fff
            | 0xac00..=0xd7af
            | 0xf900..=0xfaff
    )
}

/// The least vertical space a block of body text occupies.
///
/// Pagination and layout must agree on this or a page that measured as full
/// draws past the bottom of the panel, so both read it from here.
pub const MIN_TEXT_HEIGHT: i32 = 24;

/// The panel area a screen has left for prose.
///
/// Layout stops at the bottom of the content area and silently drops whatever
/// does not fit, which is the right behaviour for a screen that is slightly
/// too long and the wrong one for a book: a page that overflows loses its last
/// paragraph with nothing on the panel to say so. Measuring the area first is
/// how a reader breaks pages where the panel actually ends.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ProseArea {
    pub width: i32,
    pub height: i32,
    /// The space the layout leaves between two adjacent nodes.
    pub gap: i32,
    /// The face this prose will be set in, which decides both how wide the
    /// words come out and how far apart the lines sit.
    pub face: Face,
}

impl DisplayMetrics {
    /// The pixel size of one tile's body on this panel.
    ///
    /// An application needs this to prepare a picture at the size it will
    /// actually be drawn. Guessing is the alternative, and a guess is wrong on
    /// every other model: the column count comes from the panel's physical
    /// width, so the same shelf has different cells on a Clara and an Elipsa.
    #[must_use]
    pub fn tile_body(&self, shape: TileShape) -> (i32, i32) {
        let columns = self.grid_columns(shape) as i32;
        let gutter = self.space(Space::Small);
        let width = max_i32(
            0,
            (self.width - 2 * self.screen_margin() - gutter * (columns - 1)) / columns,
        );
        (width, width * shape.eighths() / 8)
    }

    /// The area between the bars that body text may occupy.
    ///
    /// `top_bar` and `nav_bar` describe the screen the text will be shown on,
    /// because both are chrome the layout reserves rather than content the
    /// text can flow through.
    #[must_use]
    pub fn prose_area(&self, top_bar: bool, nav_bar: bool) -> ProseArea {
        self.prose_area_in(top_bar, nav_bar, Face::Text)
    }

    /// The room between the top bar's rule and the first thing under it.
    ///
    /// One millimetre until protocol 17, the same gap as between any two
    /// blocks, which is what made content look jammed under the bar: a
    /// heading's ascenders sat closer to the rule than to the line under
    /// them. Two millimetres now, except on a page of a book, where every
    /// line the bar takes from the page is a line the reader turns for.
    #[must_use]
    pub fn below_top_bar(&self, face: Face) -> i32 {
        if typography() >= Typography::Quiet && face != Face::Reading && !bar_room_given_up() {
            self.tenth_mm(if self.text_scale.percent() > 100 {
                30
            } else {
                20
            })
        } else {
            self.space(Space::Tight)
        }
    }

    /// The room a fill leaves between what it pushes to the foot of a screen
    /// and the rule of the bottom bar under it.
    ///
    /// None until [`Typography::Fine`]: a fill pushed its button or command
    /// all the way down to the bar's rule, which reads as something wedged
    /// into the bar rather than resting above it. Two millimetres now, taken
    /// only from the room the fill was handing out, so a screen holds as much
    /// as it always did; given back with the room under the top bar, and
    /// never on a page of a book, for the reason [`Self::below_top_bar`]
    /// gives.
    #[must_use]
    pub fn above_bottom_bar(&self, face: Face) -> i32 {
        if typography() >= Typography::Fine && face != Face::Reading && !bar_room_given_up() {
            self.space(Space::Small)
        } else {
            0
        }
    }

    fn prose_area_with_face(&self, top_bar: bool, nav_bar: bool, face: Face) -> ProseArea {
        let margin = self.screen_margin();
        let gap = self.space(Space::Tight);
        let mut top = margin;
        if top_bar {
            top = self.top_bar_height() + self.rule_thickness() + self.below_top_bar(face);
        }
        let bottom = if nav_bar {
            self.height - self.nav_bar_height()
        } else {
            self.height - margin
        };
        ProseArea {
            width: if legacy_typography() {
                self.content_width()
            } else {
                self.readable_width()
            },
            height: max_i32(0, bottom - top),
            gap,
            face,
        }
    }

    /// The strip a page position takes out of the bottom of the content.
    ///
    /// Reserved by the layout engine before any content is placed, so anything
    /// measuring what will fit has to subtract it too. Pagination that does
    /// not comes back one row too many, and the row it added is drawn under
    /// the position and clipped by the bar.
    ///
    /// A touch target tall, because the band holds the chevrons that turn the
    /// page as well as the words that say which page it is. It was a caption
    /// line, and a caption line is not a control.
    #[must_use]
    pub fn page_position_band(&self) -> i32 {
        max(
            FontSize::Caption.line_height() + self.space(Space::Tight),
            self.touch_target_minimum(),
        )
    }

    /// A page with the reader menu uses the wider book margins. Editors
    /// also use the reading face, but keep the normal writing column.
    #[must_use]
    pub fn book_page_area(&self, top_bar: bool) -> ProseArea {
        let mut area = self.prose_area_in(top_bar, false, Face::Reading);
        area.width = (self.width - 2 * self.page_gutter(Face::Reading)).max(0);
        area
    }

    /// The column used to paginate an EPUB with [`Screen::book_margins`].
    #[must_use]
    pub fn epub_page_area(&self, top_bar: bool) -> ProseArea {
        let mut area = self.book_page_area(top_bar);
        area.width = (self.width - 2 * self.book_margin()).max(0);
        area
    }

    /// The same area, to be set in a named face.
    ///
    /// A serif sets the same words wider and on more generous lines, so a page
    /// measured in the interface face and drawn in the reading one loses its
    /// last lines off the bottom.
    #[must_use]
    pub fn prose_area_in(&self, top_bar: bool, nav_bar: bool, face: Face) -> ProseArea {
        self.prose_area_with_face(top_bar, nav_bar, face)
    }
}

/// Breaks prose into pages that fit, keeping paragraphs whole where it can.
///
/// Each page is a list of paragraphs, in the order they should be emitted as
/// separate text nodes: wrapping works on words and cannot see where one
/// paragraph ended and the next began, so a book emitted as a single node
/// loses every blank line in it.
///
/// Heights come from the same wrapping and line height the layout engine uses,
/// so this agrees with what will be drawn rather than estimating it. A
/// character budget cannot: a page of dialogue is mostly short paragraphs and
/// their gaps, and holds barely half the text of a page of description.
#[must_use]
pub fn paginate(text: &str, area: ProseArea) -> Vec<Vec<String>> {
    // Line endings are normalised first. Project Gutenberg serves CRLF, so a
    // split on "\n\n" alone never matched and an entire novel arrived as one
    // paragraph: a solid wall of text with no space anywhere in it. A lone CR
    // is folded too, because some of the older files use it.
    let text = normalise_breaks(text);
    let paragraphs = text
        .split("\n\n")
        .map(|paragraph| (0, QuoteRole::Body, paragraph))
        .collect::<Vec<_>>();
    // The metrics only ever reach `quote_offsets`, and at depth zero that
    // returns the full width whatever panel this is, so an unindented page is
    // measured identically on every device.
    paginate_quoted(&paragraphs, &DisplayMetrics::default(), area)
        .into_iter()
        .map(|page| page.into_iter().map(|(_, _, text)| text).collect())
        .collect()
}

/// The fewest lines of a paragraph worth leaving alone on a page.
///
/// Two, which is the ordinary typesetting rule for widows and orphans. One
/// line of a paragraph by itself at the foot or the head of a page reads as
/// something having gone wrong rather than as prose continuing.
const MIN_KEEP_LINES: usize = 2;

/// Breaks indented prose into pages that fit, keeping each paragraph's depth.
///
/// The companion to [`paginate`] for threaded discussion. Depth cannot be
/// applied afterwards: an indented paragraph has a narrower measure, so it
/// wraps to more lines and takes more of the page. A thread paginated flat and
/// then drawn indented loses the bottom of every page.
#[must_use]
pub fn paginate_quoted(
    paragraphs: &[(u8, QuoteRole, &str)],
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Vec<Vec<(u8, QuoteRole, String)>> {
    let tagged: Vec<_> = paragraphs
        .iter()
        .map(|(depth, role, text)| (0u32, *depth, *role, *text))
        .collect();
    paginate_tagged(&tagged, metrics, area)
        .into_iter()
        .map(|page| {
            page.into_iter()
                .map(|(_, depth, role, text)| (depth, role, text))
                .collect()
        })
        .collect()
}

/// The same, with a number of the application's choosing carried alongside
/// every paragraph and handed back on every piece it ends up in.
///
/// # Why this exists
///
/// A paragraph does not survive pagination intact: a long one is split across
/// two pages, and a byline is repeated at the top of a continuation. So an
/// application cannot find its way back from a paragraph on a page to the
/// thing the paragraph came from by counting, and matching on the text is
/// wrong the moment two people write the same sentence. Anything that has to
/// act on what was tapped -- folding a comment away, for instance -- needs the
/// paginator to carry the identity rather than to reconstruct it afterwards.
#[must_use]
pub fn paginate_tagged(
    paragraphs: &[(u32, u8, QuoteRole, &str)],
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Vec<Vec<(u32, u8, QuoteRole, String)>> {
    paginate_tagged_below(paragraphs, metrics, area, 0)
}

/// The same, for a screen that draws something of its own above the first page
/// and nothing above the rest.
///
/// `taken` is how much of the first page that something occupies. A detail
/// screen is usually this shape: a block of facts, a picture or a byline at
/// the head of a long piece of prose, and only at the head of it. Measuring
/// the whole document against the shortened page wastes a line on every page
/// after the first; measuring it against the full page draws the last
/// paragraph of the first page through whatever is below it.
///
/// Applications reached for the alternative before this existed, which was to
/// reserve paragraphs of roughly the right height and swap them for the real
/// block while drawing. It is close, and close is a paragraph over the edge:
/// a block of four facts is a dozen pixels taller than four paragraphs of the
/// same words, which is an eighth of a line, which is one line too many at the
/// foot of the page.
#[must_use]
pub fn paginate_tagged_below(
    paragraphs: &[(u32, u8, QuoteRole, &str)],
    metrics: &DisplayMetrics,
    area: ProseArea,
    taken: i32,
) -> Vec<Vec<(u32, u8, QuoteRole, String)>> {
    let mut pages: Vec<Page> = Vec::new();
    let mut page: Page = Vec::new();
    // Counted as though the block were the first thing on the page, so the
    // gap between it and the first paragraph is the gap between any two.
    let mut used = taken.max(0);
    let body_height = FontSize::Body.line_height_in(area.face);
    if area.width <= 0 || area.height < body_height {
        return pages;
    }

    // Who is speaking, carried across page breaks. A comment is a byline
    // followed by its paragraphs, so the last byline seen is the author of
    // everything until the next one.
    let mut speaker: Option<(u32, u8, String)> = None;

    for (tag, depth, role, paragraph) in paragraphs {
        let tag = *tag;
        let depth = (*depth).min(MAX_QUOTE_DEPTH);
        // A thread is paginated a line at a time, and a command split across
        // two pages is two commands. One reaching a thread is set as what was
        // said, which is all it is there.
        let role = match *role {
            QuoteRole::Command => QuoteRole::Body,
            role => role,
        };
        let size = role.size();
        let line_height = size.line_height_in(area.face);
        let (_, width) = quote_offsets(metrics, area.width, depth);
        // Line breaks inside a paragraph are the source file's, not the
        // author's; Gutenberg's plain text is hard wrapped at seventy columns
        // and honouring that would give a column of ragged short lines.
        let paragraph = paragraph.replace('\n', " ");
        let paragraph = paragraph.trim();
        if paragraph.is_empty() {
            continue;
        }
        if role == QuoteRole::Byline {
            speaker = Some((tag, depth, paragraph.to_owned()));
        }
        let mut lines = wrap_text_in(paragraph, width, size, area.face);
        while !lines.is_empty() {
            // A gap above the first paragraph as well, when something the
            // paginator did not place is already standing on the page.
            let spacing = if page.is_empty() && used == 0 {
                0
            } else {
                area.gap
            };
            let room = area.height - used - spacing;
            let fits = max_i32(0, room / line_height) as usize;
            if fits == 0 {
                // Nothing more will fit, so start a page rather than draw off
                // the bottom of the panel.
                used = turn_page(&mut pages, &mut page, speaker.as_ref(), role, metrics, area);
                continue;
            }
            if fits >= lines.len() {
                // The layout engine gives a body paragraph a floor, so a
                // one-line one can occupy more than one line's height. A
                // byline has no floor, because it is not a control.
                let measured = lines.len() as i32 * line_height;
                used += spacing
                    + match role {
                        QuoteRole::Body => max_i32(MIN_TEXT_HEIGHT, measured),
                        QuoteRole::Byline => byline_height(measured, metrics),
                        QuoteRole::Command => command_height(measured, metrics),
                    };
                page.push((tag, depth, role, lines.join(" ")));
                break;
            }
            // The paragraph does not fit in what is left. Splitting it at a
            // line boundary is what a book does; moving it whole to the next
            // page is what this used to do, and on a threaded discussion
            // (where a single comment is a single paragraph and often a long
            // one) it left page after page half empty, with the reader turning
            // twice as often to read the same words.
            //
            // The one thing worth protecting is the orphan: a lone line
            // stranded at the foot of a page, or carried alone to the top of
            // the next, reads as a mistake. So the split has to leave at least
            // `MIN_KEEP_LINES` on both sides, and where it cannot the whole
            // paragraph moves on as before.
            let keep = fits.min(lines.len().saturating_sub(MIN_KEEP_LINES));
            // A paragraph longer than an entire page cannot be kept whole at
            // any cost: a book whose preface is one enormous block would
            // otherwise open at chapter two.
            let keep = if page.is_empty() { keep.max(1) } else { keep };
            if keep >= MIN_KEEP_LINES || (page.is_empty() && keep > 0) {
                let rest = lines.split_off(keep);
                page.push((tag, depth, role, lines.join(" ")));
                used = turn_page(&mut pages, &mut page, speaker.as_ref(), role, metrics, area);
                lines = rest;
            } else {
                used = turn_page(&mut pages, &mut page, speaker.as_ref(), role, metrics, area);
            }
        }
    }
    if !page.is_empty() {
        pages.push(page);
    }
    pages
}

/// One page of threaded prose: the application's tag, depth, what the
/// paragraph is for, and the words.
type Page = Vec<(u32, u8, QuoteRole, String)>;

/// Closes the current page and opens the next, naming the speaker again.
///
/// A comment longer than a page used to continue onto the next one with
/// nothing above it, so a reader who turned the page was reading words with no
/// idea whose they were, visible on a real thread, where a page began
/// mid-sentence under a bare indent. The byline is repeated at the top of the
/// continuation and charged to the new page's height, so repeating it cannot
/// push the last line off the bottom.
///
/// Only for prose. A page that breaks immediately after a byline does not need
/// the byline again; the comment has not started yet.
fn turn_page(
    pages: &mut Vec<Page>,
    page: &mut Page,
    speaker: Option<&(u32, u8, String)>,
    role: QuoteRole,
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> i32 {
    pages.push(std::mem::take(page));
    let Some((tag, depth, byline)) = speaker else {
        return 0;
    };
    if role != QuoteRole::Body {
        return 0;
    }
    let size = QuoteRole::Byline.size();
    let height = byline_height(size.line_height_in(area.face), metrics);
    if height > area.height {
        return 0;
    }
    page.push((
        *tag,
        *depth,
        QuoteRole::Byline,
        format!("{byline} \u{2026}"),
    ));
    height
}

/// Folds every line-ending convention onto `\n`.
///
/// Text arrives from servers, not from this repository, and a paragraph break
/// that only matches one of the three conventions is a paragraph break that
/// usually does not match. Project Gutenberg serves CRLF: without this, an
/// entire novel paginated as a single paragraph and rendered as a solid wall
/// of words with no space anywhere in it.
#[must_use]
pub fn normalise_breaks(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Where a quote at `depth` starts and how wide its words are, given the
/// column it sits in.
///
/// One function, used by the layout engine and by the paginator, because a
/// paginator that measured a different width from the one that gets drawn is
/// a paginator that silently drops the last line of a page.
#[must_use]
pub fn quote_offsets(metrics: &DisplayMetrics, width: i32, depth: u8) -> (i32, i32) {
    let depth = depth.min(MAX_QUOTE_DEPTH);
    let step = metrics.space(Space::Small);
    let indent = i32::from(depth) * step;
    // The gutter holds the rule that says "this answers something".
    let gutter = if depth == 0 { 0 } else { step };
    (indent + gutter, max(1, width - indent - gutter))
}

/// How wide the words in a list row actually are, once the icon is paid for.
///
/// Exposed because an application that wants a uniform row height has to
/// ellipsise its titles itself, and it can only do that against the same
/// measure the layout engine uses. Deriving it a second time by hand is how a
/// list ends up with one row in ten wrapping anyway.
#[must_use]
pub fn row_text_width(metrics: &DisplayMetrics, area: ProseArea) -> i32 {
    row_text_width_beside(metrics, area, row_mark_column(metrics))
}

/// The same, for a list whose lead column is not a mark's.
/// Text width for rows whose leading column reserves room for cover artwork.
#[must_use]
pub fn cover_row_text_width(metrics: &DisplayMetrics, area: ProseArea) -> i32 {
    row_text_width_beside(metrics, area, metrics.touch_target_default())
}

fn row_text_width_beside(metrics: &DisplayMetrics, area: ProseArea, lead: i32) -> i32 {
    let padding = metrics.space(Space::Small);
    max(1, area.width - lead - padding * 2)
}

/// Sets a cover out of type when there is no artwork to show.
///
/// Lives here rather than in `kobo-image` on purpose: a typographic cover is
/// type, and the only thing on this device that can set type is the renderer.
/// Putting it beside the JPEG decoder would have meant giving the decoder a
/// font.
///
/// The result is grey bytes in the panel's own layout, ready for
/// `Context::put_picture`.
///
/// # Why this exists
///
/// A catalogue draws whatever the server sent. When the server sent nothing,
/// or sent something that failed to decode, the shelf was left painting an
/// undecoded rectangle: on the panel that is a near-black block, which is
/// worse than an empty space because it reads as a cover of a very dark book.
/// Two of the ten books on Gutenbird's first shelf looked like that. A framed
/// title on the surface tone reads as a book without a cover, which is what it
/// is.
#[must_use]
pub fn typographic_cover(title: &str, author: Option<&str>, width: u32, height: u32) -> Vec<u8> {
    typographic_cover_on(title, author, width, height, None).pixels
}

// On narrow jackets, borrow from the margin before reducing the type.
// The title and byline share the same inset on grey and colour panels.
fn cover_title_style(title: &str, width: i32, rule: i32) -> (i32, FontSize) {
    let margin = max(rule * 3, width / 10);
    let narrow = max(rule * 3, width / 18);
    for (inset, size) in [
        (margin, FontSize::Body),
        (narrow, FontSize::Body),
        (narrow, FontSize::Note),
        (narrow, FontSize::Caption),
    ] {
        let available = width - 2 * inset;
        if title
            .split_whitespace()
            .all(|word| measure_text_in(word, size, Face::Reading).0 <= available)
        {
            return (inset, size);
        }
    }
    (rule * 3, FontSize::Caption)
}

/// Set the title and author directly on a coloured cover so antialiased
/// letter edges blend with the paper behind them. None keeps the grey frame.
#[must_use]
pub fn typographic_cover_on(
    title: &str,
    author: Option<&str>,
    width: u32,
    height: u32,
    background: Option<[u8; 3]>,
) -> Surface {
    let (Ok(pixel_width), Ok(pixel_height)) = (usize::try_from(width), usize::try_from(height))
    else {
        return Surface::new(0, 0);
    };
    let mut surface = Surface::new(pixel_width, pixel_height);
    let bounds = Rect {
        x: 0,
        y: 0,
        width: i32::try_from(width).unwrap_or(i32::MAX),
        height: i32::try_from(height).unwrap_or(i32::MAX),
    };
    let rule = max(1, bounds.width / 100);
    if let Some(rgb) = background {
        surface.fill_rect_paint(bounds, Paint::Colour(rgb));
    } else {
        surface.clear(tone::SURFACE);
        // A frame, so the cover has an edge of its own against the paper. Without
        // it a pale cover and the page it sits on are the same thing.
        for edge in [
            Rect {
                width: bounds.width,
                height: rule,
                ..bounds
            },
            Rect {
                y: bounds.height - rule,
                height: rule,
                ..bounds
            },
            Rect {
                width: rule,
                ..bounds
            },
            Rect {
                x: bounds.width - rule,
                width: rule,
                ..bounds
            },
        ] {
            surface.fill_rect(edge, tone::RULE);
        }
    }
    let (inset, title_size) = cover_title_style(title, bounds.width, rule);
    let measure = bounds.width - 2 * inset;
    if measure <= 0 {
        return surface;
    }
    let mut lines = wrap_text_in(title, measure, title_size, Face::Reading);
    // Truncated rather than allowed to run off the bottom edge, and truncated
    // with an ellipsis so it is plainly a shortened title rather than a book
    // whose name happens to stop mid-word.
    let room = ((bounds.height - inset * 2) / title_size.line_height_in(Face::Reading)).max(1);
    let room = usize::try_from(room).unwrap_or(1);
    let author_line = author.map(|author| one_line(author, measure, FontSize::Caption));
    let room = room
        .saturating_sub(usize::from(author_line.is_some()))
        .max(1);
    if lines.len() > room {
        lines.truncate(room);
        if let Some(last) = lines.last_mut() {
            *last = one_line(&format!("{last}…"), measure, title_size);
        }
    }
    let text_height = lines.len() as i32 * title_size.line_height_in(Face::Reading);
    let block = text_height
        + author_line
            .as_ref()
            .map_or(0, |_| FontSize::Caption.line_height());
    let mut y = (bounds.height - block) / 2;
    draw_lines_in(
        &mut surface,
        &lines,
        inset,
        y,
        title_size,
        Face::Reading,
        tone::INK,
        bounds,
    );
    y = y.saturating_add(text_height);
    if let Some(author) = author_line {
        draw_lines(
            &mut surface,
            std::slice::from_ref(&author),
            inset,
            y,
            FontSize::Caption,
            if background.is_some() {
                34
            } else {
                tone::MUTED
            },
            bounds,
        );
    }
    surface
}

/// A boxed page of a document's first lines, with the format named inside
/// the frame at the trailing foot.
///
/// This is the cover a shelf draws when the document has no artwork: the
/// words themselves, not a generic glyph. A pale empty rectangle on this
/// panel reads as a decoding fault; a framed first page reads as a book
/// whose jacket was never printed.
#[must_use]
pub fn document_preview(text: &str, badge: &str, width: u32, height: u32) -> Vec<u8> {
    let (Ok(pixel_width), Ok(pixel_height)) = (usize::try_from(width), usize::try_from(height))
    else {
        return Vec::new();
    };
    let mut surface = Surface::new(pixel_width, pixel_height);
    let bounds = Rect {
        x: 0,
        y: 0,
        width: i32::try_from(width).unwrap_or(i32::MAX),
        height: i32::try_from(height).unwrap_or(i32::MAX),
    };
    surface.clear(tone::PAPER);
    let rule = max(1, bounds.width / 100);
    for edge in [
        Rect {
            width: bounds.width,
            height: rule,
            ..bounds
        },
        Rect {
            y: bounds.height - rule,
            height: rule,
            ..bounds
        },
        Rect {
            width: rule,
            ..bounds
        },
        Rect {
            x: bounds.width - rule,
            width: rule,
            ..bounds
        },
    ] {
        surface.fill_rect(edge, tone::RULE);
    }
    let inset = max(rule * 3, bounds.width / 12);
    let measure = bounds.width - inset * 2;
    if measure <= 0 {
        stamp_format_badge_on(&mut surface, badge);
        return surface.pixels;
    }
    let chip = format_badge_size(badge);
    let text_bottom = (bounds.height - inset - chip.1 - inset / 2).max(inset);
    let line = FontSize::Caption.line_height_in(Face::Reading);
    let room = ((text_bottom - inset) / line).max(1);
    let room = usize::try_from(room).unwrap_or(1);
    let mut lines = wrap_text_in(text, measure, FontSize::Caption, Face::Reading);
    if lines.len() > room {
        lines.truncate(room);
        if let Some(last) = lines.last_mut() {
            *last = one_line(&format!("{last}…"), measure, FontSize::Caption);
        }
    }
    draw_lines_in(
        &mut surface,
        &lines,
        inset,
        inset,
        FontSize::Caption,
        Face::Reading,
        tone::INK,
        bounds,
    );
    stamp_format_badge_on(&mut surface, badge);
    surface.pixels
}

/// Paints a format chip in the trailing foot of an existing cover.
///
/// The chip lives inside the picture so a shelf does not grow a second
/// chrome for "this is a PDF". Empty or oversized badges are ignored.
pub fn stamp_format_badge(pixels: &mut [u8], width: u32, height: u32, badge: &str) {
    let Ok(pixel_width) = usize::try_from(width) else {
        return;
    };
    let Ok(pixel_height) = usize::try_from(height) else {
        return;
    };
    if pixels.len() != pixel_width.saturating_mul(pixel_height) {
        return;
    }
    let mut surface = Surface {
        width: pixel_width,
        height: pixel_height,
        pixels: pixels.to_vec(),
        chroma: None,
    };
    stamp_format_badge_on(&mut surface, badge);
    pixels.copy_from_slice(&surface.pixels);
}

fn format_badge_size(badge: &str) -> (i32, i32) {
    let label: String = badge.chars().take(TILE_BADGE_LIMIT).collect();
    let text = measure_text_in(&label, FontSize::Caption, Face::Text);
    let pad = FontSize::Caption.line_height() / 4;
    (
        (text.0 + pad * 2).max(FontSize::Caption.line_height()),
        text.1 + pad,
    )
}

fn stamp_format_badge_on(surface: &mut Surface, badge: &str) {
    let label: String = badge
        .chars()
        .take(TILE_BADGE_LIMIT)
        .collect::<String>()
        .to_ascii_lowercase();
    if label.is_empty() {
        return;
    }
    let bounds = Rect {
        x: 0,
        y: 0,
        width: i32::try_from(surface.width).unwrap_or(i32::MAX),
        height: i32::try_from(surface.height).unwrap_or(i32::MAX),
    };
    let (chip_width, chip_height) = format_badge_size(&label);
    let inset = max(2, bounds.width / 24);
    let rect = Rect {
        x: bounds.width - inset - chip_width,
        y: bounds.height - inset - chip_height,
        width: chip_width,
        height: chip_height,
    };
    surface.fill_rect(rect, tone::INK);
    let pad = FontSize::Caption.line_height() / 4;
    draw_text_in(
        surface,
        &label,
        rect.x + pad,
        rect.y + pad / 2,
        FontSize::Caption,
        Face::Text,
        tone::PAPER,
        bounds,
    );
}

/// How far a smaller label is lowered to stand on the baseline of the larger
/// value beside it: the difference in their ascents when the faces give them,
/// and the difference in line heights, `boxes`, when they do not.
fn label_drop(value_ascent: Option<i32>, label_ascent: Option<i32>, boxes: i32) -> i32 {
    match (value_ascent, label_ascent) {
        (Some(value), Some(label)) => value.saturating_sub(label),
        _ => boxes,
    }
    .max(0)
}

fn section_lead(metrics: &DisplayMetrics) -> i32 {
    metrics.space(if landscape::compact(metrics) {
        Space::Tight
    } else {
        Space::Small
    })
}

/// The height a [`Node::Section`] header occupies, lead and trail included.
///
/// Public because pagination happens in the application, one layer above the
/// engine that knows this number.
#[must_use]
pub fn section_height(metrics: &DisplayMetrics) -> i32 {
    section_lead(metrics)
        .saturating_add(FontSize::Caption.line_height())
        .saturating_add(metrics.space(Space::Tight))
}

/// The banner's actual measured height, for paginators reserving an inline
/// result before their rows. `width` is the content width, including padding.
#[must_use]
pub fn banner_height(text: &str, width: i32, metrics: &DisplayMetrics) -> i32 {
    banner_height_with(text, BannerLevel::Info, false, width, metrics)
}

/// The same, for a banner of any level and with or without its action.
///
/// A banner gives a column to its mark, so its words wrap narrower than the
/// page, and an action may take a line of its own under the words. A
/// paginator that measured only the words reserved a line too little for
/// each, and the last row of the page went under the bar, which is why
/// retries were kept off the banners they answer.
///
/// Without the action's label this cannot tell whether the action fits at
/// the end of the words, so it answers with the height of an action on a line
/// of its own: the most the banner can take, which never puts a row under the
/// bar. [`banner_height_labelled`] gives the exact height.
#[must_use]
pub fn banner_height_with(
    text: &str,
    level: BannerLevel,
    action: bool,
    width: i32,
    metrics: &DisplayMetrics,
) -> i32 {
    with_text_scale(metrics.text_scale, || {
        let width = if legacy_typography() {
            width
        } else {
            width.min(metrics.readable_width())
        };
        let words = plan_banner(text, level, None, width, metrics).height;
        if action {
            words
                .saturating_add(banner_action_height(metrics))
                .saturating_add(metrics.space(Space::Tight))
        } else {
            words
        }
    })
}

/// The height a banner takes with an action labelled `action`, or with none,
/// exactly as it is drawn.
#[must_use]
pub fn banner_height_labelled(
    text: &str,
    level: BannerLevel,
    action: Option<&str>,
    width: i32,
    metrics: &DisplayMetrics,
) -> i32 {
    with_text_scale(metrics.text_scale, || {
        let width = if legacy_typography() {
            width
        } else {
            width.min(metrics.readable_width())
        };
        plan_banner(text, level, action, width, metrics).height
    })
}

fn banner_height_for_lines(lines: usize, metrics: &DisplayMetrics) -> i32 {
    i32::try_from(lines)
        .unwrap_or(i32::MAX)
        .saturating_mul(FontSize::Body.line_height())
        .saturating_add(2 * metrics.space(Space::Small))
        .max(metrics.touch_target_minimum())
}

/// Breaks a list into pages, keeping every section header with its first row.
///
/// `rows` carries an optional section title against each row; the title is
/// understood to be drawn immediately above that row. A page break is never
/// taken between the two, because a header alone at the foot of a page with
/// its contents overleaf is the single most common way a paginated layout
/// reads as broken -- and on a panel that takes a second to turn, the reader
/// has a whole second to look at it.
///
/// Returns row indices per page, the same as [`paginate_rows`]. Re-emit the
/// section title before any row on a page that carries one.
#[must_use]
pub fn paginate_rows_in_sections(
    rows: &[(Option<&str>, &str, &str)],
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Vec<Vec<usize>> {
    let rows: Vec<_> = rows
        .iter()
        .map(|&(section, title, summary)| (section, title, summary, ""))
        .collect();
    paginate_rows_in_sections_with_trailing(&rows, metrics, area)
}

/// The same, for sectioned rows that carry a value at their trailing edge.
///
/// The value keeps its column and the title and summary wrap in what is
/// left, so a list drawn with values and paginated without them counts
/// lines the rows will not have, and its last row lands under the footer.
#[must_use]
pub fn paginate_rows_in_sections_with_trailing(
    rows: &[(Option<&str>, &str, &str, &str)],
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Vec<Vec<usize>> {
    // A gap, the divider drawn inside it, then another gap: the engine
    // advances by the row's height and a gap, then leaves a second gap after
    // the rule it draws before the next row. The rule's own thickness is not
    // part of the stride, and counting it instead of the second gap made
    // every separator eight pixels short -- enough, over four of them, to
    // pull a whole extra row onto a page it then overflowed.
    let separator = area.gap * 2;
    let header = section_height(metrics);
    let mut pages: Vec<Vec<usize>> = Vec::new();
    let mut page: Vec<usize> = Vec::new();
    let mut used = 0;

    for (index, (section, title, summary, trailing)) in rows.iter().enumerate() {
        // The header and the row it introduces are measured as one block, so
        // the break can only ever fall before the header or after the row.
        let height = measured_row_height(
            metrics,
            area,
            title,
            summary,
            trailing,
            false,
            row_mark_column(metrics),
        ) + if section.is_some() { header } else { 0 };
        let spacing = if page.is_empty() { 0 } else { separator };
        if !page.is_empty() && used + spacing + height > area.height {
            pages.push(std::mem::take(&mut page));
            used = 0;
        }
        let spacing = if page.is_empty() { 0 } else { separator };
        used += spacing + height;
        page.push(index);
        if used > area.height && page.len() == 1 {
            pages.push(std::mem::take(&mut page));
            used = 0;
        }
    }
    if !page.is_empty() {
        pages.push(page);
    }
    pages
}

/// How wide a row's title really is beside whatever shares its right edge.
///
/// The value and the overflow mark are measured first and keep their columns;
/// the title wraps inside what is left. Anything that measures such a row --
/// paginating it, clamping its title -- has to use this, or it measures a
/// width the row will never have and comes back one line short.
#[must_use]
pub fn row_title_width(
    metrics: &DisplayMetrics,
    area: ProseArea,
    trailing: &str,
    menu: bool,
) -> i32 {
    row_title_width_beside(metrics, area, trailing, menu, row_mark_column(metrics))
}

/// The same, for a list whose lead column is not a mark's.
fn row_title_width_beside(
    metrics: &DisplayMetrics,
    area: ProseArea,
    trailing: &str,
    menu: bool,
    lead: i32,
) -> i32 {
    let edge = RowEdge {
        trailing,
        menu,
        button: None,
        badge: false,
    };
    row_title_width_at_edge_beside(metrics, area, edge, lead)
}

/// Everything that shares a row's right edge with its words.
///
/// The layout engine measures each of these before the title and gives the
/// title what is left: the overflow mark, then a row button, then a badge,
/// then a trailing value. A paginator or a clamp that leaves one of them out
/// measures a width the row will never have, so a title it counted as one
/// line is drawn on two and the last row of the page falls under the bar.
/// Describe each row the way it is built.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RowEdge<'a> {
    /// A short value against the edge, as `rows_with_trailing` sets it. Empty
    /// for none.
    pub trailing: &'a str,
    /// Whether the row carries an overflow mark.
    pub menu: bool,
    /// The label of the row's button, if it has one.
    pub button: Option<&'a str>,
    /// Whether the row carries a count. A badge keeps the same width whatever
    /// it says, so the count itself is not needed to measure it.
    pub badge: bool,
}

impl<'a> RowEdge<'a> {
    /// Nothing at the edge: the row's words have its whole width.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            trailing: "",
            menu: false,
            button: None,
            badge: false,
        }
    }

    /// The same edge, with an overflow mark.
    #[must_use]
    pub const fn with_menu(mut self) -> Self {
        self.menu = true;
        self
    }

    /// The same edge, with a button labelled `label`.
    #[must_use]
    pub const fn with_button(mut self, label: &'a str) -> Self {
        self.button = Some(label);
        self
    }

    /// The same edge, with a count badge.
    #[must_use]
    pub const fn with_badge(mut self) -> Self {
        self.badge = true;
        self
    }

    /// The same edge, with a trailing value.
    #[must_use]
    pub const fn with_trailing(mut self, value: &'a str) -> Self {
        self.trailing = value;
        self
    }
}

/// How wide a row's title really is beside everything at its right edge.
///
/// The width [`row_title_width`] gives, once a row button and a badge are
/// paid for as well, so a title clamped with it is clamped at the width it
/// is drawn at.
#[must_use]
pub fn row_title_width_at_edge(metrics: &DisplayMetrics, area: ProseArea, edge: RowEdge) -> i32 {
    row_title_width_at_edge_beside(metrics, area, edge, row_mark_column(metrics))
}

/// The same, for a list whose lead column is not a mark's. The arithmetic is
/// the `Node::Rows` arm's, in its order, and if that changes this must.
fn row_title_width_at_edge_beside(
    metrics: &DisplayMetrics,
    area: ProseArea,
    edge: RowEdge,
    lead: i32,
) -> i32 {
    let padding = metrics.space(Space::Small);
    let mut width = row_text_width_beside(metrics, area, lead);
    if edge.menu {
        width = max(1, width - metrics.touch_target_default());
    }
    if let Some(label) = edge.button {
        // The engine lets a button have a third of the row, and a list's row
        // spans the content width, which on a wide panel is more than the
        // readable measure a paginator is handed. Capped at a third of the
        // measure instead, a label that fits the row's third but not the
        // measure's was counted cut short and drawn whole, and the title
        // beside it took a line more than it was clamped to. The wider cap
        // only ever measures the title narrower than it is drawn.
        let row = max(area.width, metrics.content_width());
        let label = one_line(label, max(1, row / 3), FontSize::Body);
        let wide = measure_text(&label, FontSize::Body)
            .0
            .saturating_add(2 * padding)
            .max(metrics.touch_target_minimum());
        width = max(1, width - wide.saturating_add(padding));
    }
    if edge.badge {
        width = max(1, width - row_badge_width(metrics).saturating_add(padding));
    }
    if edge.trailing.is_empty() {
        return width;
    }
    let value = one_line(edge.trailing, width, FontSize::Caption);
    max(
        1,
        width - measure_text(&value, FontSize::Caption).0 - padding,
    )
}

/// Breaks a list of rows into pages, measuring each row with what stands at
/// its right edge.
///
/// For a list where some rows carry a button or a count and others do not,
/// or where a row carries an overflow mark as well: each row is measured at
/// the width its own title will have. Returns row indices per page, as
/// [`paginate_rows_with_trailing`] does, with one empty page for no rows.
#[must_use]
pub fn paginate_rows_with_edges(
    rows: &[(&str, &str, RowEdge)],
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Vec<Vec<usize>> {
    let lead = row_mark_column(metrics);
    let heights = rows.iter().map(|(title, summary, edge)| {
        measured_row_height_at_edge(metrics, area, title, summary, *edge, lead)
    });
    paginate_row_heights(heights, area)
}

/// Breaks a list of rows into pages that fit, returning the row indices on each.
///
/// There is no scrolling anywhere in this UI and there should not be: a panel
/// that takes the better part of a second to repaint cannot follow a finger,
/// and a partial refresh chasing a moving list is exactly the operation that
/// leaves ghosting behind. A page turn is one refresh with a stable result,
/// which is also what a book does.
///
/// So a list longer than the panel is paged rather than cut off, and this is
/// how an application finds out where the folds are. Heights come from the
/// same wrapping and spacing the layout engine uses, so a page that fits here
/// is a page that will be drawn whole.
#[must_use]
/// Whether a node sizes itself to all the room it is handed: a board, a grid
/// of squares or a terminal, here or in a band beside other things.
fn fills_the_room(node: &Node) -> bool {
    match node {
        Node::Grid { square: true, .. }
        | Node::Board { .. }
        | Node::PencilBoard { .. }
        | Node::Terminal { .. } => true,
        Node::Band { slots, .. } => slots
            .iter()
            .any(|slot| slot.nodes.iter().any(fills_the_room)),
        _ => false,
    }
}

/// Room left above `node` beyond the gap every block gets, given the block
/// laid out before it.
///
/// Folio set every block one millimetre from the next. A heading opening a
/// second section sat as close to the paragraph above it, which it ends, as to
/// the one under it, which it introduces, and a button sat on the last line of
/// the sentence explaining it. Protocol 17 groups by space instead: a heading
/// that follows anything is set four millimetres below it, and the first
/// button after anything that is not a button two. A run of buttons stays one
/// millimetre apart, because a stack of them is one group. A page of a book is
/// left alone, for the reason [`DisplayMetrics::below_top_bar`] gives.
fn space_before(
    previous: Option<&Node>,
    node: &Node,
    metrics: &DisplayMetrics,
    prose: Face,
) -> i32 {
    if typography() < Typography::Quiet || prose == Face::Reading || room_given_up() {
        return 0;
    }
    let Some(previous) = previous else {
        return 0;
    };
    // A fill or a spacer has already said how far apart the two should be.
    if matches!(previous, Node::Flex { .. } | Node::Spacer { .. }) {
        return 0;
    }
    let action = |node: &Node| matches!(node, Node::Button { .. } | Node::Band { .. });
    let wanted = match node {
        Node::Heading { .. } if !matches!(previous, Node::Heading { .. }) => Space::Medium,
        _ if action(node) && !action(previous) => Space::Small,
        _ => return 0,
    };
    metrics
        .space(wanted)
        .saturating_sub(metrics.space(Space::Tight))
}

/// Where one root flow node landed: which layout nodes it produced, and the
/// room it was laid out in.
struct PlacedFlowNode {
    position: usize,
    nodes: std::ops::Range<usize>,
    top: i32,
    end: i32,
    bottom: i32,
    bounded: bool,
}

/// Sets a band that sits directly above or below a chess or draughts board
/// to the board's own width.
///
/// A board is as large as the height left for it allows, and so is often a
/// little narrower than the page and centred on it. The bars round it, a
/// player's name and clock, were set to the page instead, so the clock stood
/// a few pixels past the board's right edge and the name a few pixels before
/// its left one. Laying the band out again at the board's width lines both
/// up with the squares. A band that would come out a different height at
/// that width keeps the place it had, since everything under it is already
/// set.
fn align_bands_with_boards(
    nodes: &[Node],
    placed: &[PlacedFlowNode],
    margin: i32,
    metrics: &DisplayMetrics,
    prose: Face,
    layout: &mut Layout,
) {
    let mut replacements: Vec<(std::ops::Range<usize>, Vec<LayoutNode>)> = Vec::new();
    for (index, board) in placed.iter().enumerate() {
        let squares = layout.nodes[board.nodes.clone()].iter().filter(|node| {
            matches!(
                node.kind,
                LayoutKind::Cell(_, CellStyle::BoardLight | CellStyle::BoardDark, _)
            )
        });
        let Some((left, right)) = squares.fold(None, |edges: Option<(i32, i32)>, node| {
            let (left, right) = (node.rect.x, node.rect.x + node.rect.width);
            Some(edges.map_or((left, right), |(l, r)| (l.min(left), r.max(right))))
        }) else {
            continue;
        };
        let neighbours = [index.checked_sub(1), Some(index + 1)];
        for band in neighbours
            .into_iter()
            .flatten()
            .filter_map(|at| placed.get(at))
        {
            if band.position.abs_diff(board.position) != 1
                || !matches!(nodes[band.position], Node::Band { .. })
                || replacements.iter().any(|(range, _)| *range == band.nodes)
            {
                continue;
            }
            let was = &layout.nodes[band.nodes.clone()];
            let band_left = was.iter().map(|node| node.rect.x).min().unwrap_or(margin);
            let band_right = was
                .iter()
                .map(|node| node.rect.x + node.rect.width)
                .max()
                .unwrap_or(left);
            if band_left >= left && band_right <= right {
                continue;
            }
            let mut scratch = Layout {
                prose_face: layout.prose_face,
                ..Layout::default()
            };
            let end = with_flow_height_bound(band.bounded, || {
                layout_flow_node(
                    &nodes[band.position],
                    left,
                    band.top,
                    right - left,
                    band.bottom,
                    0,
                    metrics,
                    prose,
                    &mut scratch,
                )
            });
            if end == band.end && scratch.nodes.len() == band.nodes.len() {
                replacements.push((band.nodes.clone(), scratch.nodes));
            }
        }
    }
    for (range, replacement) in replacements {
        layout.nodes.splice(range, replacement);
    }
}

/// How much room trailing nodes need, so flexible content can leave it.
///
/// Measured by laying them out into a layout that is thrown away, which is the
/// only measurement that cannot drift from the one that gets drawn.
#[allow(clippy::too_many_arguments)]
fn flow_node_bottom(
    node: &Node,
    following: &[Node],
    margin: i32,
    width: i32,
    bottom: i32,
    metrics: &DisplayMetrics,
    prose: Face,
    gap: i32,
    book_margins: bool,
    rhythm: bool,
) -> i32 {
    let flexible = matches!(
        node,
        Node::Text { .. }
            | Node::RichText { .. }
            | Node::PagedList { .. }
            | Node::Terminal { .. }
            | Node::Grid { square: true, .. }
            | Node::Picture { .. }
    );
    let protects_interaction = following.iter().any(node_has_enabled_interaction);
    let board_with_details = landscape::compact(metrics)
        && matches!(
            node,
            Node::Grid {
                square: true,
                columns: 12,
                ..
            }
        );
    if matches!(node, Node::Splash { .. })
        || (flexible && protects_interaction)
        || board_with_details
    {
        bottom.saturating_sub(trailing_height(
            following,
            margin,
            width,
            bottom,
            metrics,
            prose,
            gap,
            book_margins,
            rhythm.then_some(node),
        ))
    } else {
        bottom
    }
}

///
/// `after` is the node the trailing ones follow, in a flow spaced by
/// [`space_before`], and `None` in one that is not, so this pays for exactly
/// the space the flow will leave.
#[allow(clippy::too_many_arguments)]
fn trailing_height(
    nodes: &[Node],
    margin: i32,
    width: i32,
    bottom: i32,
    metrics: &DisplayMetrics,
    prose: Face,
    gap: i32,
    book_margins: bool,
    after: Option<&Node>,
) -> i32 {
    if nodes.is_empty() {
        return 0;
    }
    // A scratch pass measures; it is not the frame. What it cuts short says
    // nothing about whether the frame fits.
    let outer = CUT_SHORT.with(std::cell::Cell::get);
    // Interactive contents rows need the same compact spacing and face
    // here as in the final layout. Otherwise the reserved rows can push
    // the preceding heading and the first links above the panel.
    let mut scratch = Layout {
        book_margins,
        prose_face: prose,
        ..Layout::default()
    };
    let mut cursor: i32 = 0;
    let mut previous = after;
    for node in nodes {
        if scratch.nodes.len() >= MAX_LAYOUT_NODES {
            break;
        }
        if after.is_some() {
            cursor = cursor.saturating_add(space_before(previous, node, metrics, prose));
            previous = Some(node);
        }
        cursor = layout_flow_node(
            node,
            margin,
            cursor,
            width,
            bottom,
            0,
            metrics,
            prose,
            &mut scratch,
        );
        cursor = cursor.saturating_add(gap);
    }
    CUT_SHORT.with(|cut| cut.set(outer));
    cursor
}

/// How tall one row comes out, measured the way the layout engine measures it.
///
/// Including the columns a trailing value and an overflow mark keep for
/// themselves. Pagination that ignores either wraps the title and the summary
/// at a width the row will never have, comes back one row short per page, and
/// the extra row is drawn under the bottom bar where it is clipped away.
fn measured_row_height(
    metrics: &DisplayMetrics,
    area: ProseArea,
    title: &str,
    summary: &str,
    trailing: &str,
    menu: bool,
    lead: i32,
) -> i32 {
    let edge = RowEdge {
        trailing,
        menu,
        button: None,
        badge: false,
    };
    measured_row_height_at_edge(metrics, area, title, summary, edge, lead)
}

/// The same, with a row button and a badge paid for as well.
fn measured_row_height_at_edge(
    metrics: &DisplayMetrics,
    area: ProseArea,
    title: &str,
    summary: &str,
    edge: RowEdge,
    lead: i32,
) -> i32 {
    let padding = metrics.space(Space::Small);
    let text_width = row_title_width_at_edge_beside(metrics, area, edge, lead);
    let title_height =
        wrap_text(title, text_width, FontSize::Body).len() as i32 * FontSize::Body.line_height();
    let summary_height = if summary.is_empty() {
        0
    } else {
        wrap_text(summary, text_width, FontSize::Caption).len() as i32
            * FontSize::Caption.line_height()
    };
    // Never shorter than a finger, however terse the entry is: the same
    // floor the layout engine applies.
    max(
        metrics.touch_target_default(),
        title_height + summary_height + padding * 2,
    )
}

/// The same, for rows that carry a value at their trailing edge.
///
/// A separate entry point rather than a fourth argument to [`paginate_rows`],
/// because it mirrors the builder: a screen either sets rows or sets rows with
/// trailing values, and it should paginate with the one it draws with.
#[must_use]
pub fn paginate_rows_with_trailing(
    rows: &[(&str, &str, &str)],
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Vec<Vec<usize>> {
    paginate_rows_measured(rows, metrics, area, false, row_mark_column(metrics))
}

/// Paginate rows with a cover-sized leading column, including glyph fallbacks.
#[must_use]
pub fn paginate_cover_rows(
    rows: &[(&str, &str, &str)],
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Vec<Vec<usize>> {
    paginate_rows_measured(rows, metrics, area, false, metrics.touch_target_default())
}

/// The same, for a ranked list, whose rows lead with digits rather than a mark.
///
/// `highest` is the largest rank the list will show, because the column is as
/// wide as the widest number in it. Measured against a mark instead, every
/// title loses the difference and a headline that is drawn on one line is
/// paginated as two, so the page comes back a row short and the white at the
/// foot of it is a row's worth.
#[must_use]
pub fn paginate_ranked_rows_with_trailing(
    rows: &[(&str, &str, &str)],
    metrics: &DisplayMetrics,
    area: ProseArea,
    highest: u16,
) -> Vec<Vec<usize>> {
    paginate_rows_measured(
        rows,
        metrics,
        area,
        false,
        row_rank_column(metrics, highest),
    )
}

/// The same, for rows that carry an overflow mark against their right edge.
///
/// A separate entry point for the same reason as
/// [`paginate_rows_with_trailing`]: a screen paginates with the shape it
/// draws with. The mark keeps a finger's width whatever the row says, so a
/// list paginated without it fits one line more per row than it will get.
#[must_use]
pub fn paginate_rows_with_menu(
    rows: &[(&str, &str)],
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Vec<Vec<usize>> {
    let rows: Vec<(&str, &str, &str)> = rows
        .iter()
        .map(|(title, summary)| (*title, *summary, ""))
        .collect();
    paginate_rows_measured(&rows, metrics, area, true, row_mark_column(metrics))
}

fn paginate_rows_measured(
    rows: &[(&str, &str, &str)],
    metrics: &DisplayMetrics,
    area: ProseArea,
    menu: bool,
    lead: i32,
) -> Vec<Vec<usize>> {
    let heights = rows.iter().map(|(title, summary, trailing)| {
        measured_row_height(metrics, area, title, summary, trailing, menu, lead)
    });
    paginate_row_heights(heights, area)
}

/// Packs rows of known heights into pages of `area`, returning the indices on
/// each, and one empty page for no rows.
fn paginate_row_heights(heights: impl Iterator<Item = i32>, area: ProseArea) -> Vec<Vec<usize>> {
    // A gap, the divider drawn inside it, then another gap: the engine
    // advances by the row's height and a gap, then leaves a second gap after
    // the rule it draws before the next row. The rule's own thickness is not
    // part of the stride, and counting it instead of the second gap made
    // every separator eight pixels short -- enough, over four of them, to
    // pull a whole extra row onto a page it then overflowed.
    let separator = area.gap * 2;
    let mut pages: Vec<Vec<usize>> = Vec::new();
    let mut page: Vec<usize> = Vec::new();
    let mut used = 0;
    for (index, height) in heights.enumerate() {
        let spacing = if page.is_empty() { 0 } else { separator };
        if !page.is_empty() && used + spacing + height > area.height {
            pages.push(std::mem::take(&mut page));
            used = 0;
        }
        let spacing = if page.is_empty() { 0 } else { separator };
        used += spacing + height;
        page.push(index);
        if used > area.height && page.len() == 1 {
            pages.push(std::mem::take(&mut page));
            used = 0;
        }
    }
    if !page.is_empty() {
        pages.push(page);
    }
    if pages.is_empty() {
        pages.push(Vec::new());
    }
    pages
}

#[must_use]
pub fn paginate_rows(
    rows: &[(&str, &str)],
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Vec<Vec<usize>> {
    // A gap, the divider drawn inside it, then another gap: the engine
    // advances by the row's height and a gap, then leaves a second gap after
    // the rule it draws before the next row. The rule's own thickness is not
    // part of the stride, and counting it instead of the second gap made
    // every separator eight pixels short -- enough, over four of them, to
    // pull a whole extra row onto a page it then overflowed.
    let separator = area.gap * 2;
    let mut pages: Vec<Vec<usize>> = Vec::new();
    let mut page: Vec<usize> = Vec::new();
    let mut used = 0;

    for (index, (title, summary)) in rows.iter().enumerate() {
        let height = measured_row_height(
            metrics,
            area,
            title,
            summary,
            "",
            false,
            row_mark_column(metrics),
        );
        let spacing = if page.is_empty() { 0 } else { separator };
        if !page.is_empty() && used + spacing + height > area.height {
            pages.push(std::mem::take(&mut page));
            used = 0;
        }
        let spacing = if page.is_empty() { 0 } else { separator };
        used += spacing + height;
        page.push(index);
        // A single row taller than the whole area still gets a page of its
        // own, because the alternative is an entry that can never be reached.
        if used > area.height && page.len() == 1 {
            pages.push(std::mem::take(&mut page));
            used = 0;
        }
    }
    if !page.is_empty() {
        pages.push(page);
    }
    pages
}

/// Breaks a grid of tiles into pages that fit, returning the tile indices on each.
///
/// The companion to [`paginate_rows`] for the tile shape. The arithmetic is
/// the layout engine's own: an application that guessed a tile count would be
/// right on one panel and wrong on every other, and being wrong here does not
/// look like a layout bug, the layout engine drops what does not fit in
/// silence, so the last few entries simply cease to exist.
#[must_use]
pub fn paginate_tiles(
    count: usize,
    metrics: &DisplayMetrics,
    shape: TileShape,
    area: ProseArea,
) -> Vec<Vec<usize>> {
    let columns = max(
        1,
        if legacy_typography() {
            metrics.grid_columns(shape)
        } else {
            metrics.grid_columns_for_width(shape, area.width)
        },
    );
    let gutter = metrics.space(Space::Small);
    let row_gap = metrics.space(shape.row_gap());
    let cell = (area.width - gutter * (columns as i32 - 1)) / columns as i32;
    let body = cell * shape.eighths() / 8;
    let label_band = FontSize::Caption.line_height() + metrics.space(Space::Tight);
    let cell_height = max(1, body.saturating_add(label_band));
    // At least one row, however short the area is. A page that holds nothing
    // is a catalogue that can never be read.
    let rows = max(1, (area.height + row_gap) / (cell_height + row_gap));
    let per_page = columns * rows as usize;
    if count == 0 {
        return vec![Vec::new()];
    }
    (0..count)
        .collect::<Vec<_>>()
        .chunks(per_page)
        .map(<[usize]>::to_vec)
        .collect()
}

/// Wraps at Unicode line-break opportunities using the typeface's exact width.
///
/// Exceptionally long tokens are split at grapheme boundaries. A proportional
/// run of `W`s therefore cannot overflow while a run of `i`s wastes half a
/// line, and combining marks are never detached from their base character.
#[must_use]
pub fn wrap_text(text: &str, max_width: i32, size: FontSize) -> Vec<String> {
    wrap_text_in(text, max_width, size, Face::Text)
}

/// Breaks `text` to `max_width`, measured in the face it will be drawn in.
///
/// The face is not decoration here. A serif and a sans of the same size set the
/// same words to different widths, so wrapping against one and drawing in the
/// other puts lines past the margin and loses the end of a page.
#[must_use]
pub fn wrap_text_in(text: &str, max_width: i32, size: FontSize, face: Face) -> Vec<String> {
    let lines = wrap_ranges(text, max_width, size, face);
    if lines.is_empty() {
        return vec![String::new()];
    }
    lines
        .into_iter()
        .map(|line| text[line.0..line.1].to_owned())
        .collect()
}

/// The same, for a paragraph with formulas set into it.
///
/// A page is counted before it is drawn, and until now it was counted from
/// the words a formula was written as rather than the picture drawn over
/// them. The two are different widths, so a paragraph wrapped one way and
/// drawn the other came out a line longer than the page had room for, and
/// that line was drawn over the page number at the foot of it.
#[must_use]
pub fn wrap_text_with_formulae(
    text: &str,
    max_width: i32,
    size: FontSize,
    face: Face,
    formulae: &[InlineFormula],
    line_height: i32,
) -> Vec<String> {
    wrap_rich_text(text, &[], max_width, size, face, formulae, line_height)
}

/// The same, for a styled paragraph: a run set in an italic is measured in
/// it, so a page counted here breaks where the drawn paragraph does.
#[must_use]
pub fn wrap_rich_text(
    text: &str,
    spans: &[RichTextSpan],
    max_width: i32,
    size: FontSize,
    face: Face,
    formulae: &[InlineFormula],
    line_height: i32,
) -> Vec<String> {
    let lines = wrap_ranges_with(text, max_width, size, face, spans, formulae, line_height);
    if lines.is_empty() {
        return vec![String::new()];
    }
    lines
        .into_iter()
        .map(|line| text[line.0..line.1].to_owned())
        .collect()
}

/// Wrap an indented paragraph with the same measure used to paint it.
/// After the opening line the entire column belongs to the text.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn wrap_indented_text(
    text: &str,
    spans: &[RichTextSpan],
    width: i32,
    indent: i32,
    size: FontSize,
    face: Face,
    formulae: &[InlineFormula],
    line_height: i32,
) -> Vec<String> {
    let ranges = wrap_indented_ranges(
        text,
        width,
        indent,
        size,
        face,
        spans,
        formulae,
        line_height,
    );
    if ranges.is_empty() {
        return vec![String::new()];
    }
    ranges
        .into_iter()
        .map(|(from, to)| text[from..to].to_owned())
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn wrap_indented_ranges(
    text: &str,
    width: i32,
    indent: i32,
    size: FontSize,
    face: Face,
    spans: &[RichTextSpan],
    formulae: &[InlineFormula],
    line_height: i32,
) -> Vec<(usize, usize)> {
    wrap_ranges_from(
        text,
        0,
        &|line| {
            if line == 0 {
                width.saturating_sub(indent.max(0)).max(1)
            } else {
                width
            }
        },
        size,
        face,
        spans,
        formulae,
        line_height,
    )
}

/// The same wrapping, as byte offsets into `text` rather than copies of it.
///
/// What lets a run inside a paragraph be found on the page: a link is a range
/// of the paragraph's own bytes, and turning it into a rectangle means knowing
/// which line it landed on and how much of that line comes before it. Answering
/// from the strings alone is not possible -- wrapping drops the whitespace at
/// each break, so the lines put back together are not the paragraph.
///
/// Empty for text that wraps to nothing, which [`wrap_text_in`] turns back into
/// the single empty line every caller downstream expects.
fn wrap_ranges(text: &str, max_width: i32, size: FontSize, face: Face) -> Vec<(usize, usize)> {
    wrap_ranges_with(text, max_width, size, face, &[], &[], 0)
}

/// The same, for a paragraph with formulas set into it.
///
/// A formula is drawn at a width of its own that has nothing to do with the
/// width of the words standing in for it, so a line that would fit as a
/// string may not fit as a line, and the other way about. Breaking on the
/// drawn width is the only way the two agree.
fn wrap_ranges_with(
    text: &str,
    max_width: i32,
    size: FontSize,
    face: Face,
    spans: &[RichTextSpan],
    formulae: &[InlineFormula],
    line_height: i32,
) -> Vec<(usize, usize)> {
    if max_width <= 0 {
        return Vec::new();
    }
    wrap_ranges_from(
        text,
        0,
        &|_| max_width,
        size,
        face,
        spans,
        formulae,
        line_height,
    )
}

/// The same, from byte `from` on, with each line as wide as `widths` says for
/// its index: the lines set beside an initial are narrower than the rest.
#[allow(clippy::too_many_arguments)]
fn wrap_ranges_from(
    text: &str,
    from: usize,
    widths: &dyn Fn(usize) -> i32,
    size: FontSize,
    face: Face,
    spans: &[RichTextSpan],
    formulae: &[InlineFormula],
    line_height: i32,
) -> Vec<(usize, usize)> {
    if text.is_empty() || from >= text.len() || !text.is_char_boundary(from) {
        return Vec::new();
    }
    let mut opportunities = with_typesetter(face, |typesetter| typesetter.line_breaks(text))
        .unwrap_or_else(|| fallback_line_breaks(text));
    if typography() >= Typography::Fine {
        opportunities.retain(|&(end, opportunity)| {
            opportunity == BreakOpportunity::Mandatory || !strands_a_fragment(text, end)
        });
    }
    let graphemes = with_typesetter(face, |typesetter| typesetter.grapheme_boundaries(text))
        .unwrap_or_else(|| {
            text.char_indices()
                .map(|(offset, character)| offset + character.len_utf8())
                .collect()
        });
    // One measure for every question asked of a line, in the face and the
    // styles it is drawn in. A word too long for its line used to be cut
    // by the width it has in the interface face, whatever face was being
    // set: a narrower face than the reading one, so the piece cut off was
    // wider than the line it was cut for, and an address in a book or a
    // command in a table cell ran over the margin or into the next column.
    let fits = |from: usize, to: usize| {
        measure_rich_range(text, from, to, size, face, spans, formulae, line_height)
    };
    let mut lines: Vec<(usize, usize)> = Vec::new();
    let mut start = from;
    // A line the text itself begins keeps its indentation: code and verse say
    // something with it. Only a line the wrap began drops the spaces it was
    // broken at.
    let mut hard = true;
    while start < text.len() {
        let max_width = widths(lines.len()).max(1);
        if !hard {
            start = skip_soft_whitespace(text, start);
        }
        hard = false;
        if start == text.len() {
            break;
        }

        let mut best: Option<(usize, usize)> = None;
        let mut emitted = false;
        for &(end, opportunity) in opportunities.iter().filter(|entry| entry.0 > start) {
            let visible_end = if opportunity == BreakOpportunity::Mandatory {
                trim_line_separator(text, start, end)
            } else {
                end
            };
            let candidate = text[start..visible_end].trim_end_matches(char::is_whitespace);
            let candidate_end = start + candidate.len();
            if fits(start, candidate_end) <= max_width {
                best = Some((end, candidate_end));
                if opportunity == BreakOpportunity::Mandatory {
                    lines.push((start, candidate_end));
                    start = end;
                    emitted = true;
                    // The next line is one the text itself begins.
                    hard = true;
                    break;
                }
                continue;
            }

            if let Some((best_end, line_end)) = best.take() {
                lines.push((start, line_end));
                start = best_end;
            } else {
                let forced_end =
                    force_grapheme_break(text, start, visible_end, max_width, &graphemes, &fits);
                lines.push((start, start + text[start..forced_end].trim_end().len()));
                start = forced_end;
            }
            emitted = true;
            break;
        }

        if !emitted {
            let forced_end =
                force_grapheme_break(text, start, text.len(), max_width, &graphemes, &fits);
            lines.push((start, start + text[start..forced_end].trim_end().len()));
            start = forced_end;
        }
    }
    lines
}

/// Whether breaking a line at `end`, just after a hyphen, would leave two
/// letters or fewer on either side of it.
///
/// A short hyphenated word is read as one word: "Wi-" at the end of a line
/// and "Fi" at the start of the next is a word nobody recognises until they
/// have read both, and in a banner set beside its button it happened in the
/// commonest sentence there is, the one telling the reader to check their
/// Wi-Fi. A long compound still breaks at its hyphen, which is what the
/// hyphen is for. Only in [`Typography::Fine`]: an application at an older
/// protocol wrapped its lines at every hyphen.
fn strands_a_fragment(text: &str, end: usize) -> bool {
    let Some(before) = text.get(..end) else {
        return false;
    };
    let Some(hyphen) = before.chars().last() else {
        return false;
    };
    if !matches!(hyphen, '-' | '\u{2010}') {
        return false;
    }
    let head = before[..before.len() - hyphen.len_utf8()]
        .chars()
        .rev()
        .take_while(|character| !character.is_whitespace())
        .count();
    let tail = text[end..]
        .chars()
        .take_while(|character| {
            !character.is_whitespace() && !matches!(character, '-' | '\u{2010}')
        })
        .filter(|character| character.is_alphanumeric())
        .count();
    head < 3 || tail < 3
}

fn skip_soft_whitespace(text: &str, mut offset: usize) -> usize {
    while let Some(character) = text[offset..].chars().next() {
        if !character.is_whitespace() || is_line_separator(character) {
            break;
        }
        offset += character.len_utf8();
        if offset == text.len() {
            break;
        }
    }
    offset
}

fn trim_line_separator(text: &str, start: usize, mut end: usize) -> usize {
    while end > start {
        let Some((offset, character)) = text[start..end].char_indices().last() else {
            break;
        };
        if !is_line_separator(character) {
            break;
        }
        end = start + offset;
    }
    end
}

const fn is_line_separator(character: char) -> bool {
    matches!(character, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn force_grapheme_break(
    text: &str,
    start: usize,
    limit: usize,
    max_width: i32,
    graphemes: &[usize],
    measure: &dyn Fn(usize, usize) -> i32,
) -> usize {
    let mut first = None;
    let mut best = None;
    for &end in graphemes.iter().filter(|&&end| end > start && end <= limit) {
        first.get_or_insert(end);
        if measure(start, end) <= max_width {
            best = Some(end);
        } else {
            break;
        }
    }
    best.or(first).unwrap_or_else(|| {
        text[start..]
            .chars()
            .next()
            .map_or(text.len(), |character| start + character.len_utf8())
    })
}

/// The corner radius of a button, in tenths of a millimetre.
///
/// Square corners on a full-width outlined rectangle is what an HTML form
/// looked like in 1996, and it is most of why these controls read as
/// wireframes rather than as buttons.
pub const BUTTON_RADIUS_TENTH_MM: i32 = 10;
/// Corner radius of a command-deck pad. Larger than a keyboard key so a
/// fifteen-key grid reads as recessed hardware rather than a ruled board.
pub const PAD_RADIUS_TENTH_MM: i32 = 28;
/// Bezel of a command-deck pad, in tenths of a millimetre, for screens
/// measured in Folio. Heavier than a rule so the key sits in a dark frame the
/// way a Stream Deck key does.
pub const PAD_BORDER_TENTH_MM: i32 = 12;

/// The bezel a pad is drawn with in the edition being laid out.
///
/// A quarter millimetre on a modern panel. At 1.2 mm two keys on a page were the
/// heaviest ink on the panel, heavier than the bar and every button, and a
/// label as long as "Example" ran into the frame. A pad is still a rounded
/// square in ink, which is what separates it from a ruled board.
fn pad_border_tenth_mm() -> i32 {
    if typography() >= Typography::Quiet {
        3
    } else {
        PAD_BORDER_TENTH_MM
    }
}

/// How far a press mark sits inside the control it acknowledges, in tenths of
/// a millimetre. Enough to clear a row separator and the screen margin, not so
/// much that the mark stops covering the thing that was touched.
pub const PRESS_INSET_TENTH_MM: i32 = 12;

/// The corner radius of a press mark, in tenths of a millimetre.
pub const PRESS_RADIUS_TENTH_MM: i32 = 12;

/// How far a rounded rectangle's edge is pulled in on one row.
///
/// `from_edge` is the row's distance from the nearer horizontal edge, so the
/// same arithmetic serves the top corners and the bottom ones. Measured from
/// the middle of the pixel, in half units throughout, which is why everything
/// is doubled: a circle sampled at pixel corners is visibly flat on its axes.
fn corner_inset(radius: i32, from_edge: i32) -> i32 {
    if radius <= 0 || from_edge >= radius {
        return 0;
    }
    let reach = radius * 2;
    let rise = reach - from_edge * 2 - 1;
    let run = (reach * reach - rise * rise).max(0).isqrt();
    radius - (run + 1) / 2
}

/// The luminance of one colour, by the weights broadcast television settled
/// on for the same purpose: turning a colour picture into the grey one a
/// monochrome set would show.
///
/// Used wherever a colour pixel needs the single grey value the rest of the
/// pipeline reasons about: the planner's grey test, the greyscale panels, the
/// simulator's monochrome preview. Integer throughout; the weights sum to one
/// thousand so a grey colour comes back as exactly itself.
#[must_use]
pub const fn luma([red, green, blue]: [u8; 3]) -> u8 {
    let weighted = 299 * red as u32 + 587 * green as u32 + 114 * blue as u32;
    // Rounded, not truncated, so that (v, v, v) gives v for every v.
    ((weighted + 500) / 1000) as u8
}

/// A rendered frame: one grey byte per pixel, and, once anything has been
/// drawn in colour, three colour bytes per pixel beside it.
///
/// `pixels` is the frame as every greyscale panel and every existing caller
/// sees it, and it is always complete: a colour draw writes the luminance
/// here and the colour into `chroma`. `chroma` is absent until the first
/// colour draw and dropped again by [`Surface::clear`], so a frame with no
/// colour in it costs exactly what it did before colour existed, and a
/// runtime on a greyscale panel can ignore the plane altogether.
///
/// When `chroma` is present every grey write also lands in it as three
/// equal bytes, so the two planes describe one picture. Code that writes
/// `pixels` directly, as tests do, keeps that promise only while `chroma` is
/// `None`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Surface {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
    pub chroma: Option<Vec<u8>>,
}

impl Surface {
    #[must_use]
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![tone::PAPER; width.saturating_mul(height)],
            chroma: None,
        }
    }

    pub fn clear(&mut self, value: u8) {
        self.pixels.fill(value);
        self.chroma = None;
    }

    /// The colour of one pixel, whether or not the frame holds any colour.
    #[must_use]
    pub fn rgb_at(&self, index: usize) -> Option<[u8; 3]> {
        match &self.chroma {
            Some(chroma) => chroma
                .get(index * 3..index * 3 + 3)
                .map(|c| [c[0], c[1], c[2]]),
            None => self.pixels.get(index).map(|grey| [*grey; 3]),
        }
    }

    /// Whether any pixel of the frame is a colour rather than a grey.
    ///
    /// Cheap when no colour has been drawn; a scan of the colour plane when
    /// one exists, because a plane that was needed for one picture may since
    /// have been painted over in grey.
    #[must_use]
    pub fn has_colour(&self) -> bool {
        self.chroma
            .as_ref()
            .is_some_and(|chroma| chroma.chunks_exact(3).any(|c| c[0] != c[1] || c[1] != c[2]))
    }

    /// Whether any pixel inside `region` is a colour rather than a grey.
    #[must_use]
    pub fn region_has_colour(&self, region: Rect) -> bool {
        let Some(chroma) = &self.chroma else {
            return false;
        };
        let Some((left, top, width, height)) = region_extent(region) else {
            return false;
        };
        (top..top.saturating_add(height)).any(|y| {
            let start = y.saturating_mul(self.width).saturating_add(left) * 3;
            let end = start.saturating_add(width * 3);
            chroma
                .get(start..end)
                .unwrap_or(&[])
                .chunks_exact(3)
                .any(|c| c[0] != c[1] || c[1] != c[2])
        })
    }

    /// The colour bytes of `region`, one row at a time with three bytes per
    /// pixel, when the frame holds colour. The rows are borrowed from the
    /// frame rather than copied, so a caller writing them elsewhere pays for
    /// one buffer, not two. `None` for a frame that has no colour, or a
    /// region that is not inside it: the caller then has exactly the grey
    /// path it had.
    #[must_use]
    pub fn colour_rows(&self, region: Rect) -> Option<impl Iterator<Item = &[u8]> + '_> {
        let chroma = self.chroma.as_ref()?;
        let (left, top, width, height) = region_extent(region)?;
        if left.checked_add(width)? > self.width || top.checked_add(height)? > self.height {
            return None;
        }
        let stride = self.width * 3;
        Some((top..top + height).map(move |y| {
            let start = y * stride + left * 3;
            &chroma[start..start + width * 3]
        }))
    }

    /// The grey rows of `region`, or `None` for one not inside the surface.
    #[must_use]
    pub fn grey_rows(&self, region: Rect) -> Option<impl Iterator<Item = &[u8]> + '_> {
        let (left, top, width, height) = region_extent(region)?;
        if left.checked_add(width)? > self.width || top.checked_add(height)? > self.height {
            return None;
        }
        Some((top..top + height).map(move |y| {
            let start = y * self.width + left;
            &self.pixels[start..start + width]
        }))
    }

    /// The colour plane, brought into being from the grey one on first use.
    fn chroma_mut(&mut self) -> &mut Vec<u8> {
        if self.chroma.is_none() {
            let mut plane = Vec::with_capacity(self.pixels.len() * 3);
            for grey in &self.pixels {
                plane.extend_from_slice(&[*grey; 3]);
            }
            self.chroma = Some(plane);
        }
        self.chroma.as_mut().expect("just created")
    }

    /// Turns one pixel of both planes to its opposite.
    fn invert_at(&mut self, index: usize) {
        if let Some(pixel) = self.pixels.get_mut(index) {
            *pixel = u8::MAX - *pixel;
        }
        if let Some(chroma) = &mut self.chroma {
            if let Some(colour) = chroma.get_mut(index * 3..index * 3 + 3) {
                for channel in colour {
                    *channel = u8::MAX - *channel;
                }
            }
        }
    }

    /// [`Self::fill_rect`] in a [`Paint`]: a grey lands in both planes as it
    /// always has, and a colour brings the colour plane into being and keeps
    /// the grey plane at the colour's luminance, as [`Self::blend_colour`]
    /// does for one pixel.
    pub fn fill_rect_paint(&mut self, rect: Rect, paint: Paint) {
        match paint {
            Paint::Grey(value) => self.fill_rect(rect, value),
            Paint::Colour(colour) => {
                let bounds = Rect {
                    x: 0,
                    y: 0,
                    width: i32::try_from(self.width).unwrap_or(i32::MAX),
                    height: i32::try_from(self.height).unwrap_or(i32::MAX),
                };
                let Some(clipped) = rect.intersection(bounds) else {
                    return;
                };
                let grey = luma(colour);
                let width = self.width;
                let chroma = self.chroma_mut();
                for y in clipped.y..clipped.y + clipped.height {
                    let row = usize::try_from(y).unwrap_or(0).saturating_mul(width);
                    for x in clipped.x..clipped.x + clipped.width {
                        let index = row.saturating_add(usize::try_from(x).unwrap_or(0));
                        if let Some(target) = chroma.get_mut(index * 3..index * 3 + 3) {
                            target.copy_from_slice(&colour);
                        }
                    }
                }
                for y in clipped.y..clipped.y + clipped.height {
                    let row = usize::try_from(y).unwrap_or(0).saturating_mul(width);
                    for x in clipped.x..clipped.x + clipped.width {
                        let index = row.saturating_add(usize::try_from(x).unwrap_or(0));
                        if let Some(pixel) = self.pixels.get_mut(index) {
                            *pixel = grey;
                        }
                    }
                }
            }
        }
    }

    pub fn fill_rect(&mut self, rect: Rect, value: u8) {
        let bounds = Rect {
            x: 0,
            y: 0,
            width: i32::try_from(self.width).unwrap_or(i32::MAX),
            height: i32::try_from(self.height).unwrap_or(i32::MAX),
        };
        let Some((left, top, width, height)) = rect.intersection(bounds).and_then(region_extent)
        else {
            return;
        };
        for y in top..top + height {
            let start = y * self.width + left;
            if let Some(row) = self.pixels.get_mut(start..start + width) {
                row.fill(value);
            }
            if let Some(row) = self
                .chroma
                .as_mut()
                .and_then(|chroma| chroma.get_mut(start * 3..(start + width) * 3))
            {
                row.fill(value);
            }
        }
    }

    /// Turns every pixel in `rect` to its opposite tone.
    ///
    /// Done to the finished surface rather than by drawing the control
    /// differently, so it costs nothing to lay out, applies to every kind of
    /// control including the ones drawn from vectors, and reverses exactly by
    /// being done again. [`Surface::invert_press`] is what a touched control
    /// uses; this is the square, full-bleed form.
    pub fn invert_rect(&mut self, rect: Rect) {
        let bounds = Rect {
            x: 0,
            y: 0,
            width: i32::try_from(self.width).unwrap_or(i32::MAX),
            height: i32::try_from(self.height).unwrap_or(i32::MAX),
        };
        let Some((left, top, width, height)) = rect.intersection(bounds).and_then(region_extent)
        else {
            return;
        };
        for y in top..top + height {
            let start = y * self.width + left;
            for value in self
                .pixels
                .get_mut(start..start + width)
                .into_iter()
                .flatten()
            {
                *value = u8::MAX - *value;
            }
            for value in self
                .chroma
                .as_mut()
                .and_then(|chroma| chroma.get_mut(start * 3..(start + width) * 3))
                .into_iter()
                .flatten()
            {
                *value = u8::MAX - *value;
            }
        }
    }

    /// Turns every pixel inside a rounded `rect` to its opposite tone.
    ///
    /// The shape is derived from `rect` and `radius` alone, so this reverses
    /// exactly by being done again, which is the whole reason the press state
    /// is drawn by inverting a finished surface rather than by laying the
    /// control out twice.
    pub fn invert_rounded(&mut self, rect: Rect, radius: i32) {
        let bounds = Rect {
            x: 0,
            y: 0,
            width: i32::try_from(self.width).unwrap_or(i32::MAX),
            height: i32::try_from(self.height).unwrap_or(i32::MAX),
        };
        let radius = radius.clamp(0, min(rect.width, rect.height) / 2);
        for row in 0..rect.height {
            let inset = corner_inset(radius, min(row, rect.height - 1 - row));
            let span = Rect {
                x: rect.x.saturating_add(inset),
                y: rect.y.saturating_add(row),
                width: rect.width.saturating_sub(inset * 2),
                height: 1,
            };
            let Some(clipped) = span.intersection(bounds) else {
                continue;
            };
            let start = usize::try_from(clipped.y)
                .unwrap_or(0)
                .saturating_mul(self.width);
            for x in clipped.x..clipped.x + clipped.width {
                let index = start.saturating_add(usize::try_from(x).unwrap_or(0));
                self.invert_at(index);
            }
        }
    }

    /// Draws `rect` as a control the reader's finger is resting on.
    ///
    /// Inverting the control's whole hit rectangle was the obvious thing and
    /// the wrong one. A list row's rectangle is the full width of the panel and
    /// most of a centimetre tall, so a tap turned an eighth of the page solid
    /// black, edge to edge, between the rules above and below it. On a
    /// reflective panel that is not feedback, it is a flash, and it made a list
    /// that is otherwise quiet feel like a toy every time it was touched.
    ///
    /// So the mark is inset and its corners are taken off. It reads as
    /// something laid on the row rather than the row itself changing state, it
    /// leaves the separators and the screen margin alone, and it is the same
    /// shape whether the control is a row, a button or a tile.
    ///
    /// Still an inversion, not a grey fill: the refresh planner sees pure black
    /// and white in one small rectangle and picks the fast waveform, where a
    /// mid tone would need the slow one and take longer to appear than the tap
    /// it is acknowledging.
    ///
    /// The inset is capped at an eighth of the shorter side and the radius at a
    /// quarter of the inset shape, so that a control smaller than the inset
    /// itself, a checkbox say, is still plainly marked rather than reduced to a
    /// dot. A press nobody can see is the state this whole mechanism exists to
    /// avoid.
    pub fn invert_press(&mut self, rect: Rect, metrics: &DisplayMetrics) {
        let short = min(rect.width, rect.height);
        let inset = min(metrics.tenth_mm(PRESS_INSET_TENTH_MM), short / 8);
        let inner = Rect {
            x: rect.x.saturating_add(inset),
            y: rect.y.saturating_add(inset),
            width: rect.width.saturating_sub(inset * 2),
            height: rect.height.saturating_sub(inset * 2),
        };
        let radius = min(
            metrics.tenth_mm(PRESS_RADIUS_TENTH_MM),
            min(inner.width, inner.height) / 4,
        );
        self.invert_rounded(inner, radius);
    }

    /// Mixes `value` into one pixel by `coverage`, where 0 leaves the pixel
    /// untouched and 255 replaces it.
    ///
    /// Antialiased glyph edges are the reason this exists: a 300 pixel-per-inch
    /// panel resolves sixteen grey levels, so stair-stepped text is visibly
    /// worse than blended text at no extra refresh cost.
    pub fn blend(&mut self, x: i32, y: i32, value: u8, coverage: u8) {
        let Some(index) = self.index_of(x, y) else {
            return;
        };
        if let Some(pixel) = self.pixels.get_mut(index) {
            *pixel = mix(*pixel, value, coverage);
        }
        if let Some(chroma) = &mut self.chroma {
            if let Some(colour) = chroma.get_mut(index * 3..index * 3 + 3) {
                for channel in colour {
                    *channel = mix(*channel, value, coverage);
                }
            }
        }
    }

    /// [`Self::blend`] for a run of pixels on one row, clipped to `clip`.
    ///
    /// A glyph is rows of coverage, and clipping, indexing and choosing the
    /// plane once a row rather than once a pixel is most of what drawing a
    /// page of text costs.
    fn blend_row(&mut self, x: i32, y: i32, value: u8, coverage: &[u8], clip: Rect) {
        let width = i32::try_from(coverage.len()).unwrap_or(i32::MAX);
        let bounds = Rect {
            x: 0,
            y: 0,
            width: i32::try_from(self.width).unwrap_or(i32::MAX),
            height: i32::try_from(self.height).unwrap_or(i32::MAX),
        };
        let row = Rect {
            x,
            y,
            width,
            height: 1,
        };
        let Some(seen) = row
            .intersection(clip)
            .and_then(|seen| seen.intersection(bounds))
        else {
            return;
        };
        let (Ok(skip), Ok(count), Ok(left), Ok(top)) = (
            usize::try_from(seen.x - x),
            usize::try_from(seen.width),
            usize::try_from(seen.x),
            usize::try_from(y),
        ) else {
            return;
        };
        let start = top * self.width + left;
        let coverage = &coverage[skip..skip + count];
        if let Some(pixels) = self.pixels.get_mut(start..start + count) {
            // Every pixel is mixed, the untouched and the solid ones too: the
            // sum is the same for all of them, so the compiler can do sixteen
            // at once, which is cheaper than asking about each one.
            for (pixel, &ink) in pixels.iter_mut().zip(coverage) {
                *pixel = mix(*pixel, value, ink);
            }
        }
        if let Some(colours) = self
            .chroma
            .as_mut()
            .and_then(|chroma| chroma.get_mut(start * 3..(start + count) * 3))
        {
            for (colour, &ink) in colours.chunks_exact_mut(3).zip(coverage) {
                if ink != 0 {
                    for channel in colour {
                        *channel = mix(*channel, value, ink);
                    }
                }
            }
        }
    }

    /// [`Self::blend`] for a colour: mixes each channel by `coverage` and
    /// keeps the grey plane at the result's luminance.
    ///
    /// This is the only way colour gets into a frame, which is what lets the
    /// grey plane stay authoritative for everything that is not a picture.
    /// The colour plane comes into being on the first call.
    pub fn blend_colour(&mut self, x: i32, y: i32, colour: [u8; 3], coverage: u8) {
        let Some(index) = self.index_of(x, y) else {
            return;
        };
        if index >= self.pixels.len() {
            return;
        }
        let chroma = self.chroma_mut();
        let Some(target) = chroma.get_mut(index * 3..index * 3 + 3) else {
            return;
        };
        for (channel, ink) in target.iter_mut().zip(colour) {
            *channel = mix(*channel, ink, coverage);
        }
        let mixed = [target[0], target[1], target[2]];
        if let Some(pixel) = self.pixels.get_mut(index) {
            *pixel = luma(mixed);
        }
    }

    fn index_of(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || y < 0 {
            return None;
        }
        let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
            return None;
        };
        if x >= self.width {
            return None;
        }
        y.checked_mul(self.width).and_then(|row| row.checked_add(x))
    }

    pub fn stroke_rect(&mut self, rect: Rect, value: u8) {
        self.fill_rect(
            Rect {
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: 1,
            },
            value,
        );
        self.fill_rect(
            Rect {
                x: rect.x,
                y: rect.y.saturating_add(rect.height).saturating_sub(1),
                width: rect.width,
                height: 1,
            },
            value,
        );
        self.fill_rect(
            Rect {
                x: rect.x,
                y: rect.y,
                width: 1,
                height: rect.height,
            },
            value,
        );
        self.fill_rect(
            Rect {
                x: rect.x.saturating_add(rect.width).saturating_sub(1),
                y: rect.y,
                width: 1,
                height: rect.height,
            },
            value,
        );
    }
}

/// Mixes `ink` into `destination` by `coverage`, where 0 leaves it untouched
/// and 255 replaces it.
///
/// The step towards the ink is `distance * coverage / 255`, rounded towards
/// where it started. It is worked out in sixteen bits and without a division,
/// so a row of pixels fits the processor's vector registers; for every
/// product two bytes can make, `(n + 1 + ((n + 1) >> 8)) >> 8` is `n / 255`.
#[inline]
fn mix(destination: u8, ink: u8, coverage: u8) -> u8 {
    let next = u16::from(destination.abs_diff(ink)) * u16::from(coverage) + 1;
    let step = ((next + (next >> 8)) >> 8) as u8;
    if ink > destination {
        destination + step
    } else {
        destination - step
    }
}

#[cfg(test)]
mod pixel_tests {
    use super::{mix, rotate_landscape, LandscapeTurn, Surface};

    /// Every ink over every tone at every coverage there is.
    #[test]
    fn mixing_without_a_division_is_mixing() {
        for coverage in 0..=255_u8 {
            for destination in 0..=255_u8 {
                for ink in 0..=255_u8 {
                    let from = i32::from(destination);
                    let divided = from + (i32::from(ink) - from) * i32::from(coverage) / 255;
                    assert_eq!(
                        i32::from(mix(destination, ink, coverage)),
                        divided,
                        "{ink} over {destination} at {coverage}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_page_turned_a_block_at_a_time_puts_every_pixel_in_its_place() {
        for (width, height) in [(70, 45), (32, 64), (1, 33), (33, 1)] {
            for colour in [false, true] {
                let mut page = Surface::new(width, height);
                for (at, pixel) in page.pixels.iter_mut().enumerate() {
                    *pixel = at.wrapping_mul(131).to_le_bytes()[0];
                }
                page.chroma = colour.then(|| {
                    (0..width * height * 3)
                        .map(|at| at.wrapping_mul(29).to_le_bytes()[0])
                        .collect()
                });
                for turn in [LandscapeTurn::Clockwise, LandscapeTurn::CounterClockwise] {
                    let mut panel = Surface::new(height, width);
                    rotate_landscape(&page, &mut panel, turn);
                    for y in 0..height {
                        for x in 0..width {
                            let (across, down) = match turn {
                                LandscapeTurn::Clockwise => (height - 1 - y, x),
                                LandscapeTurn::CounterClockwise => (y, width - 1 - x),
                            };
                            let (from, to) = (y * width + x, down * height + across);
                            assert_eq!(panel.pixels[to], page.pixels[from]);
                            if let (Some(page), Some(panel)) = (&page.chroma, &panel.chroma) {
                                assert_eq!(panel[to * 3..to * 3 + 3], page[from * 3..from * 3 + 3]);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A rectangle as unsigned left, top, width and height, or `None` when any
/// side is negative and so cannot index a frame.
fn region_extent(region: Rect) -> Option<(usize, usize, usize, usize)> {
    Some((
        usize::try_from(region.x).ok()?,
        usize::try_from(region.y).ok()?,
        usize::try_from(region.width).ok()?,
        usize::try_from(region.height).ok()?,
    ))
}

/// How much repainting is permitted before the panel gets a cleaning refresh,
/// counted in whole panels' worth of changed pixels.
///
/// This used to count *updates*, which charged a one-character edit and a whole
/// page turn the same amount. Typing then bought a full-screen flash every
/// eighth keystroke: the panel went black and back several times while somebody
/// entered one address, which is the worst artefact E Ink has and it was being
/// spent on the cheapest possible change. Residue accumulates where pixels
/// flip, so that is what is counted now. A page turn repaints the panel and
/// still cleans on the eighth, exactly as before; a keystroke repaints a word
/// and a key, so hundreds fit in the same budget.
pub const PANEL_CLEAN_INTERVAL: u32 = 8;

/// The physical update strategy selected from a frame's changed pixels.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PanelWaveform {
    /// Fast, two-level feedback for changes containing only black and white.
    Du,
    /// Sixteen-level partial refresh for text and images containing grey.
    Gl16,
    /// Full sixteen-level refresh that clears accumulated residue.
    Gc16,
    /// Sixteen-level refresh of a region holding colour, written in colour.
    ///
    /// Chosen whenever the changed region has a pixel whose channels differ.
    /// The runtime writes that region's colour plane to the framebuffer and
    /// asks the controller to drive the colour filter; on a panel without one
    /// the runtime writes grey and this is a quality update. Partial unless
    /// it is also the cleaning refresh, when it covers the whole panel.
    Colour,
}

impl PanelWaveform {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Du => "DU",
            Self::Gl16 => "GL16",
            Self::Gc16 => "GC16",
            Self::Colour => "COLOUR",
        }
    }

    /// Whether the runtime should write the region's colour plane rather
    /// than its grey one.
    #[must_use]
    pub const fn writes_colour(self) -> bool {
        matches!(self, Self::Colour)
    }
}

/// One refresh the runtime will ask the panel controller to perform.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameTransition {
    pub region: Rect,
    pub waveform: PanelWaveform,
    pub full: bool,
    /// One-based number of the refresh in this session.
    pub refresh: u64,
    /// Pixels that will have been repainted since the last cleaning refresh,
    /// once this transition has been applied. Zero directly after a clean.
    pub dirty: u64,
}

/// Shared state machine for choosing Kobo panel transitions.
///
/// The device runtime and simulator both use this exact planner. Physics such
/// as visible residue remains a simulator approximation, but the changed
/// rectangle, waveform and cleaning cadence cannot drift from the device.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FramePlanner {
    width: usize,
    height: usize,
    previous: Vec<u8>,
    /// The colour plane of the last committed frame, kept only while a frame
    /// with colour has been shown; `None` means every previous pixel was
    /// the grey in `previous`.
    previous_chroma: Option<Vec<u8>>,
    dirty: u64,
    refreshes: u64,
    started: bool,
}

impl FramePlanner {
    #[must_use]
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            previous: vec![tone::INK; width.saturating_mul(height)],
            previous_chroma: None,
            dirty: 0,
            refreshes: 0,
            started: false,
        }
    }

    /// Plans the next update without changing planner state.
    ///
    /// Returning `None` means the surface is the wrong size or no pixel has
    /// changed. Call [`Self::commit`] only after the update succeeds.
    #[must_use]
    pub fn plan(&self, surface: &Surface) -> Option<FrameTransition> {
        if surface.width != self.width
            || surface.height != self.height
            || surface.pixels.len() != self.previous.len()
        {
            return None;
        }
        let whole = Rect {
            x: 0,
            y: 0,
            width: i32::try_from(self.width).ok()?,
            height: i32::try_from(self.height).ok()?,
        };
        // A cleaning refresh repaints the whole panel, and a whole panel with
        // a colour picture on it has to be repainted in colour or the picture
        // comes back grey.
        let clean = || {
            if surface.has_colour() {
                (whole, PanelWaveform::Colour, 0, true)
            } else {
                (whole, PanelWaveform::Gc16, 0, true)
            }
        };
        let (region, waveform, dirty, full) = if self.started {
            let (changed, flipped) = self.changed(surface)?;
            // The budget is checked before this update is added to it, so that
            // a full panel's worth of repainting still buys exactly
            // PANEL_CLEAN_INTERVAL updates before anything flashes, as it did
            // when updates rather than pixels were being counted.
            if self.dirty >= self.clean_after() {
                clean()
            } else if surface.region_has_colour(changed) {
                (
                    changed,
                    PanelWaveform::Colour,
                    self.dirty.saturating_add(flipped),
                    false,
                )
            } else if Self::has_grey(surface, changed) {
                (
                    changed,
                    PanelWaveform::Gl16,
                    self.dirty.saturating_add(flipped),
                    false,
                )
            } else {
                (
                    changed,
                    PanelWaveform::Du,
                    self.dirty.saturating_add(flipped),
                    false,
                )
            }
        } else {
            clean()
        };
        Some(FrameTransition {
            region,
            waveform,
            full,
            refresh: self.refreshes.saturating_add(1),
            dirty,
        })
    }

    /// Records a successfully applied transition.
    pub fn commit(&mut self, surface: &Surface, transition: FrameTransition) -> bool {
        if surface.width != self.width
            || surface.height != self.height
            || surface.pixels.len() != self.previous.len()
            || transition.refresh != self.refreshes.saturating_add(1)
        {
            return false;
        }
        self.previous.copy_from_slice(&surface.pixels);
        // Kept only while there is colour to remember: a frame that has gone
        // back to grey is fully described by `previous`, and holding a plane
        // for it would make every later comparison three times the work.
        self.previous_chroma = surface
            .has_colour()
            .then(|| surface.chroma.clone())
            .flatten();
        self.dirty = transition.dirty;
        self.refreshes = transition.refresh;
        self.started = true;
        true
    }

    #[must_use]
    pub const fn refreshes(&self) -> u64 {
        self.refreshes
    }

    #[must_use]
    /// Pixels repainted since the last cleaning refresh.
    pub const fn dirty(&self) -> u64 {
        self.dirty
    }

    /// The box enclosing every changed pixel, and how many actually changed.
    ///
    /// Both come out of one pass because the count is what the cleaning budget
    /// is spent from and the box is what the controller is asked to repaint.
    /// They are deliberately different quantities: one keystroke changes a word
    /// at the top and a key at the bottom, so the box between them is most of
    /// the panel while the pixels that moved are a rounding error. Charging the
    /// box would put typing back where it started.
    fn changed(&self, surface: &Surface) -> Option<(Rect, u64)> {
        let (mut left, mut right) = (usize::MAX, 0usize);
        let (mut top, mut bottom) = (usize::MAX, 0usize);
        let mut flipped = 0_u64;
        // A pixel has changed when its grey has, or when either frame holds
        // colour for it and the colour has. Two greys that match cannot hide
        // a colour change when neither side has a plane, which is the common
        // case and stays the single comparison it always was.
        let colour_differs = |index: usize| -> bool {
            if surface.chroma.is_none() && self.previous_chroma.is_none() {
                return false;
            }
            let current = surface.rgb_at(index);
            let previous = match &self.previous_chroma {
                Some(chroma) => chroma
                    .get(index * 3..index * 3 + 3)
                    .map(|c| [c[0], c[1], c[2]]),
                None => self.previous.get(index).map(|grey| [*grey; 3]),
            };
            current != previous
        };
        for (index, _) in surface
            .pixels
            .iter()
            .zip(self.previous.iter())
            .enumerate()
            .filter(|(index, (current, previous))| current != previous || colour_differs(*index))
        {
            let (x, y) = (index % self.width, index / self.width);
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
            flipped = flipped.saturating_add(1);
        }
        (left <= right).then(|| {
            (
                Rect {
                    x: i32::try_from(left).unwrap_or(i32::MAX),
                    y: i32::try_from(top).unwrap_or(i32::MAX),
                    width: i32::try_from(right - left + 1).unwrap_or(i32::MAX),
                    height: i32::try_from(bottom - top + 1).unwrap_or(i32::MAX),
                },
                flipped,
            )
        })
    }

    /// Changed pixels that may accumulate before the panel is cleaned.
    fn clean_after(&self) -> u64 {
        (self.width as u64)
            .saturating_mul(self.height as u64)
            .saturating_mul(u64::from(PANEL_CLEAN_INTERVAL))
    }

    fn has_grey(surface: &Surface, region: Rect) -> bool {
        let Ok(left) = usize::try_from(region.x) else {
            return false;
        };
        let Ok(top) = usize::try_from(region.y) else {
            return false;
        };
        let Ok(width) = usize::try_from(region.width) else {
            return false;
        };
        let Ok(height) = usize::try_from(region.height) else {
            return false;
        };
        (top..top.saturating_add(height)).any(|y| {
            let start = y.saturating_mul(surface.width).saturating_add(left);
            let end = start.saturating_add(width);
            surface
                .pixels
                .get(start..end)
                .unwrap_or(&[])
                .iter()
                .any(|tone| *tone != tone::INK && *tone != tone::PAPER)
        })
    }
}

/// How the bytes of a picture are laid out.
///
/// Grey is what every application has always sent and what every panel can
/// show. Colour is three bytes per pixel, red then green then blue, and is
/// only worth sending when the runtime has said the panel can show it; on any
/// other panel it is drawn as its luminance, which costs three times the
/// transfer for the same picture.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PictureFormat {
    /// One byte per pixel.
    Grey,
    /// Three bytes per pixel, red, green, blue.
    Rgb,
}

impl PictureFormat {
    #[must_use]
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Grey => 1,
            Self::Rgb => 3,
        }
    }

    /// The byte count of a `width` by `height` picture in this format, or
    /// `None` when it does not fit in memory arithmetic.
    #[must_use]
    pub fn byte_len(self, width: u32, height: u32) -> Option<usize> {
        usize::try_from(width)
            .ok()?
            .checked_mul(usize::try_from(height).ok()?)?
            .checked_mul(self.bytes_per_pixel())
    }
}

/// Eight-bit grey pixels, row major, `width * height` of them, and the same
/// pixels in colour when the picture arrived that way.
///
/// `grey` is always present so that nothing drawing a picture has to know
/// about colour; `colour` holds three bytes per pixel in the same order and is
/// what a colour panel draws instead.
#[derive(Clone, Copy, Debug)]
pub struct PicturePixels<'a> {
    pub width: u32,
    pub height: u32,
    pub grey: &'a [u8],
    pub colour: Option<&'a [u8]>,
}

/// Where the renderer finds the pictures an application handed over.
///
/// Pictures are looked up at paint time rather than travelling with the
/// screen, so a source that has lost one (evicted, never delivered, or
/// refused) is a normal condition and answers `None`. Nothing is drawn in that
/// case, which is why a tile keeps its glyph as well as its picture.
pub trait Pictures {
    fn get(&self, handle: PictureHandle) -> Option<PicturePixels<'_>>;

    /// Checks availability without marking the picture recently drawn.
    fn contains(&self, handle: PictureHandle) -> bool {
        self.get(handle).is_some()
    }
}

/// A source holding nothing, for the many callers that draw no pictures.
impl Pictures for () {
    fn get(&self, _handle: PictureHandle) -> Option<PicturePixels<'_>> {
        None
    }
}

impl Screen {
    /// Validates layout, text coverage, limits, and touch targets without
    /// assuming that asynchronous pictures have arrived yet.
    ///
    /// Measured with the back chrome the runtime gives every application other
    /// than the home screen, because that is the smaller content area and the
    /// one that decides what is cut off. Validating without it reported a
    /// clean screen for content the panel would go on to clip.
    #[must_use]
    pub fn validate(&self, metrics: &DisplayMetrics) -> Vec<LayoutIssue> {
        self.diagnostics(metrics, &Chrome::with_back(true)).issues
    }

    /// Produces layout and diagnostics from one consistent set of metrics.
    #[must_use]
    pub fn diagnostics(&self, metrics: &DisplayMetrics, chrome: &Chrome) -> LayoutDiagnostics {
        diagnose_screen(self, metrics, chrome, None)
    }

    /// Also reports picture handles absent from the runtime cache.
    #[must_use]
    pub fn diagnostics_with_pictures(
        &self,
        metrics: &DisplayMetrics,
        chrome: &Chrome,
        pictures: &dyn Pictures,
    ) -> LayoutDiagnostics {
        diagnose_screen(self, metrics, chrome, Some(pictures))
    }
}

fn diagnose_screen(
    screen: &Screen,
    metrics: &DisplayMetrics,
    chrome: &Chrome,
    pictures: Option<&dyn Pictures>,
) -> LayoutDiagnostics {
    let _environment = environment::TextEnvironment::enter(screen, metrics);
    // In the type the screen was measured in, as layout and painting are. A
    // screen from an application built against Folio checked against the
    // current edition's sizes would be reported as overflowing type it was
    // never drawn in.
    with_typography(screen.typography, || {
        with_reading_font(screen.reading_font, || {
            diagnose_screen_with_selected_font(screen, metrics, chrome, pictures)
        })
    })
}

fn diagnose_screen_with_selected_font(
    screen: &Screen,
    metrics: &DisplayMetrics,
    chrome: &Chrome,
    pictures: Option<&dyn Pictures>,
) -> LayoutDiagnostics {
    let layout = screen.layout_with_selected_font(metrics, chrome);
    in_room(layout.room_given_up, || {
        diagnose_layout(screen, layout, metrics, chrome, pictures)
    })
}

fn diagnose_layout(
    screen: &Screen,
    layout: Layout,
    metrics: &DisplayMetrics,
    chrome: &Chrome,
    pictures: Option<&dyn Pictures>,
) -> LayoutDiagnostics {
    let mut issues = Vec::new();
    let mut nodes = Vec::new();
    collect_nodes(&screen.nodes, 0, &mut nodes, &mut issues);

    let mut identifiers = Vec::new();
    if let Some(top) = &screen.top_bar {
        check_identifier(top.id, &mut identifiers, &mut issues);
        check_text_coverage(top.id, &top.title, Face::Text, &mut issues);
        for action in &top.actions {
            check_text_coverage(top.id, &action.label, Face::Text, &mut issues);
        }
    }
    if let Some(nav) = &screen.nav_bar {
        check_identifier(nav.id, &mut identifiers, &mut issues);
        if nav.destinations.len() > nav.visible(metrics).len() {
            issues.push(limit_issue(
                nav.id,
                "navigation destinations",
                nav.destinations.len(),
                nav.visible(metrics).len(),
            ));
        }
        if nav.style == BarStyle::Navigation && nav.selected.is_none() {
            issues.push(LayoutIssue {
                severity: DiagnosticSeverity::Warning,
                node: Some(nav.id),
                kind: LayoutIssueKind::NavBarWithoutSelection,
                rect: None,
            });
        }
        for destination in &nav.destinations {
            check_text_coverage(nav.id, &destination.label, Face::Text, &mut issues);
        }
    }
    if let Some(bottom) = &screen.bottom_action {
        check_identifier(bottom.id, &mut identifiers, &mut issues);
        check_text_coverage(bottom.id, &bottom.action.label, Face::Text, &mut issues);
        if let Some(beside) = &bottom.beside {
            check_text_coverage(bottom.id, &beside.label, Face::Text, &mut issues);
        }
    }
    for node in &nodes {
        check_identifier(node.id(), &mut identifiers, &mut issues);
        validate_node(node, metrics, layout.prose_face, pictures, &mut issues);
    }

    validate_content_bounds(&nodes, &layout, metrics, &mut issues);
    validate_layout_nodes(&layout, metrics, chrome, &mut issues);
    validate_composition(screen, &nodes, &layout, &mut issues);
    // A reading screen's words are a book's, and a letter no installed face
    // carries is the author's choice, not the application's mistake. It is
    // drawn as the empty box every reader draws for one, so it is worth
    // knowing about and not worth failing a check over: failing it made the
    // Etymology page of Moby-Dick a defect in every application that reads.
    if screen.reading {
        for issue in &mut issues {
            if matches!(issue.kind, LayoutIssueKind::UnsupportedCharacter { .. }) {
                issue.severity = DiagnosticSeverity::Warning;
            }
        }
    }
    LayoutDiagnostics { layout, issues }
}

/// The rules that are about the shape of a screen rather than its arithmetic.
///
/// These are the ones that used to live in a design review nobody re-read. A
/// diagnostic is a poorer teacher than a reviewer but it is present at the
/// moment the mistake is made, which the reviewer is not.
fn validate_composition(
    screen: &Screen,
    nodes: &[&Node],
    layout: &Layout,
    issues: &mut Vec<LayoutIssue>,
) {
    let mut primaries = Vec::new();
    for node in nodes {
        match node {
            Node::Button {
                id,
                emphasis: Emphasis::Primary | Emphasis::CompactPrimary,
                state: ControlState::Enabled,
                ..
            } => primaries.push(*id),
            Node::Activity {
                id,
                progress: None,
                transferred: Some((_, Some(_))),
                ..
            } => issues.push(LayoutIssue {
                severity: DiagnosticSeverity::Warning,
                node: Some(*id),
                kind: LayoutIssueKind::IndeterminateWithKnownTotal,
                rect: None,
            }),
            _ => {}
        }
        if let Some((id, label)) = stateful_label(node) {
            if state_written_into(label) {
                issues.push(LayoutIssue {
                    severity: DiagnosticSeverity::Warning,
                    node: Some(id),
                    kind: LayoutIssueKind::StateInLabel,
                    rect: None,
                });
            }
        }
    }
    if primaries.len() > 1 {
        for id in primaries.iter().skip(1) {
            issues.push(LayoutIssue {
                severity: DiagnosticSeverity::Warning,
                node: Some(*id),
                kind: LayoutIssueKind::MultiplePrimaryActions,
                rect: None,
            });
        }
    }

    // The runtime's own Back is not in the node list, so it is counted here
    // rather than found: a screen that lends Back and then draws its own way
    // out has two, whatever the nodes say.
    let mut backs = usize::from(screen.owns_back);
    for node in nodes {
        if let Some(label) = going_back(node) {
            let _ = label;
            backs += 1;
        }
    }
    if backs > 1 {
        issues.push(LayoutIssue {
            severity: DiagnosticSeverity::Warning,
            node: None,
            kind: LayoutIssueKind::AmbiguousBack,
            rect: None,
        });
    }

    if let Some(id) = orphaned_section(layout, nodes) {
        issues.push(LayoutIssue {
            severity: DiagnosticSeverity::Warning,
            node: Some(id),
            kind: LayoutIssueKind::OrphanedSection,
            rect: None,
        });
    }

    let used = tones_used(layout);
    if used > MAX_TONES_PER_SCREEN {
        issues.push(LayoutIssue {
            severity: DiagnosticSeverity::Warning,
            node: None,
            kind: LayoutIssueKind::ToneBudget { used },
            rect: None,
        });
    }
}

/// A label belonging to a node that has somewhere better to put its state.
fn stateful_label(node: &Node) -> Option<(NodeId, &str)> {
    match node {
        Node::TileGrid { id, tiles, .. } => tiles
            .iter()
            .find(|tile| state_written_into(&tile.label))
            .map(|tile| (*id, tile.label.as_str())),
        Node::Rows { id, rows, .. } => rows
            .iter()
            .find(|row| state_written_into(&row.title))
            .map(|row| (*id, row.title.as_str())),
        _ => None,
    }
}

/// Whether a label ends in a parenthesised or bracketed word.
///
/// Deliberately a heuristic and deliberately narrow: it fires on `(kept)` and
/// `[done]` at the end of a label, which is how every instance of this in this
/// workspace was actually written, and not on a title that merely contains a
/// parenthesis.
fn state_written_into(label: &str) -> bool {
    let trimmed = label.trim_end();
    let Some(rest) = trimmed
        .strip_suffix(')')
        .or_else(|| trimmed.strip_suffix(']'))
    else {
        return false;
    };
    let Some(open) = rest.rfind(['(', '[']) else {
        return false;
    };
    // Only the last word, and only when there is a real title in front of it,
    // so "(1996)" standing alone is not a state and "Moby-Dick (annotated
    // edition)" is not either.
    let inside = &rest[open + 1..];
    !inside.is_empty() && inside.chars().all(char::is_alphabetic) && !rest[..open].trim().is_empty()
}

/// A control whose words mean "go back".
fn going_back(node: &Node) -> Option<&str> {
    let label = match node {
        Node::Button { label, .. } => label.as_str(),
        _ => return None,
    };
    let lowered = label.to_lowercase();
    (lowered.starts_with("back") || lowered.starts_with("return to")).then_some(label)
}

/// A section header drawn with nothing of its own below it.
fn orphaned_section(layout: &Layout, screen: &[&Node]) -> Option<NodeId> {
    // A header that carries its own value, such as "Cobalt 0.3.34" closing
    // a page, is a whole statement and needs nothing under it.
    let complete = |id: NodeId| {
        screen.iter().any(|node| {
            matches!(node, Node::Section { id: own, value: Some(value), .. }
                if *own == id && !value.is_empty())
        })
    };
    let mut nodes = layout.nodes.iter().peekable();
    while let Some(node) = nodes.next() {
        if !matches!(node.kind, LayoutKind::Section) || complete(node.id) {
            continue;
        }
        match nodes.peek() {
            // Nothing after it at all, or another section immediately after
            // it: either way the header is standing on its own.
            None => return Some(node.id),
            Some(next) if matches!(next.kind, LayoutKind::Section) => return Some(node.id),
            _ => {}
        }
    }
    None
}

/// How many of the five inks this screen actually puts on the panel.
fn tones_used(layout: &Layout) -> usize {
    let mut inverted = false;
    let mut muted = false;
    let mut surface = false;
    let mut hairline = false;
    let mut ink = false;
    for node in &layout.nodes {
        match node.kind {
            LayoutKind::Divider
            | LayoutKind::RowRule
            | LayoutKind::TabRule
            | LayoutKind::Section => {
                hairline = true;
            }
            LayoutKind::Secondary
            | LayoutKind::TileSubtitle
            | LayoutKind::CoverByline
            | LayoutKind::RowSummary
            | LayoutKind::TableHeaderCell
            | LayoutKind::FactLabel
            | LayoutKind::PagePosition
            | LayoutKind::ActivityBytes
            | LayoutKind::ActivityFailure
            | LayoutKind::FieldNote(false) => muted = true,
            LayoutKind::Card | LayoutKind::Overlay | LayoutKind::SelectionBar => surface = true,
            LayoutKind::Toggle(..) => {}
            LayoutKind::Banner(BannerLevel::Attention)
            | LayoutKind::NavDestinationSelected(..)
            | LayoutKind::Chip(_, true)
            | LayoutKind::Button(
                _,
                ControlState::Enabled,
                Emphasis::Primary | Emphasis::CompactPrimary,
            ) => inverted = true,
            // Spacers and the scrim draw nothing at all, so they spend no ink.
            // Nor does a tile's own cell: its mark, name and outline are
            // counted as what they are. Counted as a surface, every launcher
            // page past the first was warned of a fifth ink it never drew.
            LayoutKind::Spacer
            | LayoutKind::Scrim { .. }
            | LayoutKind::Band
            | LayoutKind::Tile(..) => {}
            _ => ink = true,
        }
    }
    usize::from(inverted)
        + usize::from(muted)
        + usize::from(surface)
        + usize::from(hairline)
        + usize::from(ink)
}

fn collect_nodes<'a>(
    nodes: &'a [Node],
    depth: usize,
    collected: &mut Vec<&'a Node>,
    issues: &mut Vec<LayoutIssue>,
) {
    if depth > MAX_LAYOUT_DEPTH {
        if let Some(node) = nodes.first() {
            issues.push(limit_issue(
                node.id(),
                "layout depth",
                depth,
                MAX_LAYOUT_DEPTH,
            ));
        }
        return;
    }
    for node in nodes {
        collected.push(node);
        match node {
            Node::Card { children, .. } => {
                collect_nodes(children, depth + 1, collected, issues);
            }
            // A slot's contents are a node like any other and must be checked
            // like one. Walking only cards would let an undrawable glyph or a
            // missing picture ride into a band unexamined.
            Node::Band { id, slots, .. } => {
                // Slots past the cap are not drawn, so a fourth button was
                // lost without a word. Said here so a check catches it.
                if slots.len() > MAX_BAND_SLOTS {
                    issues.push(limit_issue(*id, "band slots", slots.len(), MAX_BAND_SLOTS));
                }
                for slot in slots.iter().take(MAX_BAND_SLOTS) {
                    collect_nodes(&slot.nodes, depth + 1, collected, issues);
                }
            }
            _ => {}
        }
    }
}

fn check_identifier(id: NodeId, identifiers: &mut Vec<NodeId>, issues: &mut Vec<LayoutIssue>) {
    if identifiers.contains(&id) {
        issues.push(LayoutIssue {
            severity: DiagnosticSeverity::Error,
            node: Some(id),
            kind: LayoutIssueKind::DuplicateNodeId,
            rect: None,
        });
    } else {
        identifiers.push(id);
    }
}

fn limit_issue(
    node: NodeId,
    collection: &'static str,
    provided: usize,
    visible: usize,
) -> LayoutIssue {
    LayoutIssue {
        severity: DiagnosticSeverity::Warning,
        node: Some(node),
        kind: LayoutIssueKind::CollectionTruncated {
            collection,
            provided,
            visible,
        },
        rect: None,
    }
}

fn validate_node(
    node: &Node,
    metrics: &DisplayMetrics,
    prose_face: Face,
    pictures: Option<&dyn Pictures>,
    issues: &mut Vec<LayoutIssue>,
) {
    let id = node.id();
    match node {
        Node::Text { text, .. } | Node::RichText { text, .. } | Node::Quote { text, .. } => {
            check_text_coverage(id, text, prose_face, issues);
        }
        Node::Heading { text, .. } | Node::Secondary { text, .. } => {
            check_text_coverage(id, text, Face::Text, issues);
        }
        Node::Banner { text, action, .. } => {
            check_text_coverage(id, text, Face::Text, issues);
            if let Some(action) = action {
                check_text_coverage(id, &action.label, Face::Text, issues);
            }
        }
        Node::Section {
            title, value, link, ..
        } => {
            check_text_coverage(id, title, Face::Text, issues);
            if let Some(value) = value {
                check_text_coverage(id, value, Face::Text, issues);
            }
            if let Some(link) = link {
                check_text_coverage(id, &link.label, Face::Text, issues);
            }
        }
        Node::Button { label, .. } => check_text_coverage(id, label, Face::Text, issues),
        Node::Field {
            value,
            placeholder,
            label,
            hint,
            error,
            kind,
            ..
        } => {
            // A secret is drawn as dots, so what it holds never has to be
            // drawable, and is never named in a report either.
            if *kind != FieldKind::Secret {
                check_text_coverage(id, value, Face::Text, issues);
            }
            check_text_coverage(id, placeholder, Face::Text, issues);
            for text in [label, hint, error].into_iter().flatten() {
                check_text_coverage(id, text, Face::Text, issues);
            }
        }
        Node::Chips { chips, .. } => {
            if chips.len() > MAX_CHIPS {
                issues.push(limit_issue(id, "chips", chips.len(), MAX_CHIPS));
            }
            for chip in chips.iter().take(MAX_CHIPS) {
                check_text_coverage(id, &chip.label, Face::Text, issues);
            }
        }
        Node::Tabs { tabs, .. } => {
            if tabs.len() > MAX_TABS {
                issues.push(limit_issue(id, "tabs", tabs.len(), MAX_TABS));
            }
            for tab in tabs.iter().take(MAX_TABS) {
                check_text_coverage(id, &tab.label, Face::Text, issues);
            }
        }
        Node::Splash { title, summary, .. } => {
            check_text_coverage(id, title, Face::Text, issues);
            check_text_coverage(id, summary, Face::Text, issues);
        }
        Node::Facts { entries, .. } => {
            if entries.len() > MAX_FACTS {
                issues.push(limit_issue(id, "facts", entries.len(), MAX_FACTS));
            }
            for (label, value) in entries.iter().take(MAX_FACTS) {
                check_text_coverage(id, label, Face::Text, issues);
                check_text_coverage(id, value, Face::Text, issues);
            }
        }
        Node::Card { .. }
        | Node::Band { .. }
        | Node::Divider { .. }
        | Node::Spacer { .. }
        | Node::Flex { .. }
        | Node::Progress { .. }
        | Node::Skeleton { .. } => {}
        Node::PageRail { .. } => {}
        Node::PagedList { items, .. } => {
            for item in items {
                check_text_coverage(id, item, Face::Text, issues);
            }
        }
        Node::PencilBoard { board, .. } => {
            if !board.is_valid() {
                issues.push(LayoutIssue {
                    severity: DiagnosticSeverity::Error,
                    node: Some(id),
                    kind: LayoutIssueKind::InvalidBoard,
                    rect: None,
                });
            }
        }
        Node::Board { surface, .. } => {
            if !surface.is_valid() {
                issues.push(LayoutIssue {
                    severity: DiagnosticSeverity::Error,
                    node: Some(id),
                    kind: LayoutIssueKind::InvalidBoard,
                    rect: None,
                });
            }
        }
        Node::Grid { cells, .. } => {
            if cells.len() > MAX_CELLS {
                issues.push(limit_issue(id, "grid cells", cells.len(), MAX_CELLS));
            }
            for cell in cells {
                check_text_coverage(id, &cell.label, Face::Text, issues);
            }
        }
        Node::Table { rows, .. } => {
            if rows.len() > MAX_TABLE_ROWS {
                issues.push(limit_issue(id, "table rows", rows.len(), MAX_TABLE_ROWS));
            }
            for row in rows.iter().take(MAX_TABLE_ROWS) {
                if row.cells.len() > MAX_TABLE_COLUMNS {
                    issues.push(limit_issue(
                        id,
                        "table columns",
                        row.cells.len(),
                        MAX_TABLE_COLUMNS,
                    ));
                }
                for cell in row.cells.iter().take(MAX_TABLE_COLUMNS) {
                    check_text_coverage(id, cell, Face::Text, issues);
                }
            }
        }
        Node::Rows { rows, .. } => {
            if rows.len() > MAX_ROWS {
                issues.push(limit_issue(id, "rows", rows.len(), MAX_ROWS));
            }
            for row in rows {
                check_text_coverage(id, &row.title, prose_face, issues);
                check_text_coverage(id, &row.summary, Face::Text, issues);
                if let Some(button) = &row.button {
                    check_text_coverage(id, &button.label, Face::Text, issues);
                }
            }
        }
        Node::Toggle { label, summary, .. } => {
            check_text_coverage(id, label, Face::Text, issues);
            check_text_coverage(id, summary, Face::Text, issues);
        }
        Node::SelectionBar { actions, .. } => {
            if actions.len() > MAX_SELECTION_ACTIONS {
                issues.push(limit_issue(
                    id,
                    "selection actions",
                    actions.len(),
                    MAX_SELECTION_ACTIONS,
                ));
            }
            for action in actions.iter().take(MAX_SELECTION_ACTIONS) {
                check_text_coverage(id, &action.label, Face::Text, issues);
            }
        }
        Node::Options {
            prompt, options, ..
        } => {
            check_text_coverage(id, prompt, Face::Text, issues);
            if options.is_empty() {
                issues.push(LayoutIssue {
                    severity: DiagnosticSeverity::Error,
                    node: Some(id),
                    kind: LayoutIssueKind::EmptyChoice,
                    rect: None,
                });
            }
            if options.len() > MAX_OPTIONS {
                issues.push(limit_issue(id, "options", options.len(), MAX_OPTIONS));
            }
            for option in options.iter().take(MAX_OPTIONS) {
                check_text_coverage(id, &option.label, Face::Text, issues);
                check_text_coverage(id, &option.summary, Face::Text, issues);
            }
        }
        Node::Code {
            payload, caption, ..
        } => {
            check_text_coverage(id, caption, Face::Text, issues);
            // A code that cannot be drawn is an empty square where the reader
            // was told to point a phone, so it is an error, not a warning.
            // Judged by length rather than by encoding it, so an application
            // checking its own screens never links the encoder: every payload
            // within the limit fits version 10 even in byte mode.
            if payload.is_empty() || payload.len() > MAX_CODE_BYTES {
                issues.push(LayoutIssue {
                    severity: DiagnosticSeverity::Error,
                    node: Some(id),
                    kind: LayoutIssueKind::CodeUnreadable,
                    rect: None,
                });
            }
        }
        Node::Steps { total, labels, .. } => {
            if usize::from(*total) > MAX_STEPS {
                issues.push(limit_issue(id, "steps", usize::from(*total), MAX_STEPS));
            }
            for label in labels.iter().take(MAX_STEPS) {
                check_text_coverage(id, label, Face::Text, issues);
            }
        }
        Node::TileGrid { tiles, .. } => {
            for tile in tiles {
                check_text_coverage(id, &tile.label, Face::Text, issues);
                check_text_coverage(id, &tile.subtitle, Face::Text, issues);
                check_text_coverage(id, &tile.value, Face::Text, issues);
                if let (Some(pictures), Some(picture)) = (pictures, tile.picture) {
                    check_picture(id, picture.handle, picture.source, pictures, issues);
                }
            }
        }
        Node::Stepper { label, .. } => {
            check_text_coverage(id, label, Face::Text, issues);
        }
        Node::Choice {
            prompt,
            options,
            freeform,
            ..
        } => {
            check_text_coverage(id, prompt, Face::Text, issues);
            if options.is_empty() && freeform.is_none() {
                issues.push(LayoutIssue {
                    severity: DiagnosticSeverity::Error,
                    node: Some(id),
                    kind: LayoutIssueKind::EmptyChoice,
                    rect: None,
                });
            }
            if options.len() > MAX_CHOICE_OPTIONS {
                issues.push(limit_issue(
                    id,
                    "choice options",
                    options.len(),
                    MAX_CHOICE_OPTIONS,
                ));
            }
            for option in options {
                check_text_coverage(id, &option.label, Face::Text, issues);
            }
            if let Some(freeform) = freeform {
                check_text_coverage(id, &freeform.placeholder, Face::Text, issues);
            }
        }
        Node::Picture { handle, source, .. } => match pictures {
            Some(pictures) => check_picture(id, *handle, *source, pictures, issues),
            None if source.0 == 0 || source.1 == 0 => issues.push(LayoutIssue {
                severity: DiagnosticSeverity::Error,
                node: Some(id),
                kind: LayoutIssueKind::InvalidPictureSource,
                rect: None,
            }),
            None => {}
        },
        Node::Activity {
            label,
            cancel,
            failure,
            ..
        } => {
            check_text_coverage(id, label, Face::Text, issues);
            if let Some(cancel) = cancel {
                check_text_coverage(id, &cancel.label, Face::Text, issues);
            }
            if let Some(failure) = failure {
                check_text_coverage(id, &failure.reason, Face::Text, issues);
            }
        }
        Node::Terminal { rows, .. } => {
            if rows.len() > MAX_TERMINAL_ROWS {
                issues.push(limit_issue(
                    id,
                    "terminal rows",
                    rows.len(),
                    MAX_TERMINAL_ROWS,
                ));
            }
            for row in rows {
                // Box, block and braille characters are drawn as shapes,
                // not set from the face, so the face lacking them is no fault.
                let lettered: String = row
                    .chars()
                    .filter(|character| !terminal_cells::is_shape(*character))
                    .collect();
                check_text_coverage(id, &lettered, Face::Mono, issues);
                let columns = UnicodeWidthStr::width(row.as_str());
                if columns > MAX_TERMINAL_COLUMNS {
                    issues.push(limit_issue(
                        id,
                        "terminal columns",
                        columns,
                        MAX_TERMINAL_COLUMNS,
                    ));
                    break;
                }
            }
        }
    }

    // Keep this parameter part of the validation contract: very narrow panels
    // can expose limit failures even if the current supported one does not.
    let _ = metrics;
}

fn check_picture(
    id: NodeId,
    handle: PictureHandle,
    source: (u32, u32),
    pictures: &dyn Pictures,
    issues: &mut Vec<LayoutIssue>,
) {
    if source.0 == 0 || source.1 == 0 {
        issues.push(LayoutIssue {
            severity: DiagnosticSeverity::Error,
            node: Some(id),
            kind: LayoutIssueKind::InvalidPictureSource,
            rect: None,
        });
    } else if !pictures.contains(handle) {
        issues.push(LayoutIssue {
            severity: DiagnosticSeverity::Warning,
            node: Some(id),
            kind: LayoutIssueKind::MissingPicture(handle),
            rect: None,
        });
    }
}

fn check_text_coverage(id: NodeId, text: &str, face: Face, issues: &mut Vec<LayoutIssue>) {
    if let Some(character) = undrawable_in(text, face) {
        issues.push(LayoutIssue {
            severity: DiagnosticSeverity::Error,
            node: Some(id),
            kind: LayoutIssueKind::UnsupportedCharacter { character, face },
            rect: None,
        });
    }
}

fn validate_content_bounds(
    nodes: &[&Node],
    layout: &Layout,
    metrics: &DisplayMetrics,
    issues: &mut Vec<LayoutIssue>,
) {
    let mut hidden = Vec::new();
    let mut clipped = Vec::new();
    let panel = Rect {
        x: 0,
        y: 0,
        width: metrics.width,
        height: metrics.height,
    };
    for node in nodes {
        let id = node.id();
        // A picture that is the page is outside the content box on purpose,
        // so it answers to the panel instead. Off the panel is still off the
        // panel, which is the thing this check exists to catch.
        let pinned = layout.address_bar == Some(id);
        let allowed = if pinned || matches!(node, Node::Picture { bleed: true, .. }) {
            panel
        } else {
            layout.content
        };
        let laid_out = layout
            .nodes
            .iter()
            .filter(|laid_out| laid_out.id == id)
            .collect::<Vec<_>>();
        let rects = laid_out
            .iter()
            .map(|laid_out| laid_out.rect)
            .collect::<Vec<_>>();
        let offscreen_interactive = laid_out.iter().find(|laid_out| {
            is_enabled_interactive(laid_out.kind)
                && !rect_is_inside(laid_out.rect, if pinned { panel } else { layout.content })
        });
        let expected_interactions = node_enabled_interaction_count(node);
        let visible_interactions = laid_out
            .iter()
            .filter(|laid_out| is_enabled_interactive(laid_out.kind))
            .count();
        // A flex draws nothing by design: it moves the cursor and leaves. So
        // does an empty list. Neither is content that layout hid.
        let expects_rect = !matches!(node, Node::Rows { rows, .. } if rows.is_empty())
            && !matches!(node, Node::Grid { cells, .. } if cells.is_empty())
            && !matches!(node, Node::Terminal { rows, .. } if rows.is_empty())
            && !matches!(node, Node::Flex { .. });
        let completely_hidden = expects_rect
            && (rects.is_empty()
                || rects.iter().all(|rect| {
                    rect.intersection(if pinned { panel } else { layout.content })
                        .is_none()
                }));
        if completely_hidden {
            hidden.push(id);
            if expected_interactions > 0 {
                issues.push(LayoutIssue {
                    severity: DiagnosticSeverity::Error,
                    node: Some(id),
                    kind: LayoutIssueKind::InteractiveOffscreen,
                    rect: None,
                });
            }
        } else if rects.iter().any(|rect| !rect_is_inside(*rect, allowed)) && !clipped.contains(&id)
        {
            clipped.push(id);
            let rect = rects
                .iter()
                .copied()
                .find(|rect| !rect_is_inside(*rect, allowed));
            issues.push(LayoutIssue {
                severity: DiagnosticSeverity::Error,
                node: Some(id),
                kind: LayoutIssueKind::Clipped,
                rect,
            });
        }
        if !completely_hidden {
            if let Node::Text { text, .. } = node {
                if let Some(text_layout) = laid_out
                    .iter()
                    .find(|laid_out| laid_out.kind == LayoutKind::Text)
                {
                    let required = wrap_ranges(
                        text,
                        text_layout.rect.width,
                        FontSize::Body,
                        layout.prose_face,
                    )
                    .len();
                    if required > text_layout.text_lines.len() {
                        issues.push(LayoutIssue {
                            severity: DiagnosticSeverity::Error,
                            node: Some(id),
                            kind: LayoutIssueKind::TextOverflow,
                            rect: Some(text_layout.rect),
                        });
                    }
                }
            } else if let Node::RichText {
                text,
                presentation,
                spans,
                formulae,
                ..
            } = node
            {
                if let Some(text_layout) = laid_out.iter().find(|laid_out| {
                    matches!(laid_out.kind, LayoutKind::RichText(_))
                        && laid_out.text_lines.is_empty()
                }) {
                    let (line_height, before, after, indent) =
                        rich_text_spacing(*presentation, layout.prose_face);
                    let (ranges, initial) = rich_text_lines(
                        text,
                        spans,
                        formulae,
                        *presentation,
                        text_layout.rect.width,
                        layout.prose_face,
                        line_height,
                        indent,
                    );
                    let required = ranges.len().max(initial.map_or(0, |initial| initial.lines));
                    let rendered = usize::try_from(
                        text_layout
                            .rect
                            .height
                            .saturating_sub(before)
                            .saturating_sub(after)
                            / line_height.max(1),
                    )
                    .unwrap_or(0);
                    if required > rendered {
                        issues.push(LayoutIssue {
                            severity: DiagnosticSeverity::Error,
                            node: Some(id),
                            kind: LayoutIssueKind::TextOverflow,
                            rect: Some(text_layout.rect),
                        });
                    }
                }
            }
        }
        if let Some(offscreen) = offscreen_interactive {
            issues.push(LayoutIssue {
                severity: DiagnosticSeverity::Error,
                node: Some(id),
                kind: LayoutIssueKind::InteractiveOffscreen,
                rect: Some(offscreen.rect),
            });
        } else if !completely_hidden && visible_interactions < expected_interactions {
            issues.push(LayoutIssue {
                severity: DiagnosticSeverity::Error,
                node: Some(id),
                kind: LayoutIssueKind::InteractiveOffscreen,
                rect: None,
            });
        }
    }
    if let Some(first) = hidden.first().copied() {
        issues.push(LayoutIssue {
            severity: DiagnosticSeverity::Error,
            node: Some(first),
            kind: LayoutIssueKind::ContentOverflow {
                hidden_nodes: hidden.len(),
            },
            rect: None,
        });
    }
    if layout.nodes.len() >= MAX_LAYOUT_NODES {
        issues.push(limit_issue(
            NodeId(0),
            "layout nodes",
            layout.nodes.len(),
            MAX_LAYOUT_NODES,
        ));
    }
    let _ = metrics;
}

fn node_has_enabled_interaction(node: &Node) -> bool {
    match node {
        Node::Card { children, .. } => children.iter().any(node_has_enabled_interaction),
        Node::Band { slots, .. } => slots
            .iter()
            .flat_map(|slot| &slot.nodes)
            .any(node_has_enabled_interaction),
        _ => node_enabled_interaction_count(node) > 0,
    }
}

fn node_enabled_interaction_count(node: &Node) -> usize {
    match node {
        Node::Text { links, .. } | Node::RichText { links, .. } => links.len(),
        Node::Section { link, .. } => usize::from(link.is_some()),
        Node::Quote { fold, .. } => usize::from(fold.is_some()),
        Node::Button { state, .. } => usize::from(state.is_enabled()),
        Node::Field { clear, .. } => 1 + usize::from(clear.is_some()),
        Node::Chips { chips, .. } | Node::Tabs { tabs: chips, .. } => chips.len(),
        Node::Card { .. } | Node::Band { .. } => 0,
        Node::Grid {
            cells,
            square,
            columns,
            ..
        } => {
            let crossword = *square && cells.iter().any(|cell| cell.corner.is_some());
            let mancala = is_mancala(*square, *columns, cells);
            cells
                .iter()
                .filter(|cell| !crossword || cell.label != "#")
                .filter(|cell| !mancala || !cell.label.is_empty())
                .count()
        }
        Node::PencilBoard { board, .. } => board.action_count(),
        Node::Board { surface, .. } => {
            surface.cells.len() + surface.row_clues.len() + surface.column_clues.len()
        }
        Node::Rows { rows, .. } => rows
            .iter()
            .map(|row| 1 + usize::from(row.menu.is_some()) + usize::from(row.button.is_some()))
            .sum(),
        Node::Toggle { state, .. } => usize::from(state.is_enabled()),
        Node::SelectionBar { actions, .. } => actions.len().min(MAX_SELECTION_ACTIONS),
        // At least the one row the page is sure to show. How many more, and
        // whether the pager draws a chevron, depends on the panel, which this
        // count is not given.
        Node::Options { options, .. } => usize::from(!options.is_empty()),
        Node::Banner { action, .. } => usize::from(action.is_some()),
        Node::TileGrid { tiles, .. } => tiles
            .iter()
            .filter(|tile| tile.state != TileState::Unavailable)
            .count(),
        Node::Stepper {
            less_state,
            more_state,
            ..
        } => usize::from(less_state.is_enabled()) + usize::from(more_state.is_enabled()),
        Node::Choice {
            options, freeform, ..
        } => options.len() + usize::from(freeform.is_some()),
        Node::Activity { cancel, .. } => usize::from(cancel.is_some()),
        Node::Heading { .. }
        | Node::Secondary { .. }
        | Node::Facts { .. }
        | Node::Divider { .. }
        | Node::Spacer { .. }
        | Node::Flex { .. }
        | Node::Progress { .. }
        | Node::PagedList { .. }
        | Node::Table { .. }
        | Node::PageRail { .. }
        | Node::Splash { .. }
        | Node::Skeleton { .. }
        | Node::Picture { .. }
        | Node::Terminal { .. }
        | Node::Code { .. }
        | Node::Steps { .. } => 0,
    }
}

const fn is_enabled_interactive(kind: LayoutKind) -> bool {
    kind.acts_on().is_some()
        && !matches!(
            kind,
            LayoutKind::Button(_, ControlState::Disabled, _)
                | LayoutKind::Tile(_, ControlState::Disabled)
                | LayoutKind::StepperControl(_, ControlState::Disabled, _)
                | LayoutKind::Toggle(_, ControlState::Disabled)
        )
}

const fn interaction_uses_panel_bounds(kind: LayoutKind) -> bool {
    matches!(
        kind,
        LayoutKind::Back
            | LayoutKind::BarAction(_)
            | LayoutKind::BarGlyph(..)
            | LayoutKind::NavDestination(..)
            | LayoutKind::NavDestinationSelected(..)
            | LayoutKind::ActionBarEntry(..)
            | LayoutKind::PagePrevious(_)
            | LayoutKind::PageNext(_)
    )
}

fn validate_layout_nodes(
    layout: &Layout,
    metrics: &DisplayMetrics,
    chrome: &Chrome,
    issues: &mut Vec<LayoutIssue>,
) {
    let minimum = metrics.touch_target_minimum();
    for node in &layout.nodes {
        if is_tappable(node.kind) && (node.rect.width < minimum || node.rect.height < minimum) {
            issues.push(LayoutIssue {
                severity: DiagnosticSeverity::Error,
                node: Some(node.id),
                kind: LayoutIssueKind::TouchTargetTooSmall { minimum },
                rect: Some(node.rect),
            });
        }
        let style = match node.kind {
            LayoutKind::Quote(_, role) => Some((role.size(), role.face(layout.prose_face))),
            // Body text and table cells share the face they are wrapped and
            // drawn in. Checked in the interface face, a cell that fitted
            // its column in the book's face was reported as overflowing,
            // and a page with a table on it was refused whole.
            LayoutKind::Text | LayoutKind::TableCell | LayoutKind::TableHeaderCell => {
                Some((FontSize::Body, layout.prose_face))
            }
            // A row's words, a menu's among them, are painted in the screen's
            // prose face. Checked in the interface's, a menu on a reading page
            // that ran past its own edge in the book's larger serif passed,
            // because the words it was checked in were the smaller ones it
            // had been measured in, not the ones on the panel.
            LayoutKind::RowTitle | LayoutKind::RowTitleDone => {
                Some((FontSize::Body, layout.prose_face))
            }
            _ => layout_text_style(node),
        };
        let Some((size, face)) = style else {
            continue;
        };
        let scale = if matches!(
            node.kind,
            LayoutKind::PencilNumber(_) | LayoutKind::PencilEntry(_) | LayoutKind::PencilWrong(_)
        ) {
            pencil::label_style(node).1
        } else if matches!(
            node.kind,
            LayoutKind::CellLabel(true) | LayoutKind::ToneLabel(_, true)
        ) {
            board_label_style(node).1
        } else if node.kind == LayoutKind::TopBarTitle {
            with_bar_title(chrome, layout.prose_face, text_scale)
        } else if node.kind == LayoutKind::FieldCount {
            field_count_style(node).1
        } else if matches!(
            node.kind,
            LayoutKind::TerminalGrid | LayoutKind::TerminalCursor | LayoutKind::TerminalRun(_)
        ) {
            // Checked in the size the terminal is laid out and drawn in.
            reading_scale()
        } else if matches!(
            node.kind,
            LayoutKind::CellLabel(false) | LayoutKind::ToneLabel(_, false)
        ) {
            key_label_style(node).1
        } else if let LayoutKind::PadLabel(_, _, scale) = node.kind {
            scale
        } else {
            text_scale()
        };
        let (too_wide, too_tall) = with_text_scale(scale, || {
            let too_wide = node
                .text_lines
                .iter()
                .any(|line| measure_text_in(line, size, face).0 > node.rect.width);
            // A section keeps its title and its value in `text_lines`, but draws
            // them beside each other on one line with the hairline between. Counting
            // them as two lines reported every `section_with_value` on every screen
            // as text overflowing a rect it fits inside perfectly well.
            let rows = if matches!(node.kind, LayoutKind::Section) {
                1
            } else {
                i32::try_from(node.text_lines.len()).unwrap_or(i32::MAX)
            };
            // A lone pencil number is its glyph, not its leading: the box may
            // clip a hair of line height the same way it clips a hairline.
            let leading_allowance = if rows == 1
                && matches!(
                    node.kind,
                    LayoutKind::PencilNumber(_)
                        | LayoutKind::PencilEntry(_)
                        | LayoutKind::PencilWrong(_)
                ) {
                (metrics.rule_thickness() * 2).max(node.rect.height / 6)
            } else {
                0
            };
            let too_tall = rows.saturating_mul(size.line_height_in(face))
                > node.rect.height + leading_allowance;
            (too_wide, too_tall)
        });
        if too_wide || too_tall {
            issues.push(LayoutIssue {
                severity: DiagnosticSeverity::Error,
                node: Some(node.id),
                kind: LayoutIssueKind::TextOverflow,
                rect: Some(node.rect),
            });
        }
    }
}

/// Which kinds are held to the minimum a finger can reliably hit.
///
/// Controls, in other words: something a designer chose the size of, and could
/// have made larger. [`LayoutKind::InlineLink`] is deliberately absent. Its size
/// is the size of the words the author wrote, which nobody here chose and
/// nothing here can change, and reporting every footnote marker in an annotated
/// edition as a layout error would say only that books have short words in
/// them.
const fn is_tappable(kind: LayoutKind) -> bool {
    matches!(
        kind,
        LayoutKind::Button(_, ControlState::Enabled, _)
            | LayoutKind::Back
            | LayoutKind::BarAction(_)
            | LayoutKind::BarGlyph(..)
            | LayoutKind::NavDestination(..)
            | LayoutKind::NavDestinationSelected(..)
            | LayoutKind::ActionBarEntry(..)
            | LayoutKind::Row(_)
            | LayoutKind::RowMenu(_)
            | LayoutKind::Cell(..)
            | LayoutKind::Tile(..)
            | LayoutKind::Field(..)
            | LayoutKind::FieldClear(_)
            | LayoutKind::Chip(_, _)
            | LayoutKind::Tab(_, _)
            | LayoutKind::ChoiceOption(_, _)
            | LayoutKind::StepperControl(_, ControlState::Enabled, _)
            | LayoutKind::ChoiceFreeform(_)
            | LayoutKind::PagePrevious(_)
            | LayoutKind::PageNext(_)
            | LayoutKind::Toggle(_, ControlState::Enabled)
            | LayoutKind::RowButton(_)
            | LayoutKind::BannerAction(_)
            | LayoutKind::SelectionAction(_)
            | LayoutKind::OptionRow(..)
    )
}

// Board marks fit the square; enlarging interface text must not clip a digit.
// The renderer and diagnostics share this choice. Ordinary key labels retain
// their body size, so an undersized application control still reports a fault.
fn board_label_style(node: &LayoutNode) -> (FontSize, TextScale) {
    let scale = text_scale();
    let short = node
        .text_lines
        .first()
        .is_some_and(|text| text.chars().count() <= 2);
    let fits = |size: FontSize| {
        size.line_height() * i32::try_from(node.text_lines.len()).unwrap_or(i32::MAX)
            <= node.rect.height
            && node
                .text_lines
                .iter()
                .all(|line| measure_text(line, size).0 <= node.rect.width)
    };
    if let Some(size) = [FontSize::Heading, FontSize::Body, FontSize::Caption]
        .into_iter()
        .filter(|size| short || *size != FontSize::Heading)
        .find(|size| fits(*size))
    {
        return (size, scale);
    }
    // A digit is a board mark, not prose. At the smallest legal square the
    // largest caption can still be too tall. Short marks may step down the
    // scale to fit; long app labels remain errors instead of tiny text.
    if node
        .text_lines
        .first()
        .is_some_and(|text| text.chars().count() <= 3)
    {
        for candidate in TextScale::STEPS
            .into_iter()
            .take_while(|candidate| *candidate != scale)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            if with_text_scale(candidate, || fits(FontSize::Caption)) {
                return (FontSize::Caption, candidate);
            }
        }
    }
    (FontSize::Caption, scale)
}
/// The size of a count on a mine field square: body type, at the largest
/// step of the scale whose line is no more than half the square.
///
/// Body because it is the interface face. Title and heading are set in the
/// display cut, whose figures have serifs, and a board of serif ones read as
/// a page of chapter numbers. The step is the square's, not the reader's
/// text size, because the count is the content of the square the way a
/// printed field's numbers are, and a body-sized digit sat lost in the
/// middle of a two-centimetre square.
fn field_count_style(node: &LayoutNode) -> (FontSize, TextScale) {
    let fits = |scale: TextScale| {
        with_text_scale(scale, || {
            FontSize::Body.line_height() * 2 <= node.rect.height
                && node
                    .text_lines
                    .iter()
                    .all(|line| measure_text(line, FontSize::Body).0 * 2 <= node.rect.width)
        })
    };
    let scale = TextScale::STEPS
        .into_iter()
        .rev()
        .find(|scale| fits(*scale))
        .unwrap_or(TextScale::STEPS[0]);
    (FontSize::Body, scale)
}

fn board_label_size(node: &LayoutNode) -> FontSize {
    board_label_style(node).0
}

// Keyboard keys keep physical targets. Fit their short labels within those targets,
// including the compact landscape keyboard at the largest reader text settings.
fn key_label_style(node: &LayoutNode) -> (FontSize, TextScale) {
    let current = text_scale();
    let fits = |size: FontSize| {
        let pad = 2;
        size.line_height() + pad <= node.rect.height
            && node
                .text_lines
                .iter()
                .all(|line| measure_text(line, size).0 + pad <= node.rect.width)
    };
    for size in [FontSize::Body, FontSize::Caption] {
        if fits(size) {
            return (size, current);
        }
    }
    for scale in TextScale::STEPS
        .into_iter()
        .take_while(|s| *s != current)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        if with_text_scale(scale, || fits(FontSize::Caption)) {
            return (FontSize::Caption, scale);
        }
    }
    (FontSize::Caption, current)
}

fn layout_text_style(node: &LayoutNode) -> Option<(FontSize, Face)> {
    let size = match node.kind {
        LayoutKind::Heading(level) => FontSize::for_heading_level(level),
        LayoutKind::CellLabel(true) | LayoutKind::ToneLabel(_, true) => board_label_size(node),
        LayoutKind::PencilNumber(_) | LayoutKind::PencilEntry(_) | LayoutKind::PencilWrong(_) => {
            pencil::label_style(node).0
        }
        LayoutKind::FieldCount => field_count_style(node).0,
        LayoutKind::CellLabel(false) | LayoutKind::ToneLabel(_, false) => key_label_style(node).0,
        LayoutKind::PadLabel(_, size, _) => size,
        LayoutKind::TopBarTitle => BAR_TITLE,
        LayoutKind::BarAction(_) => {
            if FontSize::Body.line_height() <= node.rect.height {
                FontSize::Body
            } else {
                FontSize::Caption
            }
        }
        LayoutKind::OverlayTitle => FontSize::Title,
        LayoutKind::NoticeHeading => notice::HEADING,
        LayoutKind::NoticeLine => notice::LINE,
        LayoutKind::Secondary => FontSize::Note,
        LayoutKind::BoardClue
        | LayoutKind::Section
        | LayoutKind::TableHeaderCell
        | LayoutKind::FactLabel
        | LayoutKind::RowTrailing
        | LayoutKind::RowSummary
        | LayoutKind::TileLabel
        | LayoutKind::TileLabelMuted
        | LayoutKind::TileSubtitle
        | LayoutKind::CoverTitle
        | LayoutKind::CoverByline
        | LayoutKind::TileBadge
        | LayoutKind::TileCount
        | LayoutKind::Chip(_, _)
        | LayoutKind::Tab(_, _)
        | LayoutKind::PagePosition
        | LayoutKind::ActivityBytes
        | LayoutKind::ActivityFailure
        | LayoutKind::NavDestination(..)
        | LayoutKind::NavDestinationSelected(..)
        | LayoutKind::ActionBarEntry(..)
        | LayoutKind::RowBadge
        | LayoutKind::FieldLabel
        | LayoutKind::FieldNote(_)
        | LayoutKind::CodeCaption
        | LayoutKind::Steps(..) => FontSize::Caption,
        LayoutKind::Text
        | LayoutKind::FieldValue(_)
        | LayoutKind::TableCell
        | LayoutKind::FactValue
        | LayoutKind::Quote(..)
        | LayoutKind::Button(..)
        | LayoutKind::PagedList
        | LayoutKind::RowTitle
        | LayoutKind::RowTitleDone
        | LayoutKind::ChoicePrompt
        | LayoutKind::ChoiceOption(_, _)
        | LayoutKind::StepperValue
        | LayoutKind::ChoiceFreeform(_)
        | LayoutKind::Banner(_)
        | LayoutKind::BannerWords(..)
        | LayoutKind::ActivityLabel
        | LayoutKind::ToggleLabel(_)
        | LayoutKind::RowButton(_)
        | LayoutKind::BannerAction(_)
        | LayoutKind::SelectionBar
        | LayoutKind::SelectionAction(_)
        | LayoutKind::OptionLabel => FontSize::Body,
        LayoutKind::TerminalGrid | LayoutKind::TerminalCursor | LayoutKind::TerminalRun(_) => {
            return Some((TERMINAL_SIZE, Face::Mono));
        }
        _ => return None,
    };
    Some((size, Face::Text))
}

const fn rect_is_inside(rect: Rect, bounds: Rect) -> bool {
    rect.x >= bounds.x
        && rect.y >= bounds.y
        && rect.x.saturating_add(rect.width) <= bounds.x.saturating_add(bounds.width)
        && rect.y.saturating_add(rect.height) <= bounds.y.saturating_add(bounds.height)
}

/// Eight megabytes, which is a shelf of about seventy covers.
///
/// The bound is on bytes rather than on a count, because a count would let one
/// application holding a few large pictures use far more memory than another
/// holding many small ones. This device has 512 MB and no swap, so an unbounded
/// cache is a way to have the kernel kill the runtime.
pub const DEFAULT_PICTURE_BUDGET: usize = 8 * 1024 * 1024;

struct HeldPicture {
    handle: PictureHandle,
    width: u32,
    height: u32,
    /// The luminance of every pixel, derived on arrival for a colour picture
    /// so that drawing never has to convert.
    grey: Vec<u8>,
    /// Three bytes per pixel when the picture arrived in colour.
    colour: Option<Vec<u8>>,
    used: std::cell::Cell<u64>,
}

impl HeldPicture {
    /// What the budget is charged for this picture: both planes.
    fn bytes(&self) -> usize {
        self.grey.len() + self.colour.as_ref().map_or(0, Vec::len)
    }
}

struct PendingPicture {
    handle: PictureHandle,
    width: u32,
    height: u32,
    format: PictureFormat,
    expected: usize,
    bytes: Vec<u8>,
}

/// The pictures one application has handed over, bounded by total size.
///
/// Eviction is least-recently-drawn. A picture that falls out is not an error:
/// the screen still names it, the renderer finds nothing, and a tile falls back
/// to its glyph. That is why nothing in the UI treats a missing picture as a
/// failure.
pub struct PictureCache {
    budget: usize,
    held: usize,
    entries: Vec<HeldPicture>,
    clock: std::cell::Cell<u64>,
    pending: Option<PendingPicture>,
}

impl Default for PictureCache {
    fn default() -> Self {
        Self::new(DEFAULT_PICTURE_BUDGET)
    }
}

impl std::fmt::Debug for PictureCache {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PictureCache")
            .field("held", &self.held)
            .field("budget", &self.budget)
            .field("pictures", &self.entries.len())
            .finish_non_exhaustive()
    }
}

impl PictureCache {
    #[must_use]
    pub const fn new(budget: usize) -> Self {
        Self {
            budget,
            held: 0,
            entries: Vec::new(),
            clock: std::cell::Cell::new(0),
            pending: None,
        }
    }

    /// Accepts a picture, replacing any picture already under that handle.
    ///
    /// Returns `false` when the declared size does not match the bytes, or when
    /// one picture alone exceeds the whole budget. Both are refusals rather
    /// than truncations: a half-stored picture would draw as garbage.
    pub fn put(&mut self, handle: PictureHandle, width: u32, height: u32, grey: Vec<u8>) -> bool {
        self.put_report(handle, width, height, grey).is_some()
    }

    /// Stores a complete picture and reports any handles evicted to make room.
    ///
    /// `None` means the picture was refused. An empty vector means it fitted
    /// without eviction. This gives runtimes and simulator diagnostics a way
    /// to explain a missing image instead of silently falling back forever.
    pub fn put_report(
        &mut self,
        handle: PictureHandle,
        width: u32,
        height: u32,
        grey: Vec<u8>,
    ) -> Option<Vec<PictureHandle>> {
        self.put_report_with(handle, width, height, PictureFormat::Grey, grey)
    }

    /// [`Self::put_report`] for a picture in any format.
    ///
    /// A colour picture is charged for both the colour bytes and the grey
    /// plane derived from them, because both are held: the grey so that a
    /// greyscale panel draws without converting, the colour so that a colour
    /// panel draws what was sent.
    pub fn put_report_with(
        &mut self,
        handle: PictureHandle,
        width: u32,
        height: u32,
        format: PictureFormat,
        bytes: Vec<u8>,
    ) -> Option<Vec<PictureHandle>> {
        let expected = format.byte_len(width, height)?;
        if expected == 0 || expected != bytes.len() {
            return None;
        }
        let (grey, colour) = match format {
            PictureFormat::Grey => (bytes, None),
            PictureFormat::Rgb => (
                bytes
                    .chunks_exact(3)
                    .map(|c| luma([c[0], c[1], c[2]]))
                    .collect(),
                Some(bytes),
            ),
        };
        let entry = HeldPicture {
            handle,
            width,
            height,
            grey,
            colour,
            used: std::cell::Cell::new(0),
        };
        let size = entry.bytes();
        if size > self.budget {
            return None;
        }
        self.remove(handle);
        let mut evicted = Vec::new();
        while self.held + size > self.budget {
            let Some(oldest) = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, entry)| entry.used.get())
                .map(|(index, _)| index)
            else {
                break;
            };
            evicted.push(self.entries[oldest].handle);
            self.held -= self.entries[oldest].bytes();
            self.entries.remove(oldest);
        }
        self.held += size;
        self.clock.set(self.clock.get() + 1);
        entry.used.set(self.clock.get());
        self.entries.push(entry);
        Some(evicted)
    }

    /// Starts a bounded, in-order upload without replacing the live picture.
    ///
    /// Starting another upload cancels the incomplete one. The previous live
    /// value under `handle` remains drawable until [`Self::commit_upload`].
    pub fn begin_upload(&mut self, handle: PictureHandle, width: u32, height: u32) -> bool {
        self.begin_upload_with(handle, width, height, PictureFormat::Grey)
    }

    /// [`Self::begin_upload`] for a picture in any format.
    ///
    /// The budget check here is on the bytes in flight. A colour picture is
    /// charged for its grey plane as well once it lands, so an upload that
    /// starts may still be refused at commit; the sender learns that from the
    /// commit result exactly as it would for eviction.
    pub fn begin_upload_with(
        &mut self,
        handle: PictureHandle,
        width: u32,
        height: u32,
        format: PictureFormat,
    ) -> bool {
        let Some(expected) = format.byte_len(width, height) else {
            self.pending = None;
            return false;
        };
        if expected == 0 || expected > self.budget {
            self.pending = None;
            return false;
        }
        self.pending = Some(PendingPicture {
            handle,
            width,
            height,
            format,
            expected,
            bytes: Vec::with_capacity(expected),
        });
        true
    }

    /// Appends one chunk at its exact expected offset.
    pub fn upload_chunk(&mut self, handle: PictureHandle, offset: usize, bytes: &[u8]) -> bool {
        let Some(pending) = self.pending.as_mut() else {
            return false;
        };
        if pending.handle != handle
            || offset != pending.bytes.len()
            || pending.bytes.len().saturating_add(bytes.len()) > pending.expected
        {
            self.pending = None;
            return false;
        }
        pending.bytes.extend_from_slice(bytes);
        true
    }

    /// Atomically replaces the live picture after every byte has arrived.
    ///
    /// Returns evicted handles on success and `None` for an incomplete or
    /// mismatched upload.
    pub fn commit_upload(&mut self, handle: PictureHandle) -> Option<Vec<PictureHandle>> {
        let pending = self.pending.take()?;
        if pending.handle != handle || pending.bytes.len() != pending.expected {
            return None;
        }
        self.put_report_with(
            pending.handle,
            pending.width,
            pending.height,
            pending.format,
            pending.bytes,
        )
    }

    pub fn remove(&mut self, handle: PictureHandle) {
        if let Some(index) = self.entries.iter().position(|entry| entry.handle == handle) {
            self.held -= self.entries[index].bytes();
            self.entries.remove(index);
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.held = 0;
        self.pending = None;
    }

    #[must_use]
    pub const fn bytes_held(&self) -> usize {
        self.held
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl Pictures for PictureCache {
    fn get(&self, handle: PictureHandle) -> Option<PicturePixels<'_>> {
        let entry = self.entries.iter().find(|entry| entry.handle == handle)?;
        // Drawing counts as use, so a cover on the current screen outlives one
        // that was loaded later and never shown.
        self.clock.set(self.clock.get() + 1);
        entry.used.set(self.clock.get());
        Some(PicturePixels {
            width: entry.width,
            height: entry.height,
            grey: &entry.grey,
            colour: entry.colour.as_deref(),
        })
    }

    fn contains(&self, handle: PictureHandle) -> bool {
        self.entries.iter().any(|entry| entry.handle == handle)
    }
}

/// Rasterizes a retained screen. `dirty` limits writes to a changed rectangle when supplied.
pub fn render(screen: &Screen, surface: &mut Surface, dirty: Option<Rect>) {
    render_with(
        screen,
        &CLARA_BW_METRICS,
        &Chrome::default(),
        surface,
        dirty,
    );
}

/// Draws `pixels` into `rect`, shrinking by averaging when the picture is
/// larger than the space it was given.
///
/// Averaging rather than sampling matters here: dropping pixels from a
/// halftoned image produces moire, which on a sixteen-grey panel looks like
/// damage. An application that fitted the picture before handing it over lands
/// in the exact-size path and pays nothing.
fn draw_picture(surface: &mut Surface, rect: Rect, pixels: PicturePixels<'_>, clip: Rect) {
    let Some(visible) = rect.intersection(clip) else {
        return;
    };
    let source_width = pixels.width as usize;
    let source_height = pixels.height as usize;
    if rect.width <= 0 || rect.height <= 0 || source_width == 0 || source_height == 0 {
        return;
    }
    if pixels.grey.len() < source_width * source_height {
        return;
    }
    // Colour is drawn only when the whole plane is there; a short one is
    // treated as absent rather than read past.
    let colour = pixels
        .colour
        .filter(|colour| colour.len() >= source_width * source_height * 3);
    let target_width = rect.width as usize;
    let target_height = rect.height as usize;
    // A page rasterised at the panel resolution needs no sampling. A
    // cached cover scaled up uses one source pixel per destination pixel.
    // Compute that mapping once per column, not twice per pixel on ARM.
    if colour.is_none()
        && surface.chroma.is_none()
        && target_width >= source_width
        && target_height >= source_height
        && visible.x >= 0
        && visible.y >= 0
        && (visible.x + visible.width) as usize <= surface.width
        && (visible.y + visible.height) as usize <= surface.height
    {
        let left = (visible.x - rect.x) as usize;
        let width = visible.width as usize;
        let columns: Vec<usize> = if target_width == source_width {
            Vec::new()
        } else {
            (left..left + width)
                .map(|x| x * source_width / target_width)
                .collect()
        };
        for y in visible.y..visible.y + visible.height {
            let offset = (y - rect.y) as usize * source_height / target_height * source_width;
            let start = y as usize * surface.width + visible.x as usize;
            let dest = &mut surface.pixels[start..start + width];
            let src = &pixels.grey[offset..offset + source_width];
            if columns.is_empty() {
                dest.copy_from_slice(&src[left..left + width]);
            } else {
                for (out, &x) in dest.iter_mut().zip(&columns) {
                    *out = src[x];
                }
            }
        }
        return;
    }
    // Which columns of the picture go into each one on the panel. Most readers'
    // processors are not asked to divide in hardware, and to work this out for
    // every pixel took longer than everything else on a screen.
    let columns: Vec<(usize, usize)> = (visible.x..visible.x + visible.width)
        .map(|x| {
            let column = (x - rect.x) as usize;
            let from = column * source_width / target_width;
            let to = max(from + 1, (column + 1) * source_width / target_width);
            (from, to.min(source_width))
        })
        .collect();
    for y in visible.y..visible.y + visible.height {
        let row = (y - rect.y) as usize;
        let from_y = row * source_height / target_height;
        let to_y = max(from_y + 1, (row + 1) * source_height / target_height);
        for (x, &(from_x, to_x)) in (visible.x..).zip(&columns) {
            let mut total = [0u32; 3];
            let mut counted = 0u32;
            for sample_y in from_y..to_y.min(source_height) {
                let base = sample_y * source_width;
                for sample_x in from_x..to_x {
                    let index = base + sample_x;
                    match colour {
                        Some(colour) => {
                            let pixel = &colour[index * 3..index * 3 + 3];
                            total[0] += u32::from(pixel[0]);
                            total[1] += u32::from(pixel[1]);
                            total[2] += u32::from(pixel[2]);
                        }
                        None => total[0] += u32::from(pixels.grey[index]),
                    }
                    counted += 1;
                }
            }
            if counted == 0 {
                continue;
            }
            let mean = |sum: u32| {
                let mean = match counted {
                    1 => sum,
                    2 => sum >> 1,
                    4 => sum >> 2,
                    n => sum / n,
                };
                u8::try_from(mean).unwrap_or(u8::MAX)
            };
            if colour.is_some() {
                surface.blend_colour(x, y, [mean(total[0]), mean(total[1]), mean(total[2])], 255);
            } else {
                surface.blend(x, y, mean(total[0]), 255);
            }
        }
    }
}

/// Rasterizes a retained screen for a specific panel and runtime chrome.
///
/// The arms stay in layout-kind order rather than being merged whenever two
/// happen to draw the same way today. Merging them would couple unrelated node
/// kinds, so changing how one draws would silently change the other.
#[allow(clippy::match_same_arms)]
pub fn render_with(
    screen: &Screen,
    metrics: &DisplayMetrics,
    chrome: &Chrome,
    surface: &mut Surface,
    dirty: Option<Rect>,
) {
    render_all(screen, metrics, chrome, &(), surface, dirty);
}

/// Converts a physical panel coordinate into the active logical viewport.
///
/// Landscape follows the clockwise display convention: logical top-left is
/// displayed at physical top-right. The inverse is applied before hit testing.
#[must_use]
pub const fn logical_point(
    orientation: Orientation,
    physical_width: i32,
    x: i32,
    y: i32,
) -> (i32, i32) {
    logical_point_with_turn(
        orientation,
        LandscapeTurn::Clockwise,
        physical_width,
        0,
        x,
        y,
    )
}

#[must_use]
pub const fn logical_point_with_turn(
    orientation: Orientation,
    turn: LandscapeTurn,
    physical_width: i32,
    physical_height: i32,
    x: i32,
    y: i32,
) -> (i32, i32) {
    match orientation {
        Orientation::Portrait => (x, y),
        Orientation::Landscape => match turn {
            LandscapeTurn::Clockwise => (y, physical_width - 1 - x),
            LandscapeTurn::CounterClockwise => (physical_height - 1 - y, x),
        },
    }
}

/// Rasterizes into the physical panel in an application's requested direction.
///
/// Landscape is deliberately a full logical repaint: a rotated partial damage
/// rectangle can otherwise leave stale pixels outside its transformed bounds.
pub fn render_oriented(
    screen: &Screen,
    physical_metrics: &DisplayMetrics,
    chrome: &Chrome,
    pictures: &dyn Pictures,
    surface: &mut Surface,
    dirty: Option<Rect>,
    orientation: Orientation,
) {
    render_oriented_with_turn(
        screen,
        physical_metrics,
        chrome,
        pictures,
        surface,
        dirty,
        orientation,
        LandscapeTurn::Clockwise,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn render_oriented_with_turn(
    screen: &Screen,
    physical_metrics: &DisplayMetrics,
    chrome: &Chrome,
    pictures: &dyn Pictures,
    surface: &mut Surface,
    dirty: Option<Rect>,
    orientation: Orientation,
    turn: LandscapeTurn,
) {
    if orientation == Orientation::Portrait {
        render_all(screen, physical_metrics, chrome, pictures, surface, dirty);
        return;
    }
    let metrics = physical_metrics.oriented(orientation);
    let mut logical = Surface::new(surface.height, surface.width);
    render_all(screen, &metrics, chrome, pictures, &mut logical, None);
    rotate_landscape(&logical, surface, turn);
}

fn rotate_landscape(logical: &Surface, physical: &mut Surface, turn: LandscapeTurn) {
    // A column of the physical panel is a row of the page. Walked a block at a
    // time, so that the rows written to stay in the processor's cache: one
    // pixel down the panel is a thousand bytes away, and a whole column of
    // those missed the cache at every step.
    const BLOCK: usize = 32;
    if logical.width != physical.height || logical.height != physical.width {
        return;
    }
    physical.chroma = logical
        .chroma
        .as_ref()
        .map(|_| vec![255; physical.pixels.len() * 3]);
    for block_y in (0..logical.height).step_by(BLOCK) {
        for block_x in (0..logical.width).step_by(BLOCK) {
            for logical_y in block_y..(block_y + BLOCK).min(logical.height) {
                for logical_x in block_x..(block_x + BLOCK).min(logical.width) {
                    let (physical_x, physical_y) = match turn {
                        LandscapeTurn::Clockwise => (physical.width - 1 - logical_y, logical_x),
                        LandscapeTurn::CounterClockwise => {
                            (logical_y, physical.height - 1 - logical_x)
                        }
                    };
                    let destination = physical_y * physical.width + physical_x;
                    let source = logical_y * logical.width + logical_x;
                    physical.pixels[destination] = logical.pixels[source];
                    if let (Some(from), Some(to)) = (&logical.chroma, &mut physical.chroma) {
                        to[destination * 3..destination * 3 + 3]
                            .copy_from_slice(&from[source * 3..source * 3 + 3]);
                    }
                }
            }
        }
    }
}

/// Rasterizes a retained screen, drawing pictures from `pictures`.
///
/// This is the whole renderer; [`render_with`] is this with an empty picture
/// source. Keeping one implementation is what stops the simulator and the panel
/// from drifting apart, which has already happened once with typefaces.
#[allow(clippy::match_same_arms)]
pub fn render_all(
    screen: &Screen,
    metrics: &DisplayMetrics,
    chrome: &Chrome,
    pictures: &dyn Pictures,
    surface: &mut Surface,
    dirty: Option<Rect>,
) {
    let _environment = environment::TextEnvironment::enter(screen, metrics);
    with_typography(screen.typography, || {
        with_reading_font(screen.reading_font, || {
            render_all_with_selected_font(screen, metrics, chrome, pictures, surface, dirty);
        });
    });
}

fn render_all_with_selected_font(
    screen: &Screen,
    metrics: &DisplayMetrics,
    chrome: &Chrome,
    pictures: &dyn Pictures,
    surface: &mut Surface,
    dirty: Option<Rect>,
) {
    let clip = dirty.unwrap_or(Rect {
        x: 0,
        y: 0,
        width: i32::try_from(surface.width).unwrap_or(i32::MAX),
        height: i32::try_from(surface.height).unwrap_or(i32::MAX),
    });
    surface.fill_rect(clip, tone::PAPER);
    let layout = std::rc::Rc::unwrap_or_clone(screen.layout_shown(metrics, chrome));
    scheme::painted(chrome.scheme, surface, clip, |surface| {
        in_room(layout.room_given_up, || {
            paint_layout(screen, layout, metrics, chrome, pictures, surface, clip);
        });
    });
}

#[allow(clippy::too_many_lines)]
fn paint_layout(
    screen: &Screen,
    layout: Layout,
    metrics: &DisplayMetrics,
    chrome: &Chrome,
    pictures: &dyn Pictures,
    surface: &mut Surface,
    clip: Rect,
) {
    let browser = screen
        .nav_bar
        .as_ref()
        .is_some_and(|bar| bar.style == BarStyle::BrowserCompact);
    let mark = |rect| {
        if browser {
            browser_controls::mark(rect, metrics)
        } else {
            bar_mark(rect)
        }
    };
    let palette = Palette::new(chrome.appearance, screen.accent.chosen());
    let prose = layout.prose_face;
    // Where the bar's own closing rule is, so a section that opens the page
    // straight under it does not draw a second line a few millimetres below
    // the first.
    let bar_foot = layout
        .nodes
        .iter()
        .find(|node| matches!(node.kind, LayoutKind::TopBar))
        .map(|bar| bar.rect.y.saturating_add(bar.rect.height));
    // For each quote that carries its rules up through the gap above it,
    // where that gap begins and how deep the quote above is. A thread is drawn
    // as paragraphs with air between them, and a depth rule that stopped at
    // each paragraph's edge came out as a dashed line down the page, broken at
    // every byline. Never across more than the space between two blocks, so a
    // thread split by anything else stays split.
    // A bar called up over the page is drawn over it, and clears what it
    // leaves showing of a line it cut (see `cover_cut_line`). Whether a line
    // runs across its foot is read from the layout as well as the pixels: a
    // repaint of only the strip under the bar has no page left above that
    // row to look at.
    let covers_page = screen.auto_hide_top_bar && chrome.status.is_none();
    let cut_top = bar_foot.map(|foot| foot.saturating_add(metrics.rule_thickness()));
    let straddled = cut_top.is_some_and(|top| {
        layout.nodes.iter().any(|node| {
            !matches!(
                node.kind,
                LayoutKind::TopBar | LayoutKind::BarRule | LayoutKind::Scrim { .. }
            ) && node.rect.y < top
                && node.rect.y.saturating_add(node.rect.height) > top
        })
    });
    // The terminal's characters take their tone from the field under them.
    // Read from the whole layout rather than the grid node, so a repaint
    // clipped to one row draws that row in the same tone as the rest.
    let light_on_dark = layout.nodes.iter().any(|node| {
        matches!(node.kind, LayoutKind::TerminalField(look) if palette.terminal_field_is_dark(look))
    });
    let (terminal_ink, terminal_paper, terminal_ink_under_cursor) = if light_on_dark {
        (tone::PAPER, tone::PAPER, tone::INK)
    } else {
        (tone::INK, tone::INK, tone::PAPER)
    };
    // What a styled run's default colours stand for: the field it is drawn on
    // and the ink of the plain text beside it.
    let terminal_field = layout
        .nodes
        .iter()
        .find_map(|node| match node.kind {
            LayoutKind::TerminalField(look) => Some(palette.terminal_field(look)),
            _ => None,
        })
        .unwrap_or(Paint::Grey(tone::PAPER));
    let mut quote_join = vec![None; layout.nodes.len()];
    let mut last_quote: Option<(i32, u8)> = None;
    for (index, node) in layout.nodes.iter().enumerate() {
        if let LayoutKind::Quote(depth, _) = node.kind {
            quote_join[index] = last_quote.filter(|(bottom, _)| {
                node.rect.y >= *bottom
                    && node.rect.y.saturating_sub(*bottom) <= metrics.space(Space::Medium)
            });
            last_quote = Some((node.rect.y.saturating_add(node.rect.height), depth));
        }
    }
    scheme::keep_boards(&layout.nodes);
    // Book controls lie on the page. Separate them with the same quiet
    // rule as the top bar and leave the raised sheet for dialogs.
    let reading_popup = prose == Face::Reading && layout.popover_anchor.is_some();
    // Centre each line of the opening title on an EPUB page. Keep the
    // heading's measured box, so multi-line titles, overlays and selective
    // repaints all use exactly the same positions as the paginator.
    let opening = screen
        .book_margins
        .then(|| {
            screen
                .nodes
                .iter()
                .find(|node| !matches!(node, Node::Flex { .. } | Node::Spacer { .. }))
                .map(Node::id)
        })
        .flatten();
    let mut browser_popup = false;
    for (index, node) in layout.nodes.into_iter().enumerate() {
        if node.kind == LayoutKind::Overlay {
            browser_popup = browser && layout.popover_anchor.is_some();
        }
        // A quote draws its depth rules left of its own rectangle, and a
        // joined one up into the gap above it too. A repaint of only that
        // column or that gap clears it to paper first, so it has to reach the
        // quote or nothing puts the rule back.
        let reach = match node.kind {
            LayoutKind::Quote(depth, _) => {
                let left = metrics.space(Space::Small) * i32::from(depth);
                let top = quote_join[index].map_or(node.rect.y, |(top, _)| top);
                Rect {
                    x: node.rect.x.saturating_sub(left),
                    y: top,
                    width: node.rect.width.saturating_add(left),
                    height: node
                        .rect
                        .y
                        .saturating_add(node.rect.height)
                        .saturating_sub(top),
                }
            }
            // The paper it may lay over a cut line lies below its rectangle,
            // and a repaint of only that strip redraws the line, so the bar
            // has to be painted with it to clear the line again.
            LayoutKind::TopBar if covers_page => Rect {
                height: node
                    .rect
                    .height
                    .saturating_add(metrics.rule_thickness())
                    .saturating_add(cover_reach(prose)),
                ..node.rect
            },
            _ => node.rect,
        };
        if reach.intersection(clip).is_none() {
            continue;
        }
        match node.kind {
            // Above the page text and below the menu, with no dimming.
            LayoutKind::Scrim { .. } => {
                if let Some(handles) = layout.selection_handles {
                    handles.draw(surface, metrics, clip, &layout.text_hits);
                }
            }
            // Nothing either. A band is the extent of its columns, not a
            // surface: giving it a fill or a border would put a box around
            // every cover-and-metadata pair on the panel.
            LayoutKind::Band => {}
            // The border is the whole control: a field with only a baseline
            // under it reads as an underlined word, and one with a fill reads
            // as a button that has already been pressed.
            // Rounded like the buttons and chips beside it.
            LayoutKind::Field(_, _) if layout.address_bar == Some(node.id) => {
                let radius = metrics.tenth_mm(12);
                stroke_rounded_clipped(
                    surface,
                    node.rect,
                    radius,
                    tone::RULE,
                    metrics.hairline(),
                    clip,
                );
                let icon = Rect {
                    width: node.rect.height,
                    ..node.rect
                };
                draw_vector(
                    surface,
                    &vector::shapes(Glyph::Globe),
                    mark(icon),
                    clip,
                    tone::MUTED,
                );
            }
            LayoutKind::Field(_, error) => {
                let radius = metrics.tenth_mm(15);
                if error {
                    fill_rounded_clipped(surface, node.rect, radius, palette.field_error(), clip);
                }
                stroke_rounded_clipped(
                    surface,
                    node.rect,
                    radius,
                    tone::RULE,
                    metrics.hairline(),
                    clip,
                );
            }
            LayoutKind::FieldValue(empty) => draw_lines(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Body,
                if empty { tone::MUTED } else { tone::INK },
                clip,
            ),
            LayoutKind::FieldClear(_) => {
                let inset = node.rect.width / 3;
                draw_vector(
                    &mut *surface,
                    &vector::shapes(Glyph::Close),
                    Rect {
                        x: node.rect.x + inset,
                        y: node.rect.y + inset,
                        width: max_i32(1, node.rect.width - inset * 2),
                        height: max_i32(1, node.rect.height - inset * 2),
                    },
                    clip,
                    tone::INK,
                );
            }
            // The mark follows the height of the caption while its target
            // keeps the full finger height. Selected chips retain the app's
            // accent and reverse their text on monochrome panels too.
            LayoutKind::Chip(_, selected) => {
                let pad = metrics.space(Space::Small);
                let height = min(node.rect.height, FontSize::Caption.line_height() + 2 * pad);
                let field = Rect {
                    y: node.rect.y + (node.rect.height - height) / 2,
                    height,
                    ..node.rect
                };
                let radius = min(height / 2, pad * 2);
                if selected {
                    fill_rounded_clipped(surface, field, radius, palette.emphasis(), clip);
                } else {
                    stroke_rounded_clipped(
                        surface,
                        field,
                        radius,
                        tone::RULE,
                        metrics.hairline(),
                        clip,
                    );
                }
                let ink = if selected { tone::PAPER } else { tone::INK };
                match node.text_lines.as_slice() {
                    [label] if ticking_figure(label) => {
                        let size = FontSize::Caption;
                        let width = figures_width(label, size, Face::Text);
                        draw_figures(
                            surface,
                            label,
                            node.rect.x + (node.rect.width - width) / 2,
                            node.rect.y + (node.rect.height - size.line_height()) / 2,
                            size,
                            Face::Text,
                            ink,
                            clip,
                        );
                    }
                    lines => draw_centered(surface, lines, node.rect, FontSize::Caption, ink, clip),
                }
            }
            // Underlined rather than inverted. A tab strip sits directly above
            // the content it filters, and a filled tab there reads as a heading
            // band across the top of the page.
            LayoutKind::Tab(_, selected) => {
                draw_centered(
                    surface,
                    &node.text_lines,
                    node.rect,
                    FontSize::Caption,
                    if selected { tone::INK } else { tone::MUTED },
                    clip,
                );
                if selected {
                    let thickness = metrics.rule_thickness() * 2;
                    fill_clipped(
                        surface,
                        Rect {
                            x: node.rect.x,
                            y: node.rect.y + node.rect.height - thickness,
                            width: node.rect.width,
                            height: thickness,
                        },
                        palette.emphasis(),
                        clip,
                    );
                }
            }
            LayoutKind::TabRule => fill_clipped(surface, node.rect, tone::RULE, clip),
            LayoutKind::ActivityBytes | LayoutKind::ActivityFailure => draw_lines(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Caption,
                tone::MUTED,
                clip,
            ),
            LayoutKind::PagePosition => draw_centered(
                surface,
                &node.text_lines,
                node.rect,
                FontSize::Caption,
                tone::MUTED,
                clip,
            ),
            LayoutKind::BrowserScroll { fraction, of } => {
                browser_controls::draw_scrollbar(surface, node.rect, fraction, of, clip);
            }
            LayoutKind::PageRail { page, of } => {
                fill_clipped(surface, node.rect, tone::RULE_LIGHT, clip);
                let height = node.rect.height.saturating_div(i32::from(of)).max(1);
                let y = node.rect.y.saturating_add(
                    node.rect.height.saturating_mul(i32::from(page)) / i32::from(of),
                );
                fill_clipped(
                    surface,
                    Rect {
                        y,
                        height,
                        ..node.rect
                    },
                    tone::INK,
                    clip,
                );
            }
            LayoutKind::PagePrevious(_) => {
                draw_glyph_icon(surface, Glyph::Previous, mark(node.rect), clip);
            }
            LayoutKind::PageNext(_) => {
                draw_glyph_icon(surface, Glyph::Next, mark(node.rect), clip);
            }
            LayoutKind::RowTrailing => draw_lines(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Caption,
                tone::MUTED,
                clip,
            ),
            LayoutKind::FactLabel => draw_lines(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Caption,
                tone::MUTED,
                clip,
            ),
            LayoutKind::FactValue => draw_lines(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Body,
                tone::INK,
                clip,
            ),
            // In the face the layout wrapped the cells in. They were drawn
            // in the interface face whatever the column was set in, so on a
            // reading screen a cell fitted to its column in the book's face
            // was drawn in a wider one and ran into the column beside it.
            LayoutKind::TableCell => draw_lines_in(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Body,
                prose,
                tone::INK,
                clip,
            ),
            LayoutKind::TableHeaderCell => draw_lines_in(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Body,
                prose,
                tone::MUTED,
                clip,
            ),
            LayoutKind::TableRule => fill_clipped(surface, node.rect, tone::RULE, clip),
            // Keep the border inside the overlay so dismissing it leaves
            // no shadow behind on a partial refresh.
            LayoutKind::Overlay if node.rect.width == metrics.width => {
                fill_clipped(surface, node.rect, tone::PAPER, clip);
                fill_clipped(
                    surface,
                    Rect {
                        height: metrics.rule_thickness(),
                        ..node.rect
                    },
                    if reading_popup { tone::RULE } else { tone::INK },
                    clip,
                );
            }
            LayoutKind::Overlay if browser_popup || reading_popup => {
                let radius = metrics.tenth_mm(15);
                fill_rounded_clipped(surface, node.rect, radius, tone::PAPER, clip);
                stroke_rounded_clipped(
                    surface,
                    node.rect,
                    radius,
                    if reading_popup {
                        tone::MUTED
                    } else {
                        tone::INK
                    },
                    (metrics.rule_thickness() + 1) / 2,
                    clip,
                );
            }
            LayoutKind::Overlay | LayoutKind::Notice => {
                draw_sheet(surface, node.rect, metrics, clip);
            }
            LayoutKind::NoticeMark(glyph) => {
                draw_vector(
                    surface,
                    &vector::shapes(glyph),
                    bar_mark(node.rect),
                    clip,
                    tone::INK,
                );
            }
            LayoutKind::NoticeHeading => draw_lines(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                notice::HEADING,
                tone::MUTED,
                clip,
            ),
            LayoutKind::NoticeLine => draw_lines(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                notice::LINE,
                tone::INK,
                clip,
            ),
            // A plus or a minus at the trailing edge of the byline, and, when
            // shut, how much is behind it. Two strokes and one stroke: nothing
            // here needs a font, and a glyph at this size would be softer than
            // the rules the comment is already drawn with.
            LayoutKind::QuoteFold(_, collapsed) => {
                // Twice the weight of a rule and most of a line tall. At half
                // that it was a mark of about a millimetre and a half, which
                // on the panel is a speck: too small to read as a plus and far
                // too small to look like something worth pressing.
                let thickness = metrics.rule_thickness() * 2;
                let arm = FontSize::Caption.line_height();
                let pad = metrics.space(Space::Tight);
                let centre_x = node.rect.x + node.rect.width - pad - arm / 2;
                let centre_y = node.rect.y + node.rect.height / 2;
                fill_clipped(
                    surface,
                    Rect {
                        x: centre_x - arm / 2,
                        y: centre_y - thickness / 2,
                        width: arm,
                        height: max(1, thickness),
                    },
                    tone::INK,
                    clip,
                );
                if collapsed {
                    fill_clipped(
                        surface,
                        Rect {
                            x: centre_x - thickness / 2,
                            y: centre_y - arm / 2,
                            width: max(1, thickness),
                            height: arm,
                        },
                        tone::INK,
                        clip,
                    );
                }
                // Right up against the mark, so the two read as one label.
                if let Some(count) = node.text_lines.first() {
                    let (text_width, _) = measure_text(count, FontSize::Caption);
                    draw_lines(
                        surface,
                        &node.text_lines,
                        centre_x - arm / 2 - pad - text_width,
                        node.rect.y + (node.rect.height - FontSize::Caption.line_height()) / 2,
                        FontSize::Caption,
                        tone::MUTED,
                        clip,
                    );
                }
            }
            LayoutKind::OverlayCaret(side) => {
                draw_caret(surface, node.rect, side, clip);
            }
            LayoutKind::OverlayTitle => draw_lines(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                BAR_TITLE,
                tone::INK,
                clip,
            ),
            LayoutKind::Card => {
                let radius = metrics.tenth_mm(BUTTON_RADIUS_TENTH_MM);
                fill_rounded_clipped(surface, node.rect, radius, tone::SURFACE, clip);
                stroke_rounded_clipped(
                    surface,
                    node.rect,
                    radius,
                    tone::RULE,
                    metrics.rule_thickness(),
                    clip,
                );
            }
            LayoutKind::Button(_, ControlState::Enabled, Emphasis::Inline) => {
                draw_text_action(surface, &node, metrics, clip);
            }
            // The one filled control on the screen, if there is one. A fill is
            // the loudest thing this panel can draw and the slowest to clear,
            // so it is spent on the action the screen exists for.
            LayoutKind::Button(
                _,
                ControlState::Enabled,
                Emphasis::Primary | Emphasis::CompactPrimary,
            ) => {
                fill_rounded_clipped(
                    surface,
                    node.rect,
                    metrics.tenth_mm(BUTTON_RADIUS_TENTH_MM),
                    palette.emphasis(),
                    clip,
                );
                draw_centered(
                    surface,
                    &node.text_lines,
                    node.rect,
                    FontSize::Body,
                    tone::PAPER,
                    clip,
                );
            }
            LayoutKind::Button(_, state, Emphasis::Outlined) => {
                let enabled = state == ControlState::Enabled;
                stroke_rounded_clipped(
                    surface,
                    node.rect,
                    metrics.tenth_mm(BUTTON_RADIUS_TENTH_MM),
                    if enabled { tone::INK } else { tone::RULE },
                    metrics.rule_thickness(),
                    clip,
                );
                draw_centered(
                    surface,
                    &node.text_lines,
                    node.rect,
                    FontSize::Body,
                    if enabled { tone::INK } else { tone::MUTED },
                    clip,
                );
            }
            LayoutKind::Button(_, ControlState::Enabled, Emphasis::Normal) => {
                let pinned = screen
                    .bottom_action
                    .as_ref()
                    .is_some_and(|bar| bar.id == node.id);
                if pinned || browser_popup {
                    draw_centered(
                        surface,
                        &node.text_lines,
                        node.rect,
                        FontSize::Body,
                        tone::INK,
                        clip,
                    );
                } else {
                    draw_text_action(surface, &node, metrics, clip);
                }
            }
            LayoutKind::Button(_, ControlState::Disabled, _) => {
                draw_centered(
                    surface,
                    &node.text_lines,
                    node.rect,
                    FontSize::Body,
                    tone::MUTED,
                    clip,
                );
            }
            // A board cell is outlined rather than filled, so a board reads as
            // ruled squares and an empty cell stays paper white. Filling would
            // make every move a full-cell change, which is slow on E Ink and
            // looks like a mistake.
            LayoutKind::Cell(
                _,
                style @ (CellStyle::Crossword | CellStyle::CrosswordStruck),
                selected,
            ) => {
                if selected {
                    fill_clipped(surface, node.rect, palette.selection_field(), clip);
                }
                // Two edges rather than four. Crossword squares are drawn
                // touching, so a box around each one puts two rules along
                // every line the grid shares and one around the outside: the
                // inside of the grid came out twice as heavy as its border,
                // which is the opposite of how a printed grid is ruled. The
                // board draws the outside, and each square draws the two edges
                // no neighbour above or to its left has drawn already.
                let rule = metrics.rule_thickness();
                fill_clipped(
                    surface,
                    Rect {
                        height: rule,
                        ..node.rect
                    },
                    tone::INK,
                    clip,
                );
                fill_clipped(
                    surface,
                    Rect {
                        width: rule,
                        ..node.rect
                    },
                    tone::INK,
                    clip,
                );
                // Drawn before the letter, which is set over it in the same
                // ink, so the letter is whole and the stroke shows round it.
                if style == CellStyle::CrosswordStruck {
                    draw_struck(
                        surface,
                        node.rect,
                        metrics.tenth_mm(STRUCK_WEIGHT_TENTH_MM),
                        rule * 2,
                        tone::INK,
                        clip,
                    );
                }
            }
            LayoutKind::CrosswordBoard => {
                stroke_clipped(
                    surface,
                    node.rect,
                    tone::INK,
                    metrics.rule_thickness(),
                    clip,
                );
            }
            // A reversi board is one ruled grid, like the board itself: each
            // square draws the two rules no neighbour above or to its left
            // has, and the board draws the frame. The square of the last move
            // takes the selection field.
            LayoutKind::Cell(_, CellStyle::Ruled, selected) => {
                if selected {
                    fill_clipped(surface, node.rect, palette.selection_field(), clip);
                }
                let rule = metrics.rule_thickness();
                for edge in [
                    Rect {
                        height: rule,
                        ..node.rect
                    },
                    Rect {
                        width: rule,
                        ..node.rect
                    },
                ] {
                    fill_clipped(surface, edge, tone::RULE, clip);
                }
            }
            LayoutKind::MancalaBoard => {
                let radius = node.rect.height / 4;
                fill_rounded_clipped(surface, node.rect, radius, tone::PAPER, clip);
                stroke_rounded_clipped(
                    surface,
                    node.rect,
                    radius,
                    tone::INK,
                    metrics.rule_thickness() * 2,
                    clip,
                );
            }
            // A well, not a key: a round hollow in light grey with a rule
            // round it, and a heavy ink rule round the pits just sown from.
            LayoutKind::Cell(_, CellStyle::Pit | CellStyle::Store, selected) => {
                let inset = node.rect.width / 12;
                let well = Rect {
                    x: node.rect.x + inset,
                    y: node.rect.y + inset,
                    width: node.rect.width - inset * 2,
                    height: node.rect.height - inset * 2,
                };
                let radius = well.width / 2;
                fill_rounded_clipped(surface, well, radius, tone::SURFACE, clip);
                stroke_rounded_clipped(
                    surface,
                    well,
                    radius,
                    if selected { tone::INK } else { tone::RULE },
                    metrics.rule_thickness() * if selected { 2 } else { 1 },
                    clip,
                );
            }
            LayoutKind::StoreLabel => draw_centered(
                surface,
                &node.text_lines,
                node.rect,
                FontSize::Caption,
                tone::MUTED,
                clip,
            ),
            LayoutKind::Cell(_, CellStyle::Hash { right, bottom }, selected) => {
                if selected {
                    fill_clipped(surface, node.rect, palette.selection_field(), clip);
                }
                let rule = metrics.rule_thickness() * 2;
                if right {
                    fill_clipped(
                        surface,
                        Rect {
                            x: node.rect.x + node.rect.width - rule,
                            width: rule,
                            ..node.rect
                        },
                        tone::INK,
                        clip,
                    );
                }
                if bottom {
                    fill_clipped(
                        surface,
                        Rect {
                            y: node.rect.y + node.rect.height - rule,
                            height: rule,
                            ..node.rect
                        },
                        tone::INK,
                        clip,
                    );
                }
            }
            LayoutKind::Cell(
                _,
                CellStyle::Field {
                    top,
                    left,
                    right,
                    bottom,
                    struck,
                },
                covered,
            ) => {
                let r = node.rect;
                if struck {
                    fill_clipped(surface, r, tone::INK, clip);
                } else if covered {
                    fill_clipped(surface, r, tone::SURFACE, clip);
                }
                // Each square rules its own top and left, and the squares on
                // the far edges their right and bottom too, so every rule
                // between two squares is drawn once and the field is one
                // ruled board. Its outer edge is the frame, in ink.
                let rule = metrics.rule_thickness();
                let frame = rule * 2;
                let sides = [
                    (
                        true,
                        top,
                        Rect {
                            height: if top { frame } else { rule },
                            ..r
                        },
                    ),
                    (
                        true,
                        left,
                        Rect {
                            width: if left { frame } else { rule },
                            ..r
                        },
                    ),
                    (
                        right,
                        true,
                        Rect {
                            x: r.x + r.width - frame,
                            width: frame,
                            ..r
                        },
                    ),
                    (
                        bottom,
                        true,
                        Rect {
                            y: r.y + r.height - frame,
                            height: frame,
                            ..r
                        },
                    ),
                ];
                for (drawn, edge, side) in sides {
                    if drawn {
                        fill_clipped(
                            surface,
                            side,
                            if edge { tone::INK } else { tone::RULE },
                            clip,
                        );
                    }
                }
            }
            LayoutKind::FieldCount => {
                let (size, scale) = field_count_style(&node);
                with_text_scale(scale, || {
                    draw_centered(surface, &node.text_lines, node.rect, size, tone::INK, clip);
                });
            }
            LayoutKind::FieldMark(mark, on_ink) => {
                let shapes = match mark {
                    FieldMark::Flag => vector::flag(),
                    FieldMark::Mine => vector::mine(),
                };
                draw_vector(
                    surface,
                    &shapes,
                    node.rect,
                    clip,
                    if on_ink { tone::PAPER } else { tone::INK },
                );
            }
            LayoutKind::RuledBoard => {
                stroke_clipped(
                    surface,
                    node.rect,
                    tone::INK,
                    metrics.rule_thickness() * 2,
                    clip,
                );
            }
            LayoutKind::Cell(_, CellStyle::CrosswordBlock, _) => {
                fill_clipped(surface, node.rect, tone::INK, clip);
            }
            // A chess or draughts square is its field and nothing else, so the
            // squares meet edge to edge the way a printed board's do and the
            // board's own frame is the only line. A marked square, the one in
            // hand or either end of the last move, keeps its own field and
            // takes a heavy ink outline inside its edges, so the mark reads on
            // light and dark squares alike and never spills onto a neighbour.
            // On a colour panel a marked light square also takes the accent's
            // tint.
            LayoutKind::Cell(_, CellStyle::BoardLight, selected) => {
                let field = if selected {
                    palette.square_selected()
                } else {
                    Paint::Grey(tone::PAPER)
                };
                draw_square(surface, node.rect, field, selected, metrics, clip);
            }
            LayoutKind::Cell(_, CellStyle::Board, true) => {
                fill_clipped(surface, node.rect, tone::SURFACE, clip);
                stroke_clipped(
                    surface,
                    node.rect,
                    tone::INK,
                    metrics.rule_thickness(),
                    clip,
                );
            }
            LayoutKind::Cell(_, CellStyle::Board, false) => stroke_clipped(
                surface,
                node.rect,
                tone::RULE,
                metrics.rule_thickness(),
                clip,
            ),
            // A word game's tiles, printed the way a puzzle page prints them:
            // the right letter in the right place is a black square, a letter
            // in the word elsewhere is a grey square in a heavy rule, and a
            // letter that is not in the word sits faintly on paper inside a
            // lighter rule than an untried square, so it steps back.
            LayoutKind::Cell(_, CellStyle::Tile(cell_tone), selected) => {
                let rule = metrics.rule_thickness();
                match cell_tone {
                    CellTone::Solid => fill_clipped(surface, node.rect, tone::INK, clip),
                    CellTone::Shaded => {
                        fill_clipped(surface, node.rect, TILE_SHADE, clip);
                        stroke_clipped(surface, node.rect, tone::INK, rule * 2, clip);
                    }
                    CellTone::Faded => {
                        stroke_clipped(surface, node.rect, tone::RULE_LIGHT, rule, clip);
                    }
                    CellTone::Plain | CellTone::Struck => {
                        stroke_clipped(surface, node.rect, tone::RULE, rule, clip);
                    }
                }
                if selected && cell_tone != CellTone::Solid {
                    stroke_clipped(surface, node.rect, tone::INK, rule * 2, clip);
                }
            }
            // The key for a letter says what the board has learned about it,
            // in the same three amounts of ink, so the next guess can be
            // chosen from the keys alone. A letter that is not in the word
            // loses its field and keeps a hairline, so it still reads as a key
            // and can still be typed.
            LayoutKind::Cell(_, CellStyle::KeyTile(cell_tone), _) => {
                let radius = metrics.tenth_mm(BUTTON_RADIUS_TENTH_MM);
                match cell_tone {
                    CellTone::Solid => {
                        fill_rounded_clipped(surface, node.rect, radius, tone::INK, clip);
                    }
                    CellTone::Shaded => {
                        fill_rounded_clipped(surface, node.rect, radius, TILE_SHADE, clip);
                        stroke_rounded_clipped(
                            surface,
                            node.rect,
                            radius,
                            tone::INK,
                            metrics.rule_thickness() * 2,
                            clip,
                        );
                    }
                    CellTone::Faded => stroke_rounded_clipped(
                        surface,
                        node.rect,
                        radius,
                        tone::RULE_LIGHT,
                        metrics.rule_thickness(),
                        clip,
                    ),
                    CellTone::Plain | CellTone::Struck => {
                        fill_rounded_clipped(surface, node.rect, radius, tone::SURFACE, clip);
                    }
                }
            }
            LayoutKind::Cell(_, CellStyle::BoardDark, selected) => {
                draw_square(
                    surface,
                    node.rect,
                    palette.square_dark(),
                    selected,
                    metrics,
                    clip,
                );
            }
            LayoutKind::CheckeredFrame => {
                stroke_clipped(
                    surface,
                    node.rect,
                    tone::INK,
                    metrics.rule_thickness(),
                    clip,
                );
            }
            LayoutKind::Cell(_, CellStyle::BackgammonTop, _) => {
                draw_backgammon_point(surface, node.rect, true, metrics, palette, clip);
            }
            LayoutKind::Cell(_, CellStyle::BackgammonBottom, _) => {
                draw_backgammon_point(surface, node.rect, false, metrics, palette, clip);
            }
            LayoutKind::Cell(_, CellStyle::BackgammonPoint { from_top, dark }, _) => {
                draw_point_triangle(
                    surface,
                    node.rect,
                    from_top,
                    if dark {
                        palette.board_dark()
                    } else {
                        Paint::Grey(tone::PAPER)
                    },
                    metrics,
                    clip,
                );
            }
            LayoutKind::BackgammonFrame => draw_backgammon_frame(surface, node.rect, metrics, clip),
            LayoutKind::PointNumber(mark) => draw_point_number(surface, &node, mark, metrics, clip),
            LayoutKind::BackgammonStack(glyph, count, from_top) => {
                draw_backgammon_stack(surface, glyph, count, from_top, node.rect, clip);
            }
            LayoutKind::BackgammonBoard => draw_backgammon_board(surface, node.rect, metrics, clip),
            LayoutKind::MorrisBoard => draw_morris_board(surface, node.rect, metrics, clip),
            LayoutKind::SelectionRing => stroke_rounded_clipped(
                surface,
                node.rect,
                node.rect.width / 2,
                palette.emphasis(),
                metrics.rule_thickness() * 2,
                clip,
            ),
            // A key is the field it is printed on, with no rule at all. The
            // gaps between the keys separate them, which is how a keyboard has
            // always been read, and it takes forty-five outlines off the panel.
            // Nothing at all: the picture is the whole of it.
            LayoutKind::Cell(_, CellStyle::Plain, _) => {}
            LayoutKind::Cell(_, CellStyle::Key, selected) => {
                fill_rounded_clipped(
                    surface,
                    node.rect,
                    metrics.tenth_mm(BUTTON_RADIUS_TENTH_MM),
                    tone::SURFACE,
                    clip,
                );
                if selected {
                    stroke_rounded_clipped(
                        surface,
                        node.rect,
                        metrics.tenth_mm(BUTTON_RADIUS_TENTH_MM),
                        tone::INK,
                        metrics.button_border(),
                        clip,
                    );
                }
            }
            LayoutKind::Cell(_, style @ (CellStyle::Pad | CellStyle::EmptyPad), selected) => {
                let radius = metrics
                    .tenth_mm(PAD_RADIUS_TENTH_MM)
                    .min(node.rect.width / 9);
                let edge = metrics.tenth_mm(pad_border_tenth_mm()).max(1);
                let mut face = node.rect;
                if style == CellStyle::Pad {
                    fill_rounded_clipped(surface, face, radius, tone::RULE, clip);
                    face.height -= edge;
                }
                let fill = if selected { tone::INK } else { tone::PAPER };
                fill_rounded_clipped(surface, face, radius, fill, clip);
                let outline = if style == CellStyle::Pad {
                    tone::INK
                } else {
                    tone::RULE
                };
                stroke_rounded_clipped(surface, face, radius, outline, edge, clip);
            }
            LayoutKind::PadLabel(inverted, size, scale) => {
                let ink = if inverted { tone::PAPER } else { tone::INK };
                with_text_scale(scale, || {
                    draw_lines(
                        surface,
                        &node.text_lines,
                        node.rect.x,
                        node.rect.y,
                        size,
                        ink,
                        clip,
                    );
                    // A second impression adds weight without changing the interface face.
                    draw_lines(
                        surface,
                        &node.text_lines,
                        node.rect.x + 1,
                        node.rect.y,
                        size,
                        ink,
                        clip,
                    );
                });
            }
            LayoutKind::PencilNote(inverted) => {
                let size = [FontSize::Caption, FontSize::Terminal]
                    .into_iter()
                    .find(|size| size.line_height() * 2 / 3 <= node.rect.height)
                    .unwrap_or(FontSize::Terminal);
                draw_centered(
                    surface,
                    &node.text_lines,
                    node.rect,
                    size,
                    if inverted { tone::PAPER } else { tone::INK },
                    clip,
                );
            }
            LayoutKind::PencilEntry(inverted) | LayoutKind::PencilWrong(inverted) => {
                let (size, scale) = pencil::label_style(&node);
                with_text_scale(scale, || {
                    draw_centered(
                        surface,
                        &node.text_lines,
                        node.rect,
                        size,
                        if inverted {
                            tone::RULE_LIGHT
                        } else {
                            tone::MUTED
                        },
                        clip,
                    );
                });
                // Over the digit rather than under it: a grey digit set on
                // an ink stroke cut a pale notch out of the stroke, which read
                // as the digit having been written after the check.
                if matches!(node.kind, LayoutKind::PencilWrong(_)) {
                    draw_struck(
                        surface,
                        node.rect,
                        metrics.tenth_mm(STRUCK_WEIGHT_TENTH_MM),
                        0,
                        if inverted { tone::PAPER } else { tone::INK },
                        clip,
                    );
                }
            }
            LayoutKind::PencilNumber(inverted) => {
                let (size, scale) = pencil::label_style(&node);
                with_text_scale(scale, || {
                    draw_centered(
                        surface,
                        &node.text_lines,
                        node.rect,
                        size,
                        if inverted { tone::PAPER } else { tone::INK },
                        clip,
                    );
                });
            }
            LayoutKind::PencilMark(mark, selected, peer, box_mask) => {
                pencil::draw_mark(
                    surface,
                    node.rect,
                    mark,
                    pencil::MarkStyle {
                        selected,
                        peer,
                        box_mask,
                    },
                    metrics,
                    palette,
                    clip,
                );
            }
            LayoutKind::PencilEdge(state, vertical) => {
                pencil::draw_edge(surface, node.rect, state, vertical, metrics, clip);
            }
            LayoutKind::BoardMark(mark, locked) => {
                board::draw_mark(surface, node.rect, mark, locked, metrics, clip);
            }
            LayoutKind::BoardClueChip => {
                fill_rounded_clipped(
                    surface,
                    node.rect,
                    metrics.tenth_mm(BUTTON_RADIUS_TENTH_MM),
                    tone::SURFACE,
                    clip,
                );
                stroke_rounded_clipped(
                    surface,
                    node.rect,
                    metrics.tenth_mm(BUTTON_RADIUS_TENTH_MM),
                    tone::INK,
                    metrics.button_border(),
                    clip,
                );
            }
            LayoutKind::BoardClue => draw_centered(
                surface,
                &node.text_lines,
                node.rect,
                FontSize::Caption,
                tone::INK,
                clip,
            ),
            LayoutKind::CellLabel(board) => {
                // A short label on a board is a mark rather than a word: an X,
                // an O or a Sudoku digit is the content of the cell and should
                // fill it. A short label on a keyboard key is one letter among
                // several, and setting it larger than its neighbours is how a
                // row of `esc tab ctrl up down left right` came out with one
                // enormous `up` in the middle of it, and how a ten-key letter
                // row -- narrower per cell than the nine-key rows either side
                // of it, so taller than it is wide -- once came out bold and
                // oversized while every other row stayed put.
                //
                // So this is carried rather than read off the cell's own
                // rectangle: a board cell and a keyboard key can be the same
                // shape, and only the board's mark is meant to be the size of
                // the whole cell.
                let (size, scale) = if board {
                    board_label_style(&node)
                } else {
                    key_label_style(&node)
                };
                with_text_scale(scale, || {
                    draw_centered(surface, &node.text_lines, node.rect, size, tone::INK, clip);
                });
            }
            LayoutKind::ToneLabel(cell_tone, board) => {
                let (size, scale) = if board {
                    board_label_style(&node)
                } else {
                    key_label_style(&node)
                };
                let ink = match cell_tone {
                    CellTone::Solid => tone::PAPER,
                    CellTone::Faded => TILE_FADED_INK,
                    CellTone::Plain | CellTone::Shaded | CellTone::Struck => tone::INK,
                };
                with_text_scale(scale, || {
                    draw_centered(surface, &node.text_lines, node.rect, size, ink, clip);
                });
            }
            LayoutKind::Divider => fill_clipped(surface, node.rect, tone::RULE, clip),
            LayoutKind::RowRule => fill_clipped(surface, node.rect, tone::RULE_LIGHT, clip),
            // A grey track with the done part in ink, both a millimetre tall
            // and centred in the bar's two. It was a black outline the width of
            // the page with the fill butted against it, which on the panel was
            // a heavy black box louder than the title it sat under, and at a
            // few per cent read as an empty box rather than as progress.
            LayoutKind::Progress => {
                let value = node
                    .text_lines
                    .first()
                    .and_then(|value| value.parse::<i32>().ok())
                    .unwrap_or(0);
                let thickness = min(node.rect.height, metrics.tenth_mm(10));
                let track = Rect {
                    x: node.rect.x,
                    y: node.rect.y + (node.rect.height - thickness) / 2,
                    width: node.rect.width,
                    height: thickness,
                };
                fill_clipped(surface, track, tone::RULE, clip);
                fill_clipped(
                    surface,
                    Rect {
                        width: track.width.saturating_mul(value.clamp(0, 100)) / 100,
                        ..track
                    },
                    palette.emphasis(),
                    clip,
                );
            }

            LayoutKind::ColouredHeading(level, presentation) => {
                if let Some(wash) = presentation.background {
                    fill_colour_clipped(surface, node.rect, wash, clip);
                }
                for text in &node.text_lines {
                    draw_rich_text(
                        surface,
                        text,
                        node.rect,
                        FontSize::for_heading_level(level),
                        Face::Text,
                        presentation,
                        tone::INK,
                        clip,
                    );
                }
            }
            LayoutKind::Heading(level) => {
                let size = FontSize::for_heading_level(level);
                let mut y = node.rect.y;
                for line in &node.text_lines {
                    let x = if opening == Some(node.id) {
                        node.rect.x + (node.rect.width - measure_text(line, size).0).max(0) / 2
                    } else {
                        from_right::heading_x(line, node.rect, size)
                    };
                    draw_text(surface, line, x, y, size, tone::INK, clip);
                    y = y.saturating_add(size.line_height());
                }
            }
            LayoutKind::ColouredQuoteText(role, presentation) => {
                if let Some(wash) = presentation.background {
                    fill_colour_clipped(surface, node.rect, wash, clip);
                }
                for text in &node.text_lines {
                    draw_rich_text(
                        surface,
                        text,
                        node.rect,
                        role.size(),
                        role.face(prose),
                        presentation,
                        role.tone(),
                        clip,
                    );
                }
            }
            LayoutKind::Quote(depth, role) => {
                // One rule for every level, not one for the innermost. The
                // indent step is two millimetres, so between a reply and a
                // reply-to-a-reply there is otherwise nothing to see: on a
                // photograph of the real panel the two were indistinguishable.
                // Depth becomes something to count rather than to measure.
                let step = metrics.space(Space::Small);
                let thickness = metrics.rule_thickness();
                // A level the quote above also had carries on through the gap
                // between them; a level that starts here starts at this
                // quote's own top.
                let joined = quote_join[index];
                for back in 1..=i32::from(depth) {
                    // `back` counts outwards from this quote's own rule, so
                    // the level it draws, counted from the outermost, is
                    // depth - back + 1.
                    let level = i32::from(depth) - back + 1;
                    let top = match joined {
                        Some((bottom, above)) if i32::from(above) >= level => bottom,
                        _ => node.rect.y,
                    };
                    fill_clipped(
                        surface,
                        Rect {
                            x: node.rect.x - step * back,
                            y: top,
                            width: thickness,
                            height: node
                                .rect
                                .y
                                .saturating_add(node.rect.height)
                                .saturating_sub(top),
                        },
                        tone::RULE,
                        clip,
                    );
                }
                // A byline is quiet type with air above it, not a tinted
                // strip. Strips under every comment's name turned a thread
                // into a stack of grey bands, the heaviest thing on the page
                // marking the least important line of each comment. What
                // tells the name from the comment is that it is set smaller
                // and lighter, after a gap, which is how a printed letters
                // page sets who wrote each letter.
                let (left, top) = match role {
                    QuoteRole::Byline => (0, metrics.space(Space::Tight)),
                    // The same grey as a key on the keyboard, and the same
                    // corners as a button, so the panel reads as part of this
                    // interface rather than as a picture of a terminal.
                    QuoteRole::Command => {
                        fill_rounded_clipped(
                            surface,
                            node.rect,
                            metrics.tenth_mm(BUTTON_RADIUS_TENTH_MM),
                            tone::SURFACE,
                            clip,
                        );
                        command_inset(metrics)
                    }
                    QuoteRole::Body => (0, 0),
                };
                draw_lines_in(
                    surface,
                    &node.text_lines,
                    node.rect.x + left,
                    node.rect.y + top,
                    role.size(),
                    role.face(prose),
                    role.tone(),
                    clip,
                );
            }
            // The face the layout wrapped these lines in, never a default.
            // Measuring in one face and drawing in another is what puts a line
            // past the margin it was fitted to.
            // Never in the prose face, even inside a reading screen: this is a
            // caption on the page, not part of the page.
            LayoutKind::Secondary => draw_lines(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Note,
                tone::MUTED,
                clip,
            ),
            // Title, hairline, count: one node, because the three are one
            // thing and splitting them would let a repaint move the rule
            // without the words it belongs to.
            LayoutKind::Section => {
                let size = FontSize::Caption;
                let thickness = metrics.rule_thickness();
                let gap = metrics.space(Space::Tight);
                let title = node.text_lines.first().map_or("", String::as_str);
                let title_width = min(measure_text(title, size).0, node.rect.width);
                draw_text(
                    surface,
                    title,
                    node.rect.x,
                    node.rect.y,
                    size,
                    tone::MUTED,
                    clip,
                );
                let right = node.rect.x.saturating_add(node.rect.width);
                let rule_end = match node.text_lines.get(1) {
                    Some(value) => {
                        let value_width = min(measure_text(value, size).0, node.rect.width);
                        draw_text(
                            surface,
                            value,
                            right.saturating_sub(value_width),
                            node.rect.y,
                            size,
                            tone::MUTED,
                            clip,
                        );
                        right.saturating_sub(value_width).saturating_sub(gap)
                    }
                    None => right,
                };
                // Along the middle of the letters, which is where a rule beside
                // type belongs. Sitting it on the baseline turns the title into
                // something underlined.
                let rule_start = node.rect.x.saturating_add(title_width).saturating_add(gap);
                // Two parallel hairlines a few millimetres apart read as a
                // printing fault, not as structure: the bar's rule already
                // says where the page begins, so the first section under it
                // is set off by its title alone. Sections further down keep
                // theirs. Drawing only; the section keeps its room.
                let opens_page = !legacy_typography()
                    && bar_foot.is_some_and(|foot| {
                        node.rect.y.saturating_sub(foot)
                            <= metrics.tenth_mm(SECTION_UNDER_BAR_TENTH_MM)
                    });
                if rule_end > rule_start && !opens_page {
                    fill_clipped(
                        surface,
                        Rect {
                            x: rule_start,
                            y: node
                                .rect
                                .y
                                .saturating_add(size.line_height() / 2)
                                .saturating_sub(thickness / 2),
                            width: rule_end.saturating_sub(rule_start),
                            height: thickness,
                        },
                        tone::RULE,
                        clip,
                    );
                }
            }
            // The words are already on the panel: the paragraph drew them.
            // What a link adds is the one mark that has meant "this goes
            // somewhere" since long before anybody put it on a screen. Set
            // clear of the descenders rather than through them, and a rule
            // thick, because a single pixel at this density is not there.
            LayoutKind::QuietLink(_) => {}
            LayoutKind::InlineLink(_) => {
                let thickness = metrics.rule_thickness();
                let baseline = node
                    .rect
                    .y
                    .saturating_add(FontSize::Body.line_height_in(prose))
                    .saturating_sub(thickness.saturating_mul(2));
                fill_clipped(
                    surface,
                    Rect {
                        x: node.rect.x,
                        y: baseline,
                        width: node.rect.width,
                        height: thickness,
                    },
                    tone::INK,
                    clip,
                );
            }
            LayoutKind::Text | LayoutKind::PagedList => draw_lines_in(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Body,
                prose,
                tone::INK,
                clip,
            ),
            LayoutKind::Initial { cap, baseline } => {
                if let Some(text) = node.text_lines.first() {
                    with_typesetter(prose, |typesetter| {
                        typesetter.draw_initial(
                            text,
                            node.rect.x,
                            node.rect.y.saturating_add(baseline),
                            prose,
                            cap,
                            &mut |x, y, coverage| {
                                if coverage > 0 && clip.contains(x, y) {
                                    surface.blend(x, y, tone::INK, coverage);
                                }
                            },
                        );
                    });
                }
            }
            LayoutKind::JustifiedText(style, extra) => {
                if let Some(text) = node.text_lines.first() {
                    if style.highlighted {
                        fill_clipped(
                            surface,
                            sweep::highlight_band(node.rect, prose),
                            scheme::highlight(palette.highlight(style.tint)),
                            clip,
                        );
                    }
                    let mut start = 0;
                    for word in text.split(' ') {
                        let x = node
                            .rect
                            .x
                            .saturating_add(measure_run_in(
                                &text[..start],
                                FontSize::Body,
                                prose,
                                style,
                            ))
                            .saturating_add(word_shift(text, start, extra));
                        let width = measure_run_in(word, FontSize::Body, prose, style);
                        draw_rich_text(
                            surface,
                            word,
                            Rect {
                                x,
                                width,
                                ..node.rect
                            },
                            FontSize::Body,
                            prose,
                            style,
                            if style.muted { tone::MUTED } else { tone::INK },
                            clip,
                        );
                        start += word.len() + 1;
                    }
                }
            }
            LayoutKind::RichText(presentation) => {
                if let Some(text) = node.text_lines.first() {
                    if presentation.highlighted {
                        fill_clipped(
                            surface,
                            sweep::highlight_band(node.rect, prose),
                            scheme::highlight(palette.highlight(presentation.tint)),
                            clip,
                        );
                    }
                    // The wash goes down before the glyphs, so an authored
                    // background sits behind the words rather than over them,
                    // and a run that carries both a wash and the reader's
                    // highlight keeps the authored one on top: it is what the
                    // page asked for, the highlight is what the reader did.
                    if let Some(wash) = presentation.background {
                        fill_colour_clipped(surface, node.rect, wash, clip);
                    }
                    draw_rich_text(
                        surface,
                        text,
                        node.rect,
                        FontSize::Body,
                        if presentation.code { Face::Mono } else { prose },
                        presentation,
                        if presentation.muted {
                            tone::MUTED
                        } else {
                            tone::INK
                        },
                        clip,
                    );
                }
            }
            // The bars themselves are only a background. Drawing them as
            // separate nodes is what lets a tab switch repaint the content
            // area and two small bands instead of the entire panel.
            // The bar wears the application's colour on a panel that has
            // one, with its title and controls still in ink on it; the bottom
            // bar stays paper, because two coloured bands would frame every
            // screen in the same colour and the content between them would
            // be the quietest thing on the panel.
            LayoutKind::TopBar => {
                // Only a bar called up over the page can cut through a line:
                // everywhere else the page starts below it. A line that
                // merely starts at its foot was not cut, and is left whole.
                // The row above the foot is still the page's here, since the
                // page is painted before the bar; when this repaint did not
                // draw that row, the layout says instead.
                let cut = covers_page
                    && cut_top.is_some_and(|top| bar_cuts_a_line(surface, top, clip, straddled));
                fill_clipped(surface, node.rect, palette.bar(), clip);
                if cut {
                    cover_cut_line(surface, node.rect, metrics, prose, clip);
                }
            }
            LayoutKind::BarRule if browser => fill_clipped(
                surface,
                Rect {
                    height: (node.rect.height + 1) / 2,
                    ..node.rect
                },
                tone::RULE_LIGHT,
                clip,
            ),
            LayoutKind::BarRule => match palette.bar_rule() {
                Some(accent) => {
                    fill_clipped(surface, bar_accent_rect(node.rect, metrics), accent, clip);
                }
                None => fill_clipped(surface, node.rect, tone::RULE, clip),
            },
            LayoutKind::NavBar => fill_clipped(surface, node.rect, tone::PAPER, clip),
            // Paper, not surface. The band is the quietest thing on the panel
            // and a tinted strip across the top of every screen is a permanent
            // horizontal line the eye has to learn to ignore.
            LayoutKind::StatusBand => fill_clipped(surface, node.rect, tone::PAPER, clip),
            // The one string on the panel that changes while its neighbours
            // stay, so its digits go on a fixed advance and it counts without
            // stepping sideways.
            LayoutKind::StatusClock => draw_figures_crisp(
                surface,
                node.text_lines.first().map_or("", String::as_str),
                node.rect.x,
                node.rect.y + (node.rect.height - FontSize::Caption.line_height()) / 2,
                clip,
            ),
            LayoutKind::StatusMark(mark) => {
                draw_status_mark(surface, mark, node.rect, metrics, palette, clip);
            }
            LayoutKind::TopBarTitle => with_bar_title(chrome, prose, || {
                draw_lines(
                    surface,
                    &node.text_lines,
                    node.rect.x,
                    node.rect.y,
                    BAR_TITLE,
                    tone::INK,
                    clip,
                );
            }),
            LayoutKind::Back if browser => draw_vector(
                surface,
                &vector::back_arrow(),
                mark(node.rect),
                clip,
                tone::INK,
            ),
            LayoutKind::Back => {
                let rect = node.rect;
                draw_back_arrow(
                    surface,
                    Rect {
                        width: rect.height,
                        ..rect
                    },
                    clip,
                );
                if let Some(label) = node.text_lines.first() {
                    draw_text(
                        surface,
                        label,
                        rect.x + rect.height,
                        rect.y + (rect.height - FontSize::Body.line_height()) / 2,
                        FontSize::Body,
                        tone::INK,
                        clip,
                    );
                }
            }
            // A picture in the bar, drawn from the same geometry as every other
            // icon so it cannot arrive as a low-contrast bitmap that vanishes
            // on a grey panel.
            // Small, and drawn at half weight of a control, because it is the
            // way out of the panel rather than the thing the panel is for.
            LayoutKind::OverlayClose => {
                let side = min(node.rect.width, node.rect.height) / 2;
                draw_vector(
                    surface,
                    &vector::shapes(Glyph::Close),
                    Rect {
                        x: node.rect.x + (node.rect.width - side) / 2,
                        y: node.rect.y + (node.rect.height - side) / 2,
                        width: side,
                        height: side,
                    },
                    clip,
                    tone::INK,
                );
            }
            LayoutKind::SplashGlyph(glyph) => {
                draw_vector(
                    surface,
                    &vector::shapes(glyph),
                    node.rect,
                    clip,
                    palette.app_mark(),
                );
            }
            LayoutKind::SplashTitle => draw_centered(
                surface,
                &node.text_lines,
                node.rect,
                FontSize::Title,
                tone::INK,
                clip,
            ),
            // Muted, so the name is the thing read first. On a panel with no
            // colour, weight is the only hierarchy there is.
            LayoutKind::SplashText => draw_centered(
                surface,
                &node.text_lines,
                node.rect,
                FontSize::Body,
                tone::MUTED,
                clip,
            ),
            LayoutKind::BarGlyph(_, glyph) if browser => {
                draw_vector(
                    surface,
                    &vector::browser_mark(glyph),
                    mark(node.rect),
                    clip,
                    tone::INK,
                );
            }
            LayoutKind::BarGlyph(_, glyph) => {
                draw_vector(
                    surface,
                    &vector::shapes(glyph),
                    bar_mark(node.rect),
                    clip,
                    tone::INK,
                );
            }
            LayoutKind::BarAction(_) => draw_centered(
                surface,
                &node.text_lines,
                node.rect,
                if FontSize::Body.line_height() <= node.rect.height {
                    FontSize::Body
                } else {
                    FontSize::Caption
                },
                tone::INK,
                clip,
            ),
            LayoutKind::NavDestination(_, glyph) => {
                draw_nav_label(
                    surface,
                    &node.text_lines,
                    node.rect,
                    metrics,
                    NavLabel::Destination,
                    glyph,
                    palette,
                    clip,
                );
            }
            LayoutKind::NavDestinationSelected(_, glyph) => {
                draw_nav_label(
                    surface,
                    &node.text_lines,
                    node.rect,
                    metrics,
                    NavLabel::Selected,
                    glyph,
                    palette,
                    clip,
                );
            }
            LayoutKind::ActionBarEntry(_, glyph) => {
                draw_nav_label(
                    surface,
                    &node.text_lines,
                    node.rect,
                    metrics,
                    NavLabel::Action,
                    glyph,
                    palette,
                    clip,
                );
            }
            LayoutKind::Tile(..) if legacy_typography() => stroke_clipped(
                surface,
                node.rect,
                tone::RULE,
                metrics.rule_thickness(),
                clip,
            ),
            LayoutKind::Tile(..) => {}
            LayoutKind::TileOutline(state) => stroke_rounded_clipped(
                surface,
                node.rect,
                metrics.tenth_mm(15),
                if state == ControlState::Enabled {
                    tone::RULE
                } else {
                    tone::RULE_LIGHT
                },
                metrics.hairline(),
                clip,
            ),
            // The tap target itself draws nothing. A hairline between rows is
            // enough separation, and a box around each one would add weight
            // that a list of several entries cannot carry.
            LayoutKind::Row(_) => {}
            LayoutKind::RowTitle => draw_lines_in(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Body,
                prose,
                tone::INK,
                clip,
            ),
            LayoutKind::RowTitleDone => draw_struck_lines(
                surface,
                &node.text_lines,
                node.rect,
                metrics,
                FontSize::Body,
                prose,
                clip,
            ),
            LayoutKind::RowSummary => draw_lines(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Caption,
                tone::MUTED,
                clip,
            ),
            LayoutKind::RowLead(lead) => draw_row_lead(surface, lead, node.rect, pictures, clip),
            // Inset from the finger-wide target it sits in, so the mark is the
            // size of a mark and the thing you press is the size of a finger.
            LayoutKind::RowMenu(_) => {
                let inset = node.rect.width / 4;
                draw_glyph_icon_in(
                    surface,
                    Glyph::MoreVertical,
                    Rect {
                        x: node.rect.x + inset,
                        y: node.rect.y + (node.rect.height - node.rect.width) / 2 + inset,
                        width: node.rect.width - inset * 2,
                        height: node.rect.width - inset * 2,
                    },
                    clip,
                    tone::MUTED,
                );
            }
            LayoutKind::InlineGlyph(Glyph::LegalPoint, _) => {
                draw_glyph_icon_in(surface, Glyph::LegalPoint, node.rect, clip, tone::MUTED);
            }
            LayoutKind::TileGlyph(Glyph::BlackDraughtsKing)
            | LayoutKind::InlineGlyph(Glyph::BlackDraughtsKing, false) => {
                draw_glyph_icon(surface, Glyph::BlackDraughtsKing, node.rect, clip);
                draw_vector(surface, &vector::king_inlay(), node.rect, clip, tone::PAPER);
            }
            LayoutKind::TileGlyph(glyph) => {
                draw_glyph_icon_painted(surface, glyph, node.rect, clip, palette.app_mark());
            }
            LayoutKind::InlineGlyph(glyph, false) => {
                draw_glyph_icon(surface, glyph, node.rect, clip);
            }
            LayoutKind::InlineGlyph(glyph, true) => {
                draw_glyph_icon_in(surface, glyph, node.rect, clip, tone::PAPER);
            }
            LayoutKind::HeldGlyph(glyph) => {
                let shapes = vector::held(glyph).unwrap_or_else(|| vector::shapes(glyph));
                draw_vector(surface, &shapes, node.rect, clip, tone::INK);
            }
            LayoutKind::TileGlyphMuted(glyph) => {
                draw_glyph_icon_in(surface, glyph, node.rect, clip, tone::MUTED);
            }
            // Bare, because a formula is part of a sentence and a rule round
            // one would read as a box drawn in the middle of the words.
            LayoutKind::Picture(handle) => {
                if let Some(pixels) = pictures.get(handle) {
                    draw_picture(surface, node.rect, pixels, clip);
                    if !scheme::is_ink_drawing(pixels, node.rect, surface.height) {
                        scheme::keep(node.rect);
                    }
                }
            }
            // Outlined, because a cover or a plate with pale edges on white
            // paper has no boundary at all and reads as text floating in
            // space.
            LayoutKind::FramedPicture(handle) => {
                if let Some(pixels) = pictures.get(handle) {
                    draw_picture(surface, node.rect, pixels, clip);
                    scheme::keep(node.rect);
                }
                stroke_clipped(
                    surface,
                    node.rect,
                    tone::RULE,
                    metrics.rule_thickness(),
                    clip,
                );
            }
            LayoutKind::TileLabel => draw_centered(
                surface,
                &node.text_lines,
                node.rect,
                tile_label_size(node.rect, node.text_lines.len(), !legacy_typography()),
                tone::INK,
                clip,
            ),
            LayoutKind::TileLabelMuted => draw_centered(
                surface,
                &node.text_lines,
                node.rect,
                tile_label_size(node.rect, node.text_lines.len(), true),
                tone::MUTED,
                clip,
            ),
            LayoutKind::CoverTitle | LayoutKind::CoverByline => draw_lines(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Caption,
                if node.kind == LayoutKind::CoverTitle {
                    tone::INK
                } else {
                    tone::MUTED
                },
                clip,
            ),
            LayoutKind::TileSubtitle => draw_centered(
                surface,
                &node.text_lines,
                node.rect,
                FontSize::Caption,
                tone::MUTED,
                clip,
            ),
            LayoutKind::TileValue => {
                let text = node.text_lines.first().map_or("", String::as_str);
                let width = figures_width(text, FontSize::Caption, Face::Text);
                draw_figures(
                    surface,
                    text,
                    node.rect.x + node.rect.width.saturating_sub(width),
                    node.rect.y,
                    FontSize::Caption,
                    Face::Text,
                    tone::MUTED,
                    clip,
                );
            }
            LayoutKind::SectionLink(_) => {
                let text = node.text_lines.first().map_or("", String::as_str);
                let width = measure_text(text, FontSize::Caption).0;
                draw_text(
                    surface,
                    text,
                    node.rect.x + node.rect.width.saturating_sub(width),
                    node.rect.y + (node.rect.height - FontSize::Caption.line_height()) / 2,
                    FontSize::Caption,
                    tone::INK,
                    clip,
                );
            }
            // Paper first, then the border, then the mark. The corner a chip
            // sits in is very often a cover, and a tick drawn straight onto a
            // dark cover is a tick nobody can see.
            LayoutKind::TileState(TileState::Busy) => {
                fill_clipped(surface, node.rect, tone::PAPER, clip);
                stroke_clipped(
                    surface,
                    node.rect,
                    tone::RULE,
                    metrics.rule_thickness(),
                    clip,
                );
                let dot = max_i32(2, node.rect.width / 3);
                fill_clipped(
                    surface,
                    Rect {
                        x: node.rect.x + (node.rect.width - dot) / 2,
                        y: node.rect.y + (node.rect.height - dot) / 2,
                        width: dot,
                        height: dot,
                    },
                    tone::INK,
                    clip,
                );
            }
            LayoutKind::TileState(state) => {
                if let Some(glyph) = state.glyph() {
                    fill_clipped(surface, node.rect, tone::PAPER, clip);
                    stroke_clipped(
                        surface,
                        node.rect,
                        tone::RULE,
                        metrics.rule_thickness(),
                        clip,
                    );
                    let inset = metrics.rule_thickness() * 2;
                    draw_glyph_icon(
                        surface,
                        glyph,
                        Rect {
                            x: node.rect.x + inset,
                            y: node.rect.y + inset,
                            width: max_i32(1, node.rect.width - inset * 2),
                            height: max_i32(1, node.rect.height - inset * 2),
                        },
                        clip,
                    );
                }
            }
            LayoutKind::TileBadge => {
                fill_clipped(surface, node.rect, tone::PAPER, clip);
                stroke_clipped(
                    surface,
                    node.rect,
                    tone::RULE,
                    metrics.rule_thickness(),
                    clip,
                );
                draw_centered(
                    surface,
                    &node.text_lines,
                    node.rect,
                    FontSize::Caption,
                    tone::INK,
                    clip,
                );
            }
            LayoutKind::ChoicePrompt => draw_lines(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Body,
                tone::INK,
                clip,
            ),
            // The two ends carry a picture and nothing else at all: no word,
            // no outline and no field. A minus and a plus either side of a
            // reading are already a stepper on every device ever made, and
            // drawing a box round each of them turns a quiet line into two
            // more things to look at. The target stays a full touch target
            // whatever the picture inside it measures.
            LayoutKind::StepperControl(_, state, glyph) => {
                let tone = if state.is_enabled() {
                    tone::INK
                } else {
                    tone::RULE
                };
                let size = if browser_popup {
                    browser_controls::mark(node.rect, metrics).width
                } else {
                    FontSize::Heading.line_height()
                };
                draw_glyph_icon_in(
                    surface,
                    glyph,
                    Rect {
                        x: node.rect.x + (node.rect.width - size) / 2,
                        y: node.rect.y + (node.rect.height - size) / 2,
                        width: size,
                        height: size,
                    },
                    clip,
                    tone,
                );
            }
            // Centred between the two controls, because a reading that sits
            // against one of them reads as a label for that control.
            LayoutKind::StepperValue => {
                let (measured, _) = measure_text(
                    node.text_lines.first().map_or("", String::as_str),
                    FontSize::Body,
                );
                draw_lines(
                    surface,
                    &node.text_lines,
                    node.rect.x + max(0, (node.rect.width - measured) / 2),
                    node.rect.y + (node.rect.height - FontSize::Body.line_height()) / 2,
                    FontSize::Body,
                    tone::INK,
                    clip,
                );
            }
            // A hairline track rather than an outlined bar: it says where in
            // the range the value sits and is not itself a control, so it must
            // not carry as much ink as the two things that are.
            LayoutKind::StepperTrack(fill) => {
                let track = if browser_popup {
                    Rect {
                        height: metrics.rule_thickness(),
                        ..node.rect
                    }
                } else {
                    node.rect
                };
                fill_clipped(surface, track, tone::RULE, clip);
                fill_clipped(
                    surface,
                    Rect {
                        width: track.width.saturating_mul(min(100, i32::from(fill))) / 100,
                        ..track
                    },
                    tone::INK,
                    clip,
                );
            }
            LayoutKind::ChoiceOption(_, chosen) => {
                stroke_rounded_clipped(
                    surface,
                    node.rect,
                    metrics.tenth_mm(BUTTON_RADIUS_TENTH_MM),
                    tone::INK,
                    metrics.rule_thickness(),
                    clip,
                );
                let inset = metrics.space(Space::Small);
                draw_lines(
                    surface,
                    &node.text_lines,
                    node.rect.x + inset,
                    node.rect.y + (node.rect.height - FontSize::Body.line_height()) / 2,
                    FontSize::Body,
                    tone::INK,
                    clip,
                );
                // The answer already given is marked at the far end, drawn
                // from the icon atlas so it exists on every device whatever
                // the installed face happens to contain.
                if chosen {
                    let size = FontSize::Body.line_height();
                    draw_glyph_icon(
                        surface,
                        Glyph::Check,
                        Rect {
                            x: node.rect.x + node.rect.width - inset - size,
                            y: node.rect.y + (node.rect.height - size) / 2,
                            width: size,
                            height: size,
                        },
                        clip,
                    );
                }
            }
            // Outlined in a lighter tone and set in muted ink, so the escape
            // hatch reads as secondary to the options above it.
            LayoutKind::ChoiceFreeform(_) => {
                stroke_rounded_clipped(
                    surface,
                    node.rect,
                    metrics.tenth_mm(BUTTON_RADIUS_TENTH_MM),
                    tone::RULE,
                    metrics.rule_thickness(),
                    clip,
                );
                let inset = metrics.space(Space::Small);
                draw_lines(
                    surface,
                    &node.text_lines,
                    node.rect.x + inset,
                    node.rect.y + (node.rect.height - FontSize::Body.line_height()) / 2,
                    FontSize::Body,
                    tone::MUTED,
                    clip,
                );
            }
            LayoutKind::Banner(level) => {
                let padding = metrics.space(Space::Small);
                let line = FontSize::Body.line_height();
                let mark = banner_mark_column(level, metrics);
                if typography() >= Typography::Fine {
                    // One shape for every level: the quiet surface, rounded
                    // like the buttons beside it, with the level's mark ahead
                    // of the words in [`LayoutKind::BannerWords`]. The levels
                    // used to be three different objects, a black bar down
                    // one edge, a box ruled in ink and a plain grey field,
                    // which on one panel read as three components rather than
                    // one speaking at three volumes.
                    fill_rounded_clipped(
                        surface,
                        node.rect,
                        metrics.tenth_mm(BUTTON_RADIUS_TENTH_MM),
                        palette.banner(level),
                        clip,
                    );
                } else {
                    // As an application at an older protocol measured it: no
                    // mark column for info or attention, so attention keeps
                    // the bar down its leading edge that tells it from info.
                    fill_clipped(surface, node.rect, palette.banner(level), clip);
                    let mut text_x = node.rect.x + padding;
                    if mark > 0 {
                        draw_vector(
                            surface,
                            &banner_mark(level),
                            Rect {
                                x: text_x,
                                y: node.rect.y + padding,
                                width: line,
                                height: line,
                            },
                            clip,
                            tone::INK,
                        );
                        text_x = text_x.saturating_add(mark);
                    }
                    if level == BannerLevel::Attention {
                        let bar = metrics.rule_thickness() * 3;
                        fill_clipped(
                            surface,
                            Rect {
                                width: bar,
                                ..node.rect
                            },
                            palette.banner_edge(),
                            clip,
                        );
                        text_x = text_x.saturating_add(bar);
                    }
                    draw_lines(
                        surface,
                        &node.text_lines,
                        text_x,
                        node.rect.y + padding,
                        FontSize::Body,
                        tone::INK,
                        clip,
                    );
                }
            }
            LayoutKind::BannerWords(level, marked) => {
                let line = FontSize::Body.line_height();
                let mut text_x = node.rect.x;
                if marked {
                    draw_vector(
                        surface,
                        &banner_mark(level),
                        Rect {
                            x: text_x,
                            y: node.rect.y,
                            width: line,
                            height: line,
                        },
                        clip,
                        if level == BannerLevel::Attention {
                            palette.banner_edge()
                        } else {
                            Paint::Grey(tone::INK)
                        },
                    );
                    text_x = text_x.saturating_add(notice_column(metrics));
                } else if level == BannerLevel::Attention && palette.colour() {
                    // If the triangle would cost another line, use the margin.
                    let width = metrics.rule_thickness() * 3;
                    fill_clipped(
                        surface,
                        Rect {
                            x: text_x - metrics.space(Space::Small),
                            width,
                            ..node.rect
                        },
                        palette.banner_edge(),
                        clip,
                    );
                }
                draw_lines(
                    surface,
                    &node.text_lines,
                    text_x,
                    node.rect.y,
                    FontSize::Body,
                    tone::INK,
                    clip,
                );
            }
            LayoutKind::Skeleton => {
                let count = node
                    .text_lines
                    .first()
                    .and_then(|value| value.parse::<i32>().ok())
                    .unwrap_or(1);
                // Drawn in the shape of the rows it stands in for: a mark in
                // the glyph column, a title, and a shorter line under it. The
                // columns are the `Node::Rows` arm's own.
                let padding = metrics.space(Space::Small);
                let band = skeleton_band(metrics);
                let icon = row_mark_column(metrics);
                let text_x = node.rect.x + icon + padding;
                let text_width = max(1, node.rect.width - icon - padding * 2);
                let lead = min(icon, metrics.tenth_mm(FontSize::Body.tenth_mm() * 6 / 5));
                let title_line = FontSize::Body.line_height();
                let under_line = FontSize::Caption.line_height();
                let title_bar = max(1, title_line - metrics.tenth_mm(14));
                let under_bar = max(1, under_line - metrics.tenth_mm(12));
                for index in 0..count {
                    let top = node.rect.y + index * (band + skeleton_gap(metrics));
                    let text_y = top + (band - title_line - under_line) / 2;
                    fill_clipped(
                        surface,
                        Rect {
                            x: node.rect.x + (icon - lead) / 2,
                            y: top + (band - lead) / 2,
                            width: lead,
                            height: lead,
                        },
                        tone::SURFACE,
                        clip,
                    );
                    let slot = index as usize % SKELETON_TITLE_WIDTHS.len();
                    fill_clipped(
                        surface,
                        Rect {
                            x: text_x,
                            y: text_y,
                            width: max(1, text_width * SKELETON_TITLE_WIDTHS[slot] / 100),
                            height: title_bar,
                        },
                        tone::SURFACE,
                        clip,
                    );
                    fill_clipped(
                        surface,
                        Rect {
                            x: text_x,
                            y: text_y + title_line,
                            width: max(1, text_width * SKELETON_UNDER_WIDTHS[slot] / 100),
                            height: under_bar,
                        },
                        tone::SURFACE,
                        clip,
                    );
                }
            }
            LayoutKind::ActivityLabel => draw_lines(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Body,
                tone::INK,
                clip,
            ),
            LayoutKind::ActivityProgress => {
                stroke_clipped(
                    surface,
                    node.rect,
                    tone::RULE,
                    metrics.rule_thickness(),
                    clip,
                );
                let value = node
                    .text_lines
                    .first()
                    .and_then(|value| value.parse::<i32>().ok())
                    .unwrap_or(0);
                fill_clipped(
                    surface,
                    Rect {
                        x: node.rect.x + 2,
                        y: node.rect.y + 2,
                        width: node.rect.width.saturating_sub(4) * min(100, value) / 100,
                        height: max(0, node.rect.height - 4),
                    },
                    tone::INK,
                    clip,
                );
            }
            LayoutKind::Spacer => {}
            LayoutKind::TerminalField(look) => {
                scheme::keep(node.rect);
                fill_clipped(surface, node.rect, palette.terminal_field(look), clip);
            }
            LayoutKind::TerminalGrid => {
                let (_, cell_height) = terminal_cell();
                let mut line_y = node.rect.y;
                for line in &node.text_lines {
                    draw_terminal_line(
                        surface,
                        line,
                        node.rect.x,
                        line_y,
                        Paint::Grey(terminal_ink),
                        Paint::Grey(terminal_ink),
                        false,
                        clip,
                    );
                    line_y = line_y.saturating_add(cell_height);
                }
            }
            LayoutKind::TerminalRun(style) => {
                let paint = terminal_cells::resolve(
                    style,
                    palette.colour(),
                    Paint::Grey(terminal_ink),
                    terminal_field,
                );
                if let Some(field) = paint.field {
                    fill_clipped(surface, node.rect, field, clip);
                }
                if let Some(line) = node.text_lines.first() {
                    draw_terminal_line(
                        surface,
                        line,
                        node.rect.x,
                        node.rect.y,
                        paint.ink,
                        paint.solid,
                        style.has(TerminalStyle::BOLD),
                        clip,
                    );
                }
                if style.has(TerminalStyle::UNDERLINE) {
                    let weight = (node.rect.height / 14).max(1);
                    fill_clipped(
                        surface,
                        Rect {
                            x: node.rect.x,
                            y: node.rect.y + node.rect.height - weight * 3,
                            width: node.rect.width,
                            height: weight,
                        },
                        paint.ink,
                        clip,
                    );
                }
            }
            LayoutKind::TerminalCursor => {
                // A block, not an underline or a bar. There is no blink to
                // draw attention with, so the cursor has to be found by shape
                // alone, and inversion is the only thing on this panel that is
                // unmistakable at a glance.
                // On a dark field the block is paper, so it is still the one
                // cell that is not like the others.
                fill_clipped(surface, node.rect, terminal_paper, clip);
                if let Some(under) = node.text_lines.first() {
                    draw_terminal_line(
                        surface,
                        under,
                        node.rect.x,
                        node.rect.y,
                        Paint::Grey(terminal_ink_under_cursor),
                        Paint::Grey(terminal_ink_under_cursor),
                        false,
                        clip,
                    );
                }
            }
            // Nothing. The row is the target; its words and its switch are
            // the nodes that follow it.
            LayoutKind::Toggle(..) => {}
            LayoutKind::ToggleLabel(state) => draw_lines(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Body,
                if state.is_enabled() {
                    tone::INK
                } else {
                    tone::MUTED
                },
                clip,
            ),
            LayoutKind::ToggleSwitch(on, state) => {
                draw_toggle_switch(
                    surface,
                    toggle_track(node.rect, metrics),
                    on,
                    state,
                    metrics,
                    palette,
                    clip,
                );
            }
            LayoutKind::RowCheck(state) => {
                draw_check_box(surface, node.rect, state, metrics, palette, clip);
            }
            LayoutKind::RowButton(_) => draw_text_action(surface, &node, metrics, clip),
            // Reversed out of ink: the one small thing on a row that has to
            // be seen before the row is read, and small enough that inverting
            // it costs a refresh the size of a fingernail.
            LayoutKind::TileCount | LayoutKind::RowBadge => {
                fill_rounded_clipped(surface, node.rect, node.rect.height / 2, tone::INK, clip);
                draw_centered(
                    surface,
                    &node.text_lines,
                    node.rect,
                    FontSize::Caption,
                    tone::PAPER,
                    clip,
                );
            }
            LayoutKind::FieldLabel => draw_lines(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Caption,
                tone::INK,
                clip,
            ),
            // A hint is muted, an error is ink: the same line, saying
            // something the reader has to act on.
            LayoutKind::FieldNote(error) => draw_lines(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Caption,
                if error { tone::INK } else { tone::MUTED },
                clip,
            ),
            LayoutKind::FieldSecret(count) => {
                let (dot, gap) = secret_dot(metrics);
                let top = node.rect.y + (node.rect.height - dot) / 2;
                for index in 0..i32::from(count) {
                    fill_rounded_clipped(
                        surface,
                        Rect {
                            x: node.rect.x + index * (dot + gap),
                            y: top,
                            width: dot,
                            height: dot,
                        },
                        dot / 2,
                        tone::INK,
                        clip,
                    );
                }
            }
            LayoutKind::BannerAction(_) => draw_text_action(surface, &node, metrics, clip),
            // The quiet surface the banner uses, so the bar reads as a strip
            // of tools laid over the list rather than one more row of it.
            LayoutKind::SelectionBar => {
                fill_rounded_clipped(
                    surface,
                    node.rect,
                    metrics.tenth_mm(BUTTON_RADIUS_TENTH_MM),
                    tone::SURFACE,
                    clip,
                );
                draw_lines(
                    surface,
                    &node.text_lines,
                    node.rect.x + metrics.space(Space::Small),
                    node.rect.y + (node.rect.height - FontSize::Body.line_height()) / 2,
                    FontSize::Body,
                    tone::INK,
                    clip,
                );
            }
            // A hairline before each verb, inset from the bar's edges, which
            // is all it takes to show where one target ends and the next
            // begins without boxing each of them.
            LayoutKind::SelectionAction(_) => {
                let inset = metrics.space(Space::Small);
                fill_clipped(
                    surface,
                    Rect {
                        x: node.rect.x,
                        y: node.rect.y + inset,
                        width: metrics.rule_thickness(),
                        height: max(1, node.rect.height - inset * 2),
                    },
                    tone::RULE,
                    clip,
                );
                draw_centered(
                    surface,
                    &node.text_lines,
                    node.rect,
                    FontSize::Body,
                    tone::INK,
                    clip,
                );
            }
            // A ring in the lead column, filled when the option is the answer
            // already given. The ring is drawn on every row, so the list says
            // it is one choice among many before anything is chosen.
            LayoutKind::OptionRow(_, chosen) => {
                let column = row_mark_column(metrics);
                let side = min(column, FontSize::Body.em_in(Face::Text));
                let ring = Rect {
                    x: node.rect.x + (column - side) / 2,
                    y: node.rect.y + (node.rect.height - side) / 2,
                    width: side,
                    height: side,
                };
                stroke_rounded_clipped(
                    surface,
                    ring,
                    side / 2,
                    tone::INK,
                    metrics.button_border(),
                    clip,
                );
                if chosen {
                    let inner = side / 2;
                    fill_rounded_clipped(
                        surface,
                        Rect {
                            x: ring.x + (side - inner) / 2,
                            y: ring.y + (side - inner) / 2,
                            width: inner,
                            height: inner,
                        },
                        inner / 2,
                        palette.emphasis(),
                        clip,
                    );
                }
            }
            LayoutKind::OptionLabel => draw_lines(
                surface,
                &node.text_lines,
                node.rect.x,
                node.rect.y,
                FontSize::Body,
                tone::INK,
                clip,
            ),
            LayoutKind::Code => {
                let payload = node.text_lines.first().map_or("", String::as_str);
                draw_code(surface, node.rect, payload, clip);
            }
            LayoutKind::CodeCaption => {
                let line = FontSize::Caption.line_height();
                for (index, text) in node.text_lines.iter().enumerate() {
                    let width = measure_text(text, FontSize::Caption).0;
                    draw_text(
                        surface,
                        text,
                        node.rect.x + max(0, (node.rect.width - width) / 2),
                        node.rect.y + i32::try_from(index).unwrap_or(0) * line,
                        FontSize::Caption,
                        tone::INK,
                        clip,
                    );
                }
            }
            LayoutKind::Steps(current, total) => {
                draw_lines(
                    surface,
                    &node.text_lines,
                    node.rect.x,
                    node.rect.y,
                    FontSize::Caption,
                    tone::INK,
                    clip,
                );
                draw_step_marks(surface, node.rect, current, total, metrics, palette, clip);
            }
        }
    }
}

/// The switch at a toggle's edge, in ink and paper only so that turning it
/// over is a two-level change the panel can make with its fast waveform.
///
/// On is a filled track with the knob at the trailing end, off an outlined
/// track with the knob at the leading end: position and fill both say which,
/// so neither has to be read on its own. A switch that cannot change is drawn
/// in the rule's grey instead of ink.
fn draw_toggle_switch(
    surface: &mut Surface,
    track: Rect,
    on: bool,
    state: ControlState,
    metrics: &DisplayMetrics,
    palette: Palette,
    clip: Rect,
) {
    let ink = if state.is_enabled() {
        tone::INK
    } else {
        tone::RULE
    };
    // Only the filled track takes the accent. Off is drawn in ink whatever
    // the panel, so the two states differ in colour as well as in shape and
    // a switch is never a coloured ring with a coloured knob.
    let on_track = if state.is_enabled() {
        palette.emphasis()
    } else {
        Paint::Grey(tone::RULE)
    };
    let radius = track.height / 2;
    let border = metrics.button_border();
    let inset = border * 2;
    let knob = max(1, track.height - inset * 2);
    let knob_x = if on {
        track.x + track.width - inset - knob
    } else {
        track.x + inset
    };
    let knob = Rect {
        x: knob_x,
        y: track.y + inset,
        width: knob,
        height: knob,
    };
    if on {
        fill_rounded_clipped(surface, track, radius, on_track, clip);
        fill_rounded_clipped(surface, knob, knob.height / 2, tone::PAPER, clip);
    } else {
        stroke_rounded_clipped(surface, track, radius, ink, border, clip);
        fill_rounded_clipped(surface, knob, knob.height / 2, ink, clip);
    }
}

/// The box a row in a check state carries in place of its lead.
///
/// Ticked is a filled box with the tick reversed out of it, unticked an empty
/// one, and mixed an empty one with a bar across it: three shapes that differ
/// in outline as well as fill, which is what survives a panel that has not
/// been cleaned for a while.
fn draw_check_box(
    surface: &mut Surface,
    rect: Rect,
    state: RowState,
    metrics: &DisplayMetrics,
    palette: Palette,
    clip: Rect,
) {
    let side = min(rect.width, rect.height);
    let side = side - side / 6;
    let rect = Rect {
        x: rect.x + (rect.width - side) / 2,
        y: rect.y + (rect.height - side) / 2,
        width: side,
        height: side,
    };
    let radius = metrics.tenth_mm(BUTTON_RADIUS_TENTH_MM).min(side / 4);
    match state {
        RowState::Checked => {
            fill_rounded_clipped(surface, rect, radius, palette.emphasis(), clip);
            // Whole pixels of paper rather than a blended tick, so the box
            // turning over is a two-level change the panel's fast waveform
            // can make.
            let inset = side / 6;
            blit_vector_crisp_in(
                surface,
                &vector::shapes(Glyph::Check),
                max(1, side - inset * 2),
                rect,
                clip,
                tone::PAPER,
            );
        }
        RowState::Mixed => {
            stroke_rounded_clipped(
                surface,
                rect,
                radius,
                tone::INK,
                metrics.button_border(),
                clip,
            );
            let bar = max(2, metrics.button_border() * 2);
            let inset = side / 4;
            fill_clipped(
                surface,
                Rect {
                    x: rect.x + inset,
                    y: rect.y + (side - bar) / 2,
                    width: max(1, side - inset * 2),
                    height: bar,
                },
                tone::INK,
                clip,
            );
        }
        RowState::Unchecked | RowState::Open | RowState::Done => {
            stroke_rounded_clipped(
                surface,
                rect,
                radius,
                tone::INK,
                metrics.button_border(),
                clip,
            );
        }
    }
}

/// The quiet zone a QR code needs around it, in modules, by the standard.
const CODE_QUIET_MODULES: i32 = 4;

/// The QR code for `payload`, at medium error correction and no larger than
/// version 10, or nothing when the payload is empty or does not fit.
///
/// Medium rather than low, because a reader's panel keeps a little ghosting
/// from the last page and the modules are not as black as print. The
/// correction is raised past medium when the payload fits the same version
/// anyway, so a short address gets the sturdiest code its size allows.
fn encode_code(payload: &str) -> Option<qrcodegen::QrCode> {
    if payload.is_empty() || payload.len() > MAX_CODE_BYTES {
        return None;
    }
    let segments = qrcodegen::QrSegment::make_segments(payload);
    qrcodegen::QrCode::encode_segments_advanced(
        &segments,
        qrcodegen::QrCodeEcc::Medium,
        qrcodegen::Version::MIN,
        qrcodegen::Version::new(10),
        None,
        true,
    )
    .ok()
}

/// Draws a code into its square: paper, then whole-pixel modules of ink.
///
/// Each module is the same whole number of pixels, and the code is centred in
/// whatever that leaves over. Modules of uneven width, or edges blended into
/// grey, are what make a camera misjudge where one module ends, and a code of
/// pure ink and paper is also one the panel can draw with its fast waveform.
fn draw_code(surface: &mut Surface, rect: Rect, payload: &str, clip: Rect) {
    scheme::keep(rect);
    fill_clipped(surface, rect, tone::PAPER, clip);
    let Some(code) = encode_code(payload) else {
        return;
    };
    let size = code.size();
    let total = size + CODE_QUIET_MODULES * 2;
    let module = min(rect.width, rect.height) / total.max(1);
    if module < 1 {
        return;
    }
    let drawn = module * total;
    let left = rect.x + (rect.width - drawn) / 2 + CODE_QUIET_MODULES * module;
    let top = rect.y + (rect.height - drawn) / 2 + CODE_QUIET_MODULES * module;
    for row in 0..size {
        let mut column = 0;
        while column < size {
            if !code.get_module(column, row) {
                column += 1;
                continue;
            }
            // A run of dark modules is one rectangle, which is a fifth of
            // the fills on a typical code.
            let start = column;
            while column < size && code.get_module(column, row) {
                column += 1;
            }
            fill_clipped(
                surface,
                Rect {
                    x: left + start * module,
                    y: top + row * module,
                    width: (column - start) * module,
                    height: module,
                },
                tone::INK,
                clip,
            );
        }
    }
}

/// The marks at a step indicator's trailing edge: filled for the steps done,
/// a heavy ring for the one the reader is on, and a light ring for the rest.
#[allow(clippy::too_many_arguments)]
fn draw_step_marks(
    surface: &mut Surface,
    rect: Rect,
    current: u8,
    total: u8,
    metrics: &DisplayMetrics,
    palette: Palette,
    clip: Rect,
) {
    let (mark, gap) = steps_mark(metrics);
    let mut x = rect.x + rect.width - steps_marks_width(total, metrics);
    let y = rect.y + (rect.height - mark) / 2;
    for step in 0..total {
        let dot = Rect {
            x,
            y,
            width: mark,
            height: mark,
        };
        match step.cmp(&current) {
            std::cmp::Ordering::Less => {
                fill_rounded_clipped(surface, dot, mark / 2, palette.emphasis(), clip);
            }
            std::cmp::Ordering::Equal => {
                stroke_rounded_clipped(
                    surface,
                    dot,
                    mark / 2,
                    palette.emphasis(),
                    max(2, mark / 4),
                    clip,
                );
            }
            std::cmp::Ordering::Greater => stroke_rounded_clipped(
                surface,
                dot,
                mark / 2,
                tone::RULE,
                metrics.rule_thickness(),
                clip,
            ),
        }
        x += mark + gap;
    }
}

/// How wide a tile's name may be set.
///
/// Inset from the cell's edges, so a name is not run into its neighbour's.
/// A tile with no outline has no edge to keep clear of, though, and a single
/// word too wide for the inset width, such as "Backgammon" at the largest
/// text sizes, may use the whole cell rather than be broken.
fn tile_label_width(label: &str, cell: i32, inset: i32, size: FontSize, outlined: bool) -> i32 {
    let inner = max_i32(1, cell - inset * 2);
    if outlined {
        return inner;
    }
    let widest = label
        .split_whitespace()
        .map(|word| measure_text(word, size).0)
        .max()
        .unwrap_or(0);
    if widest > inner {
        max_i32(1, cell)
    } else {
        inner
    }
}

/// A tile's name in at most `lines` lines, broken only between words.
///
/// A name with a word wider than the tile is shortened on one line with an
/// ellipsis rather than split part way through the word, which read as two
/// words on the launcher.
fn tile_label_lines(label: &str, width: i32, size: FontSize, lines: usize) -> Vec<String> {
    let breaks_a_word = label
        .split_whitespace()
        .any(|word| measure_text(word, size).0 > width);
    if breaks_a_word {
        return vec![one_line(label, width, size)];
    }
    wrap_text(&clamp_lines(label, width, size, lines), width, size)
}

/// The size a tile's name is drawn at, which has to be the size it was wrapped
/// at.
///
/// A tall label box used to mean a big name, and for a one line label it does.
/// A two line name in a Caption sized band is also in a box taller than one
/// Caption line, and it was drawn in Body: every line came out wider than the
/// width it was wrapped to, so the names of neighbouring books on a shelf ran
/// into each other. What the band holds per line is what the layout decided,
/// so that is what this asks.
fn tile_label_size(rect: Rect, lines: usize, body_allowed: bool) -> FontSize {
    let per_line = rect.height / max_i32(1, i32::try_from(lines).unwrap_or(1));
    if body_allowed && per_line >= FontSize::Body.line_height() {
        FontSize::Body
    } else {
        FontSize::Caption
    }
}

/// The rule follows each line of type. The target keeps the full area
/// reserved for the action, even when the label is only a few letters.
fn draw_text_action(
    surface: &mut Surface,
    node: &LayoutNode,
    metrics: &DisplayMetrics,
    clip: Rect,
) {
    let size = FontSize::Body;
    let height = size.line_height();
    let inline = matches!(node.kind, LayoutKind::Button(_, _, Emphasis::Inline));
    let weight = if inline {
        metrics.rule_thickness()
    } else {
        metrics.hairline()
    };
    let rect = node.rect;
    let mut y = rect.y + (rect.height - height * node.text_lines.len() as i32) / 2;
    for line in &node.text_lines {
        let width = measure_text(line, size).0.min(rect.width);
        let x = if inline {
            rect.x
        } else {
            rect.x + (rect.width - width) / 2
        };
        draw_text(surface, line, x, y, size, tone::INK, clip);
        y += height;
        fill_clipped(
            surface,
            Rect {
                x,
                y: y - weight,
                width,
                height: weight,
            },
            tone::INK,
            clip,
        );
    }
}

fn draw_centered(
    surface: &mut Surface,
    lines: &[String],
    rect: Rect,
    size: FontSize,
    tone: u8,
    clip: Rect,
) {
    let text_height = size.line_height() * lines.len() as i32;
    let mut y = rect.y.saturating_add((rect.height - text_height) / 2);
    for line in lines {
        let (width, _) = measure_text(line, size);
        draw_text(
            surface,
            line,
            rect.x.saturating_add((rect.width - width) / 2),
            y,
            size,
            tone,
            clip,
        );
        y = y.saturating_add(size.line_height());
    }
}

/// How one entry in the bar at the foot is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NavLabel {
    /// A place the reader is not on: muted.
    Destination,
    /// The place the reader is on: ink, and marked.
    Selected,
    /// A verb: ink, and never marked, since it is not a place.
    Action,
}

#[allow(clippy::too_many_arguments)]
fn draw_nav_label(
    surface: &mut Surface,
    lines: &[String],
    rect: Rect,
    metrics: &DisplayMetrics,
    label: NavLabel,
    glyph: Option<Glyph>,
    palette: Palette,
    clip: Rect,
) {
    // A mark sits above the word rather than instead of it. This band is a
    // finger wide and has the room, and it is often the only way off a screen,
    // so it is the last place to make somebody guess. The word drops to the
    // foot of the slot to make space, which is the shape both phone platforms
    // draw a bottom bar in.
    let mut text = rect;
    let selected = label == NavLabel::Selected;
    let mark_tone = if label != NavLabel::Destination || legacy_typography() {
        tone::INK
    } else {
        tone::MUTED
    };
    if let Some(glyph) = glyph {
        let line = FontSize::Caption.line_height();
        let gap = metrics.space(Space::Tight);
        let side = min(
            if legacy_typography() {
                metrics.touch_target_minimum() / 2
            } else {
                metrics.touch_target_minimum() * 2 / 5
            },
            max(0, rect.height - line - gap * 2),
        );
        if side > 0 {
            let block = side + gap + line;
            let top = rect.y + max(0, rect.height - block) / 2;
            draw_vector(
                surface,
                &vector::shapes(glyph),
                Rect {
                    x: rect.x + (rect.width - side) / 2,
                    y: top,
                    width: side,
                    height: side,
                },
                clip,
                mark_tone,
            );
            text = Rect {
                x: rect.x,
                y: top + side + gap,
                width: rect.width,
                height: line,
            };
        }
    }
    draw_centered(
        surface,
        lines,
        text,
        FontSize::Caption,
        if label != NavLabel::Destination || legacy_typography() {
            tone::INK
        } else {
            tone::MUTED
        },
        clip,
    );
    // Selection is marked with a bar rather than a fill. An inverted
    // destination would be the largest black area on the screen and would
    // dominate the content it is meant to be subordinate to.
    if selected {
        let thickness = metrics.rule_thickness() * 2;
        // As wide as the word it marks, and never shorter than a fingertip.
        // Two millimetres was the size of a hyphen at this density: on the
        // panel it read as a mark on the glass rather than as the answer to
        // "where am I".
        let width = if legacy_typography() {
            rect.width.saturating_sub(2 * metrics.space(Space::Medium))
        } else {
            let word = lines
                .first()
                .map_or(0, |line| measure_text(line, FontSize::Caption).0);
            max(word, metrics.tenth_mm(NAV_SELECTION_MIN_TENTH_MM))
                .min(rect.width.saturating_sub(2 * metrics.space(Space::Small)))
        };
        fill_clipped(
            surface,
            Rect {
                x: rect.x + (rect.width - width) / 2,
                y: if legacy_typography() {
                    rect.y + rect.height - thickness - metrics.space(Space::Small)
                } else {
                    rect.y + metrics.rule_thickness()
                },
                width: width.min(rect.width),
                height: thickness,
            },
            palette.emphasis(),
            clip,
        );
    }
}

/// Draws the way back, inset inside its touch target.
///
/// The target is a finger and the mark is for an eye, and they are not the
/// same size. Drawn to fill the target the chevron was half again the height
/// of the title beside it, which reads as a mistake rather than as a control.
/// Four fifths keeps the mark in proportion to the words it sits next to while
/// the tappable area stays exactly as large as it was.
/// Drawn at the size every other mark in the bar is drawn at.
///
/// It used to fill four fifths of its touch target while a bar glyph filled
/// three, so Back came out a third larger than the refresh mark beside it and
/// the bar looked like two different sets of chrome.
fn draw_back_arrow(surface: &mut Surface, rect: Rect, clip: Rect) {
    draw_vector(
        surface,
        &vector::back_arrow(),
        bar_mark(rect),
        clip,
        tone::INK,
    );
}

/// A thin boundary separates a sheet from the text behind it. Clear its
/// whole rectangle first, including the corners where a page may show through.
fn draw_sheet(surface: &mut Surface, rect: Rect, metrics: &DisplayMetrics, clip: Rect) {
    fill_clipped(surface, rect, tone::PAPER, clip);
    stroke_rounded_clipped(
        surface,
        rect,
        metrics.tenth_mm(15),
        tone::MUTED,
        metrics.hairline(),
        clip,
    );
}

/// The square a mark occupies inside a bar control's touch target.
fn bar_mark(rect: Rect) -> Rect {
    let side = min(rect.width, rect.height) * 3 / 5;
    Rect {
        x: rect.x + (rect.width - side) / 2,
        y: rect.y + (rect.height - side) / 2,
        width: side,
        height: side,
    }
}

/// Draws whatever stands at the head of a row.
///
/// A number is set in caption size rather than body, because it is a label on
/// the row and not part of it, and centred in the same square the icon would
/// have occupied so that a list which numbers some rows and illustrates others
/// still lines up down its left edge.
fn draw_row_lead(
    surface: &mut Surface,
    lead: RowLead,
    rect: Rect,
    pictures: &dyn Pictures,
    clip: Rect,
) {
    match lead {
        RowLead::Icon(glyph) => draw_glyph_icon(surface, glyph, rect, clip),
        // The glyph is not a decoration to fall back to, it is the row still
        // working while the covers are arriving. A shelf that draws nothing
        // until every thumbnail has decoded is a shelf of empty squares.
        RowLead::Picture(picture, glyph) => match pictures.get(picture.handle) {
            Some(pixels) => {
                let (width, height) = fit_within(picture.source, rect.width, rect.height);
                let fitted = Rect {
                    x: rect.x + (rect.width - width) / 2,
                    y: rect.y + (rect.height - height) / 2,
                    width,
                    height,
                };
                draw_picture(surface, fitted, pixels, clip);
                scheme::keep(fitted);
                stroke_clipped(surface, fitted, tone::RULE, 1, clip);
            }
            None => draw_glyph_icon(surface, glyph, rect, clip),
        },
        RowLead::Number(number) => {
            // Set against the right of its column rather than centred in it,
            // so that a nine and a ten put their units digit in the same
            // place. The digits go on the same fixed advance the clock uses,
            // which is what keeps a column of ranks square down both edges
            // rather than only the right one.
            let text = number.to_string();
            let size = FontSize::Caption;
            let width = figures_width(&text, size, Face::Text);
            let x = rect.x + max(0, rect.width - width);
            let y = rect.y + (rect.height - size.line_height()) / 2;
            draw_figures(surface, &text, x, y, size, Face::Text, tone::MUTED, clip);
        }
    }
}

fn draw_glyph_icon(surface: &mut Surface, glyph: Glyph, rect: Rect, clip: Rect) {
    draw_glyph_icon_painted(surface, glyph, rect, clip, Paint::Grey(tone::INK));
}

fn draw_glyph_icon_painted(
    surface: &mut Surface,
    glyph: Glyph,
    rect: Rect,
    clip: Rect,
    paint: Paint,
) {
    if let Some(ground) = vector::piece_ground(glyph) {
        draw_vector(surface, &ground, rect, clip, tone::PAPER);
    }
    draw_vector(surface, &vector::shapes(glyph), rect, clip, paint);
    if vector::chess_side(glyph) == Some(true) {
        draw_vector(
            surface,
            &vector::chess_inlay(glyph),
            rect,
            clip,
            tone::PAPER,
        );
    }
}

/// The same, in a chosen tone.
///
/// Only the muted tone has a second caller so far: a row's overflow mark is
/// not what the row is about, and drawn in full ink beside a title it competes
/// with the one thing the reader is looking for.
fn draw_glyph_icon_in(surface: &mut Surface, glyph: Glyph, rect: Rect, clip: Rect, tone: u8) {
    draw_vector(surface, &vector::shapes(glyph), rect, clip, tone);
}

/// Rasterises an icon into the largest square that fits `rect` and blends it.
///
/// Blended rather than thresholded: the panel resolves sixteen grey levels and
/// the renderer already picks a sixteen-level waveform when it sees grey, so a
/// stepped diagonal costs exactly as much to draw as a smooth one and looks
/// worse. This is the same reasoning that antialiases text.
fn draw_vector(
    surface: &mut Surface,
    shapes: &[vector::Shape],
    rect: Rect,
    clip: Rect,
    paint: impl Into<Paint>,
) {
    let size = min(rect.width, rect.height);
    if size <= 0 {
        return;
    }
    blit_vector(surface, shapes, size, rect, clip, paint.into());
}

/// Renders the design box at `size` and centres it on `rect`.
fn blit_vector(
    surface: &mut Surface,
    shapes: &[vector::Shape],
    size: i32,
    rect: Rect,
    clip: Rect,
    paint: Paint,
) {
    let coverage = vector::rendered(shapes, size);
    let origin_x = rect.x + (rect.width - size) / 2;
    let origin_y = rect.y + (rect.height - size) / 2;
    if let Paint::Grey(tone) = paint {
        let across = usize::try_from(size).unwrap_or(1).max(1);
        for (row, alpha) in (0..size).zip(coverage.alpha.chunks_exact(across)) {
            surface.blend_row(origin_x, origin_y + row, tone, alpha, clip);
        }
        return;
    }
    for row in 0..size {
        for column in 0..size {
            let alpha = coverage.at(column, row);
            if alpha == 0 {
                continue;
            }
            let (x, y) = (origin_x + column, origin_y + row);
            if x < clip.x || y < clip.y || x >= clip.x + clip.width || y >= clip.y + clip.height {
                continue;
            }
            match paint {
                Paint::Grey(tone) => surface.blend(x, y, tone, alpha),
                Paint::Colour(colour) => surface.blend_colour(x, y, colour, alpha),
            }
        }
    }
}

/// Draws one status mark into the band-high `rect` its layout reserved.
///
/// Marks are vertically centred at seven tenths of the band, the same for
/// every kind, which is what keeps them on one line however many there are.
fn draw_status_mark(
    surface: &mut Surface,
    mark: StatusMark,
    rect: Rect,
    metrics: &DisplayMetrics,
    palette: Palette,
    clip: Rect,
) {
    let size = rect.height * 7 / 10;
    let square = Rect {
        x: rect.x + rect.width - size,
        y: rect.y + (rect.height - size) / 2,
        width: size,
        height: size,
    };
    match mark {
        StatusMark::Signal(strength) => {
            blit_vector_crisp_in(
                surface,
                &vector::wifi(strength),
                size,
                square,
                clip,
                palette.signal(strength),
            );
        }
        StatusMark::Bluetooth => {
            blit_vector_crisp(
                surface,
                &vector::shapes(Glyph::Headphones),
                size,
                square,
                clip,
            );
        }
        StatusMark::Tailnet => {
            blit_vector_crisp(surface, &vector::shapes(Glyph::Globe), size, square, clip);
        }
        StatusMark::Developer => {
            blit_vector_crisp(
                surface,
                &vector::shapes(Glyph::Terminal),
                size,
                square,
                clip,
            );
        }
        // Nothing at all when it could not be read; the room stays reserved.
        StatusMark::Battery {
            level: Some(level),
            charging,
        } => {
            let glyph = Rect {
                x: rect.x + rect.width - battery_glyph_width(size),
                width: battery_glyph_width(size),
                ..square
            };
            let shapes = vector::battery(level, charging);
            blit_vector_crisp_in(
                surface,
                &shapes,
                glyph.width,
                glyph,
                clip,
                palette.battery(level, charging),
            );
            // Set against the battery, so a short number leaves its spare room
            // on the side away from the glyph rather than between them.
            let text = format!("{}%", level.get());
            let width = figures_width(&text, FontSize::Caption, Face::Text);
            draw_figures_crisp(
                surface,
                &text,
                glyph.x - width - metrics.space(Space::Tight),
                rect.y + (rect.height - FontSize::Caption.line_height()) / 2,
                clip,
            );
        }
        StatusMark::Battery { level: None, .. } => {}
    }
}

/// Draws status-band figures in pure ink and paper, on a fixed advance.
///
/// The band's text changes on its own, the clock every minute and the battery
/// whenever the charge moves, and blended edges would put grey on the panel
/// each time: a greyscale refresh for a digit, and a soft figure beside marks
/// that are drawn sharp. The figures are set into a scratch surface and only
/// the pixels at least half covered are inked, the same rule as the marks.
fn draw_figures_crisp(surface: &mut Surface, text: &str, x: i32, y: i32, clip: Rect) {
    let width = figures_width(text, FontSize::Caption, Face::Text);
    let height = FontSize::Caption.line_height();
    let (Ok(columns), Ok(rows)) = (usize::try_from(width), usize::try_from(height)) else {
        return;
    };
    if columns == 0 || rows == 0 {
        return;
    }
    let mut scratch = Surface::new(columns, rows);
    scratch.clear(tone::PAPER);
    let whole = Rect {
        x: 0,
        y: 0,
        width,
        height,
    };
    draw_figures(
        &mut scratch,
        text,
        0,
        0,
        FontSize::Caption,
        Face::Text,
        tone::INK,
        whole,
    );
    for (index, value) in scratch.pixels.iter().enumerate() {
        if *value >= 128 {
            continue;
        }
        let (Ok(column), Ok(row)) = (
            i32::try_from(index % columns),
            i32::try_from(index / columns),
        ) else {
            continue;
        };
        let (px, py) = (x + column, y + row);
        if px < clip.x || py < clip.y || px >= clip.x + clip.width || py >= clip.y + clip.height {
            continue;
        }
        surface.blend(px, py, tone::INK, 255);
    }
}

/// Renders the design box at `size` in pure ink and paper, centred on `rect`.
///
/// For the status marks. Blended edges are what made them look soft: at three
/// millimetres a grey fringe is a third of every stroke, and the panel then
/// spends a greyscale waveform redrawing that fringe whenever the band
/// changes. Pixels at least half covered are inked and the rest left as
/// paper, which keeps every stroke edge on a pixel boundary and lets the band
/// update with the fast two-level waveform.
fn blit_vector_crisp(
    surface: &mut Surface,
    shapes: &[vector::Shape],
    size: i32,
    rect: Rect,
    clip: Rect,
) {
    blit_vector_crisp_in(surface, shapes, size, rect, clip, tone::INK);
}

/// The same, in a tone of the caller's choosing: paper for a mark reversed
/// out of an ink box, so ticking a row is a change of ink and paper alone.
fn blit_vector_crisp_in(
    surface: &mut Surface,
    shapes: &[vector::Shape],
    size: i32,
    rect: Rect,
    clip: Rect,
    paint: impl Into<Paint>,
) {
    if size <= 0 {
        return;
    }
    let paint = paint.into();
    let coverage = vector::render(shapes, size);
    let origin_x = rect.x + (rect.width - size) / 2;
    let origin_y = rect.y + (rect.height - size) / 2;
    for row in 0..size {
        for column in 0..size {
            if coverage.at(column, row) < 128 {
                continue;
            }
            let (x, y) = (origin_x + column, origin_y + row);
            if x < clip.x || y < clip.y || x >= clip.x + clip.width || y >= clip.y + clip.height {
                continue;
            }
            match paint {
                Paint::Grey(tone) => surface.blend(x, y, tone, 255),
                Paint::Colour(colour) => surface.blend_colour(x, y, colour, 255),
            }
        }
    }
}

/// How much of a byline is given over to the fold mark.
///
/// The mark itself, room for a four-figure count beside it, and the space
/// around both. Fixed rather than measured so that folding and unfolding
/// cannot change where the byline text wraps, which would make the line jump
/// under the finger that just tapped it -- and so a long byline can never run
/// underneath the count, because the count is never drawn outside the room
/// that was taken from the byline to begin with.
/// How tall a byline is: its line, plus a sixth of a line of air above and
/// below.
///
/// # Why the air is part of the height
///
/// The paginator has to agree with the layout to the pixel. A tint drawn
/// outside the measured rectangle would creep into the gap the paginator
/// allowed for the paragraph underneath, and a byline measured short is a
/// byline that lets one more line onto a page than will actually fit.
///
/// # Why it is a fraction and not a millimetre
///
/// A whole millimetre either side more than doubles a byline, and a byline as
/// tall as the sentence it introduces has stopped being a label. A fraction of
/// its own line keeps the proportion when the reader scales the text up, and
/// keeps a byline shorter than a paragraph, which is the thing being claimed.
fn byline_height(measured: i32, _metrics: &DisplayMetrics) -> i32 {
    measured + 2 * (measured / 6)
}

/// How tall a paragraph set as a byline is drawn, given how many lines it
/// wraps to in `face`.
///
/// For something that packs a page before it is laid out and sets small
/// print this way. It has to charge the page what the layout will spend, or
/// the last line of the page is the one that pays.
#[must_use]
pub fn byline_block_height(lines: usize, face: Face, metrics: &DisplayMetrics) -> i32 {
    let size = QuoteRole::Byline.size();
    let measured = i32::try_from(lines)
        .unwrap_or(i32::MAX)
        .saturating_mul(size.line_height_in(QuoteRole::Byline.face(face)));
    byline_height(measured, metrics)
}

/// The lines a command is drawn as in a column `width` wide.
///
/// The panel's own inset is taken off here, as the layout takes it off, so
/// the caller passes the column and not the room inside the panel.
#[must_use]
pub fn command_lines(text: &str, width: i32, metrics: &DisplayMetrics) -> Vec<String> {
    let (_, full_width) = quote_offsets(metrics, width, 0);
    let inset = command_inset(metrics).0;
    wrap_command(
        text,
        max(1, full_width - 2 * inset),
        QuoteRole::Command.size(),
    )
}

/// The most lines of a command whose panel is no taller than `room`.
#[must_use]
pub fn command_lines_within(room: i32, metrics: &DisplayMetrics) -> usize {
    let line = QuoteRole::Command.size().line_height_in(Face::Mono).max(1);
    let (_, above) = command_inset(metrics);
    if room < MIN_TEXT_HEIGHT {
        return 0;
    }
    usize::try_from(room.saturating_sub(2 * above) / line).unwrap_or(0)
}

/// How tall a command's panel is drawn, given how many lines it holds.
#[must_use]
pub fn command_block_height(lines: usize, metrics: &DisplayMetrics) -> i32 {
    let size = QuoteRole::Command.size();
    let measured = i32::try_from(lines)
        .unwrap_or(i32::MAX)
        .saturating_mul(size.line_height_in(Face::Mono));
    command_height(measured, metrics)
}

/// The paper between a command's panel and its words: beside them, and
/// above and below them.
///
/// Two millimetres at the sides, the padding of a list row, so a command's
/// words start where a row's title would and the eye does not have to find a
/// new margin. One above and below, because a line of type already carries
/// its own leading and a panel twice that height read as a button. The one
/// above and below goes with the rest of the room when a screen has to give it
/// back, and the leading alone keeps the words off the panel's edges.
fn command_inset(metrics: &DisplayMetrics) -> (i32, i32) {
    let above = if room_given_up() {
        0
    } else {
        metrics.space(Space::Tight)
    };
    (metrics.space(Space::Small), above)
}

/// Breaks a command into lines at its spaces and nowhere else.
///
/// The line breaker is written for prose, and in prose a slash or a hyphen is
/// a fair place to break. In a command it is not: "~/" at the end of one line
/// and "Pictures" at the start of the next is a path nobody can type back,
/// and joining characters to stop it each take a column of their own in a
/// fixed-pitch face. A word wider than the column is the one exception, and it
/// is broken between two characters, the way a terminal wraps it, so every
/// character is still drawn; the words after it start a fresh line.
///
/// Everything else is kept as written. The spaces inside a line are the
/// command's own, and two of them inside quotes are an argument, so only the
/// run a line breaks at is dropped. A line break the application wrote is a
/// line break here too.
fn wrap_command(text: &str, width: i32, size: FontSize) -> Vec<String> {
    let fits = |line: &str| measure_text_in(line, size, Face::Mono).0 <= width;
    let mut lines = Vec::new();
    for written in text.split('\n') {
        let mut line = String::new();
        // Whether this written line has been broken yet. Spaces leading the
        // line are its indent; spaces a break fell at belong to no line.
        let mut broken = false;
        let mut rest = written.trim_end();
        while !rest.is_empty() {
            let after_gap = rest.trim_start();
            let gap = if broken && line.is_empty() {
                ""
            } else {
                &rest[..rest.len() - after_gap.len()]
            };
            let word_end = after_gap
                .find(char::is_whitespace)
                .unwrap_or(after_gap.len());
            let word = &after_gap[..word_end];
            rest = &after_gap[word_end..];
            let joined = format!("{line}{gap}{word}");
            if fits(&joined) {
                line = joined;
                continue;
            }
            broken = true;
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            if fits(word) {
                line = word.to_owned();
                continue;
            }
            let mut piece = word;
            while !piece.is_empty() && !fits(piece) {
                // The longest run of whole characters that fits, and never
                // less than one, so a column narrower than a letter still ends.
                let mut end = piece.chars().next().map_or(piece.len(), char::len_utf8);
                for (index, character) in piece.char_indices().skip(1) {
                    let next = index + character.len_utf8();
                    if !fits(&piece[..next]) {
                        break;
                    }
                    end = next;
                }
                lines.push(piece[..end].to_owned());
                piece = &piece[end..];
            }
            // The end of a broken word stands alone, so the words after it
            // start a line of their own and "-- /bin/sh" is not split from
            // its "--".
            if !piece.is_empty() {
                lines.push(piece.to_owned());
            }
        }
        if !line.is_empty() || written.trim().is_empty() {
            lines.push(line);
        }
    }
    // A blank line between two commands is the application's; one before the
    // first or after the last is a stray line break.
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let leading = lines.iter().take_while(|line| line.is_empty()).count();
    lines.drain(..leading);
    lines
}

/// How tall a command's panel is, given its lines: the lines and the inset
/// above and below them, with the floor a paragraph has.
fn command_height(measured: i32, metrics: &DisplayMetrics) -> i32 {
    let (_, above) = command_inset(metrics);
    max(MIN_TEXT_HEIGHT, measured.saturating_add(2 * above))
}

fn fold_mark_width(metrics: &DisplayMetrics) -> i32 {
    let (digits, _) = measure_text("8888", FontSize::Caption);
    FontSize::Caption.line_height() + digits + 3 * metrics.space(Space::Tight)
}

/// Draws the triangle joining a popover to the control that opened it.
///
/// Rows rather than a polygon fill: the shape is a handful of pixels, and
/// stepping the width per row is both exact and cheap.
///
/// Solid ink, and it does not try to punch a hole in the popover's border to
/// merge with it. Drawn hollow, with paper where it meets the box, it read as
/// a white notch bitten out of the edge -- and on a panel with no greys to
/// hide a seam in, an outline that does not line up exactly is worse than no
/// outline. A small filled triangle pointing at the control says the same
/// thing and cannot be got wrong.
fn draw_caret(surface: &mut Surface, rect: Rect, side: Side, clip: Rect) {
    let height = rect.height.max(1);
    let width = rect.width.max(1);
    let centre = rect.x + width / 2;
    for row in 0..height {
        // A point at the end away from the box, the full width where it meets
        // it, so the triangle grows out of the popover towards the control.
        let along = match side {
            Side::Up | Side::Left => height - 1 - row,
            Side::Down | Side::Right => row,
        };
        let half = (width * (height - along) / (2 * height)).max(0);
        if half == 0 {
            continue;
        }
        fill_clipped(
            surface,
            if matches!(side, Side::Left | Side::Right) {
                Rect {
                    x: rect.x + row,
                    y: rect.y + height / 2 - half,
                    width: 1,
                    height: half * 2,
                }
            } else {
                Rect {
                    x: centre - half,
                    y: rect.y + row,
                    width: half * 2,
                    height: 1,
                }
            },
            tone::INK,
            clip,
        );
    }
}

/// Clears what is left showing of a line the top bar was called up over.
///
/// The bar is drawn over the page rather than pushing it down, so the page
/// never moves, and its foot falls wherever it falls: through a heading, or
/// just above a line's last few pixels. What showed under the rule was half
/// a heading or a row of descenders, which reads as a rendering fault. The
/// paper under the bar now reaches down to the first row with no ink on it,
/// so every line is either whole or gone, and the bar, its rule and its
/// controls stay exactly where they are.
///
/// Read from the pixels already drawn rather than from each node's lines,
/// because every kind of node sets its lines its own way, and an application
/// drawing a pattern chart or a poem is owed the same as a book. Kept to two
/// heading lines: a picture under the bar has no clean row to stop at, and
/// one of those is left alone rather than cut into.
fn cover_cut_line(
    surface: &mut Surface,
    bar: Rect,
    metrics: &DisplayMetrics,
    prose: Face,
    clip: Rect,
) {
    let top = bar
        .y
        .saturating_add(bar.height)
        .saturating_add(metrics.rule_thickness());
    let reach = cover_reach(prose);
    let width = surface.width;
    let height = i32::try_from(surface.height).unwrap_or(i32::MAX);
    // Paper, or the tint under a marked passage: anything else is ink.
    let clear = |y: i32| {
        if y < 0 || y >= height {
            return true;
        }
        let start = usize::try_from(y).unwrap_or(0).saturating_mul(width);
        surface
            .pixels
            .get(start..start.saturating_add(width))
            .is_none_or(|row| {
                row.iter()
                    .all(|&grey| grey == tone::PAPER || grey == tone::SURFACE)
            })
    };
    let Some(foot) = (top..top.saturating_add(reach)).find(|&y| clear(y)) else {
        return;
    };
    if foot > top {
        fill_clipped(
            surface,
            Rect {
                x: 0,
                y: top,
                width: i32::try_from(width).unwrap_or(i32::MAX),
                height: foot - top,
            },
            tone::PAPER,
            clip,
        );
    }
}

/// How far below its rule a bar over the page may clear a cut line: two
/// heading lines, so a picture under it is never cut into.
fn cover_reach(prose: Face) -> i32 {
    FontSize::Heading
        .line_height()
        .max(FontSize::Heading.line_height_in(prose))
        .saturating_mul(2)
}

/// Whether a line of the page runs across `top`, the first row under a bar
/// called up over it, so the bar cut it.
///
/// Read from the row above `top` while it is still the page's, before the
/// bar is painted over it. A repaint that did not draw that row has stale
/// pixels there, and goes by `straddled`: whether a node of the layout spans
/// the row.
fn bar_cuts_a_line(surface: &Surface, top: i32, clip: Rect, straddled: bool) -> bool {
    let above = top.saturating_sub(1);
    if above >= clip.y && above < clip.y.saturating_add(clip.height) {
        !row_is_paper(surface, above, clip)
    } else {
        straddled
    }
}

/// Whether row `y` holds only paper, or the tint under a marked passage,
/// across the columns `clip` covers.
fn row_is_paper(surface: &Surface, y: i32, clip: Rect) -> bool {
    let Ok(row) = usize::try_from(y) else {
        return true;
    };
    let left = usize::try_from(clip.x.max(0)).unwrap_or(0);
    let right = usize::try_from(clip.x.saturating_add(clip.width).max(0))
        .unwrap_or(0)
        .min(surface.width);
    let start = row.saturating_mul(surface.width);
    surface
        .pixels
        .get(start.saturating_add(left)..start.saturating_add(right))
        .is_none_or(|pixels| {
            pixels
                .iter()
                .all(|&grey| grey == tone::PAPER || grey == tone::SURFACE)
        })
}

/// One glyph pixel, in the run's own ink when it carries one.
///
/// A coloured run still passes through the grey plane: `blend_colour` leaves
/// the pixel's grey at the blended luminance, so on a panel with no colour at
/// all the run is the tone its ink would have looked like rather than a hole
/// or a black square. A run with no authored ink takes the tone it was given,
/// which is the only path that existed before authored ink could be carried.
fn blend_run_ink(
    surface: &mut Surface,
    x: i32,
    y: i32,
    tone: u8,
    ink: Option<[u8; 3]>,
    coverage: u8,
) {
    match ink {
        Some(colour) => surface.blend_colour(x, y, colour, coverage),
        None => surface.blend(x, y, tone, coverage),
    }
}

/// [`fill_clipped`] in an authored colour, for a wash laid under a run.
fn fill_colour_clipped(surface: &mut Surface, rect: Rect, colour: [u8; 3], clip: Rect) {
    let Some(rect) = rect.intersection(clip) else {
        return;
    };
    for y in rect.y..rect.y.saturating_add(rect.height) {
        for x in rect.x..rect.x.saturating_add(rect.width) {
            surface.blend_colour(x, y, colour, 255);
        }
    }
}

fn fill_clipped(surface: &mut Surface, rect: Rect, paint: impl Into<Paint>, clip: Rect) {
    if let Some(rect) = rect.intersection(clip) {
        surface.fill_rect_paint(rect, paint.into());
    }
}

/// How heavy the stroke through a checked, wrong letter or digit is: a pen
/// line, a little lighter than the stem of the letter it crosses, so the
/// letter stays the thing read and the stroke is the thing noticed.
const STRUCK_WEIGHT_TENTH_MM: i32 = 5;

/// Strikes a square through from its lower left corner to its upper right,
/// the way a checked grid is marked in pen, with round ends that stop just
/// inside the square's rules.
///
/// Lower left to upper right because a crossword's clue number sits in the
/// upper left, and a stroke the other way would run through it. Blended at
/// its edges as the letters are: a stepped diagonal costs the panel the same
/// waveform as a smooth one and looks like a fault rather than a mark.
fn draw_struck(surface: &mut Surface, square: Rect, weight: i32, inset: i32, ink: u8, clip: Rect) {
    let Some(area) = square.intersection(clip) else {
        return;
    };
    let half = f64::from(weight.max(1)) / 2.0;
    let end = f64::from(inset) + half;
    let (x0, y0) = (
        f64::from(square.x) + end,
        f64::from(square.y + square.height) - end,
    );
    let (x1, y1) = (
        f64::from(square.x + square.width) - end,
        f64::from(square.y) + end,
    );
    let (dx, dy) = (x1 - x0, y1 - y0);
    let length = dx.mul_add(dx, dy * dy);
    if length <= 0.0 {
        return;
    }
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            let (px, py) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            let along = (px - x0).mul_add(dx, (py - y0) * dy) / length;
            let along = along.clamp(0.0, 1.0);
            let distance = (along.mul_add(dx, x0) - px).hypot(along.mul_add(dy, y0) - py);
            let coverage = (half + 0.5 - distance).clamp(0.0, 1.0);
            if coverage > 0.0 {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let alpha = (coverage * 255.0).round() as u8;
                surface.blend(x, y, ink, alpha);
            }
        }
    }
}

/// Outlines a rectangle with a border of the given thickness.
///
/// The thickness is not decoration. This used to draw a single pixel, which is
/// 0.08 millimetres at 300 pixels per inch: at the light tone an outline is
/// drawn in, that is close to invisible on the panel and it is the reason
/// every ruled box looked washed out while dividers, which have always used
/// the real rule thickness, looked correct. Both now come from the same
/// physical measurement.
fn stroke_clipped(
    surface: &mut Surface,
    rect: Rect,
    paint: impl Into<Paint>,
    thickness: i32,
    clip: Rect,
) {
    let paint = paint.into();
    // A border cannot be thicker than half the thing it surrounds, or the two
    // opposite edges overlap and the box fills in.
    let thickness = thickness
        .max(1)
        .min(rect.width.max(1))
        .min(rect.height.max(1));
    for edge in [
        Rect {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: thickness,
        },
        Rect {
            x: rect.x,
            y: rect.y.saturating_add(rect.height).saturating_sub(thickness),
            width: rect.width,
            height: thickness,
        },
        Rect {
            x: rect.x,
            y: rect.y,
            width: thickness,
            height: rect.height,
        },
        Rect {
            x: rect.x.saturating_add(rect.width).saturating_sub(thickness),
            y: rect.y,
            width: thickness,
            height: rect.height,
        },
    ] {
        fill_clipped(surface, edge, paint, clip);
    }
}

fn draw_morris_board(surface: &mut Surface, rect: Rect, metrics: &DisplayMetrics, clip: Rect) {
    let thickness = metrics.rule_thickness().max(2);
    let point = |column: i32, row: i32| {
        (
            rect.x + (2 * column + 1) * rect.width / 14,
            rect.y + (2 * row + 1) * rect.height / 14,
        )
    };
    let mut line = |from: (i32, i32), to: (i32, i32)| {
        let x = from.0.min(to.0);
        let y = from.1.min(to.1);
        let width = (from.0 - to.0).abs().max(thickness);
        let height = (from.1 - to.1).abs().max(thickness);
        fill_clipped(
            surface,
            Rect {
                x,
                y,
                width,
                height,
            },
            tone::RULE,
            clip,
        );
    };
    for inset in 0..3 {
        let far = 6 - inset;
        let top_left = point(inset, inset);
        let top_right = point(far, inset);
        let bottom_left = point(inset, far);
        let bottom_right = point(far, far);
        line(top_left, top_right);
        line(top_right, bottom_right);
        line(bottom_right, bottom_left);
        line(bottom_left, top_left);
    }
    line(point(3, 0), point(3, 2));
    line(point(3, 4), point(3, 6));
    line(point(0, 3), point(2, 3));
    line(point(4, 3), point(6, 3));
}

/// One square of a chess or draughts board: its field, and the heavy ink
/// outline of a marked square drawn inside its edges.
fn draw_square(
    surface: &mut Surface,
    rect: Rect,
    field: Paint,
    marked: bool,
    metrics: &DisplayMetrics,
    clip: Rect,
) {
    fill_clipped(surface, rect, field, clip);
    if marked {
        stroke_clipped(surface, rect, tone::INK, metrics.rule_thickness() * 2, clip);
    }
}

/// One point of the older backgammon board, whose cells are a twelfth of the
/// panel each with nothing between them.
fn draw_backgammon_point(
    surface: &mut Surface,
    rect: Rect,
    from_top: bool,
    metrics: &DisplayMetrics,
    palette: Palette,
    clip: Rect,
) {
    let paper_point = (rect.x / rect.width.max(1)).rem_euclid(2) == 0;
    let fill = if paper_point {
        palette.board_dark()
    } else {
        Paint::Grey(tone::PAPER)
    };
    draw_point_triangle(surface, rect, from_top, fill, metrics, clip);
}

/// A backgammon point: a long triangle standing on the edge of the board.
///
/// It is drawn a little narrower than its cell, so neighbouring points do not
/// touch at their bases and the bar has a strip of its own, and four fifths
/// of its height, so the tips of opposing points stop short of each other
/// across the middle of the board, as they do on a real one. The cell is
/// still the whole target for a finger.
fn draw_point_triangle(
    surface: &mut Surface,
    rect: Rect,
    from_top: bool,
    fill: Paint,
    metrics: &DisplayMetrics,
    clip: Rect,
) {
    let inset = (rect.width / 10).max(1);
    let base = Rect {
        x: rect.x + inset,
        width: (rect.width - inset * 2).max(1),
        ..rect
    };
    let height = (rect.height * 4 / 5).max(1);
    let centre = base.x + base.width / 2;
    for row in 0..height {
        let depth = if from_top { row } else { height - 1 - row };
        let half = (base.width * (height - depth) / (2 * height)).max(1);
        let y = if from_top {
            rect.y + row
        } else {
            rect.y + rect.height - height + row
        };
        fill_clipped(
            surface,
            Rect {
                x: centre - half,
                y,
                width: half * 2,
                height: 1,
            },
            fill,
            clip,
        );
    }
    let rule = metrics.rule_thickness();
    let mut edge = |x0: i32, y0: i32, x1: i32, y1: i32| {
        let steps = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
        for step in 0..=steps {
            fill_clipped(
                surface,
                Rect {
                    x: x0 + (x1 - x0) * step / steps,
                    y: y0 + (y1 - y0) * step / steps,
                    width: rule,
                    height: rule,
                },
                tone::RULE,
                clip,
            );
        }
    };
    let (base_y, apex_y) = if from_top {
        (rect.y, rect.y + height - 1)
    } else {
        (rect.y + rect.height - 1, rect.y + rect.height - height)
    };
    edge(base.x, base_y, centre, apex_y);
    edge(base.x + base.width - rule, base_y, centre, apex_y);
}

/// The older board's ground: paper inside a rule, and a straight bar down the
/// middle in the strip the narrowed points leave between the two halves.
fn draw_backgammon_board(surface: &mut Surface, rect: Rect, metrics: &DisplayMetrics, clip: Rect) {
    fill_clipped(surface, rect, tone::PAPER, clip);
    stroke_clipped(
        surface,
        rect,
        tone::RULE,
        metrics.rule_thickness() * 2,
        clip,
    );
    let point = (rect.width / 12).max(1);
    let bar_width = ((point / 10).max(1) * 2 - 2).max(metrics.rule_thickness());
    fill_clipped(
        surface,
        Rect {
            x: rect.x + (rect.width - bar_width) / 2,
            y: rect.y,
            width: bar_width,
            height: rect.height,
        },
        tone::MUTED,
        clip,
    );
}

/// A numbered board's frame, or its bar: paper inside a heavy ink rule, the
/// way a printed diagram of the board draws both.
fn draw_backgammon_frame(surface: &mut Surface, rect: Rect, metrics: &DisplayMetrics, clip: Rect) {
    fill_clipped(surface, rect, tone::PAPER, clip);
    stroke_clipped(surface, rect, tone::INK, metrics.rule_thickness() * 2, clip);
}

/// A point's number. A plain number is grey, so twenty-four of them do not
/// outweigh the checkers; a marked one is in ink, in an open box for a point
/// that may be played and a solid one for the point in hand.
fn draw_point_number(
    surface: &mut Surface,
    node: &LayoutNode,
    mark: CellTone,
    metrics: &DisplayMetrics,
    clip: Rect,
) {
    let size = FontSize::Caption;
    let text = node.text_lines.first().map_or("", String::as_str);
    let pad = metrics.space(Space::Tight);
    let box_height = (size.line_height() + pad).min(node.rect.height);
    let box_width = (measure_text(text, size).0 + pad * 2)
        .max(box_height)
        .min(node.rect.width);
    let field = Rect {
        x: node.rect.x + (node.rect.width - box_width) / 2,
        y: node.rect.y + (node.rect.height - box_height) / 2,
        width: box_width,
        height: box_height,
    };
    let ink = match mark {
        CellTone::Solid => {
            fill_clipped(surface, field, tone::INK, clip);
            tone::PAPER
        }
        CellTone::Shaded => {
            stroke_clipped(surface, field, tone::INK, metrics.rule_thickness(), clip);
            tone::INK
        }
        CellTone::Faded => tone::RULE,
        CellTone::Plain | CellTone::Struck => tone::MUTED,
    };
    draw_centered(surface, &node.text_lines, field, size, ink, clip);
}

/// Whether a grid is a sowing game's board: two rows of eight squares with a
/// store among them. The empty cells in its end columns are the places the
/// stores fill, and are neither drawn nor tapped.
fn is_mancala(square: bool, columns: u8, cells: &[Cell]) -> bool {
    square
        && columns == 8
        && cells.len() == 16
        && cells.iter().any(|cell| cell.label.starts_with("Store "))
}

/// Lays out a sowing game's board: two rows of six round pits between two
/// tall stores, inside a rounded outline the width of the page.
///
/// A store is the cell whose label starts "Store ", followed by whose store
/// it is and then its count; it stands in its own end column through both
/// rows. A pit's label is its count. A cell in an end column that is not a
/// store is the place the other row's store fills, and is not laid out.
fn layout_mancala(
    id: NodeId,
    cells: &[Cell],
    area: Rect,
    metrics: &DisplayMetrics,
    layout: &mut Layout,
) -> i32 {
    let Rect { x, y, width, .. } = area;
    let pad = metrics.space(Space::Small);
    // As wide as the page allows, and no taller than the room under it,
    // except that a pit is never smaller than a fingertip.
    let tall = (area.height - pad * 3 - FontSize::Caption.line_height()) / 2;
    let column = ((width - pad * 2) / 8)
        .min(tall.max(metrics.touch_target_minimum()))
        .max(1);
    let board = Rect {
        x: x + (width - column * 8 - pad * 2).max(0) / 2,
        y,
        width: column * 8 + pad * 2,
        height: column * 2 + pad * 2,
    };
    layout.nodes.push(LayoutNode {
        id,
        rect: board,
        kind: LayoutKind::MancalaBoard,
        text_lines: Vec::new(),
    });
    for (position, cell) in cells.iter().take(16).enumerate() {
        if layout.nodes.len() + 2 > MAX_LAYOUT_NODES {
            break;
        }
        let position = i32::try_from(position).unwrap_or(0);
        let (row, col) = (position / 8, position % 8);
        let end = col == 0 || col == 7;
        let store = cell.label.strip_prefix("Store ");
        if end && store.is_none() {
            continue;
        }
        let rect = Rect {
            x: board.x + pad + col * column,
            y: board.y + pad + if end { 0 } else { row * column },
            width: column,
            height: if end { column * 2 } else { column },
        };
        layout.nodes.push(LayoutNode {
            id,
            rect,
            kind: LayoutKind::Cell(
                cell.action,
                if end {
                    CellStyle::Store
                } else {
                    CellStyle::Pit
                },
                cell.selected,
            ),
            text_lines: Vec::new(),
        });
        match store.and_then(|rest| rest.rsplit_once(' ')) {
            // A store's count is in it; whose store it is goes under the
            // board below it, where the name has the width of the page
            // rather than of a store.
            Some((owner, count)) => {
                layout.nodes.push(LayoutNode {
                    id,
                    rect,
                    kind: LayoutKind::CellLabel(true),
                    text_lines: vec![count.to_owned()],
                });
                let caption = FontSize::Caption.line_height();
                let name = measure_text(owner, FontSize::Caption).0 + pad * 2;
                let centre = rect.x + rect.width / 2;
                let left = (centre - name / 2).clamp(board.x, board.x + board.width - name);
                layout.nodes.push(LayoutNode {
                    id,
                    rect: Rect {
                        x: left,
                        y: board.y + board.height,
                        width: name,
                        height: caption + pad,
                    },
                    kind: LayoutKind::StoreLabel,
                    text_lines: vec![owner.to_owned()],
                });
            }
            None => layout.nodes.push(LayoutNode {
                id,
                rect,
                kind: LayoutKind::CellLabel(true),
                text_lines: vec![cell.label.clone()],
            }),
        }
    }
    board.y + board.height + FontSize::Caption.line_height() + pad
}

/// Lays out a backgammon board whose points carry their numbers.
///
/// The board sits inside the page margins in a heavy frame, with a bar
/// between its two halves as wide as a checker is tall, and each point's
/// number printed above or below it in the interface face. The older board
/// ran to the edges of the panel with no bar of its own, and its numbers
/// were pictures an application drew to match columns it could only guess.
fn layout_numbered_backgammon(
    id: NodeId,
    cells: &[Cell],
    area: Rect,
    metrics: &DisplayMetrics,
    layout: &mut Layout,
) -> i32 {
    let Rect {
        x,
        y,
        width,
        height,
    } = area;
    let frame = metrics.rule_thickness() * 2;
    let numbers = FontSize::Caption.line_height() + metrics.space(Space::Tight) * 2;
    let inner = (width - frame * 2).max(12);
    let wanted_bar = (inner / 14).max(metrics.rule_thickness() * 4);
    // A point is a target for a finger and is never narrower than one. On a
    // panel whose page is narrower than twelve of those, the board takes
    // some of the margin, narrows its bar first, and stays centred on the
    // panel with a sliver of paper either side of its frame.
    let point = ((inner - wanted_bar) / 12).max(metrics.touch_target_minimum());
    let room = metrics.width - frame * 2 - point * 12 - metrics.space(Space::Tight) * 2;
    let bar = wanted_bar.min(room).max(metrics.rule_thickness() * 4);
    let mut point_height = point * 10 / 3;
    if landscape::compact(metrics) {
        let available = height / 2 - frame - numbers;
        point_height = point_height.min(available.max(metrics.touch_target_minimum()));
    }
    let board_width = point * 12 + bar + frame * 2;
    let left = if board_width <= width {
        x + (width - board_width) / 2
    } else {
        (metrics.width - board_width) / 2
    };
    let top = y + numbers;
    let board_height = point_height * 2 + frame * 2;
    layout.nodes.push(LayoutNode {
        id,
        rect: Rect {
            x: left,
            y: top,
            width: board_width,
            height: board_height,
        },
        kind: LayoutKind::BackgammonFrame,
        text_lines: Vec::new(),
    });
    layout.nodes.push(LayoutNode {
        id,
        rect: Rect {
            x: left + frame + point * 6,
            y: top,
            width: bar,
            height: board_height,
        },
        kind: LayoutKind::BackgammonFrame,
        text_lines: Vec::new(),
    });
    for (position, cell) in cells.iter().take(24).enumerate() {
        if layout.nodes.len() + 3 > MAX_LAYOUT_NODES {
            break;
        }
        let position = i32::try_from(position).unwrap_or(0);
        let column = position % 12;
        let from_top = position < 12;
        let rect = Rect {
            x: left + frame + column * point + if column >= 6 { bar } else { 0 },
            y: if from_top {
                top + frame
            } else {
                top + frame + point_height
            },
            width: point,
            height: point_height,
        };
        // Neighbouring points alternate, and so do the two points facing
        // each other across the board.
        let dark = (column % 2 == 0) == from_top;
        layout.nodes.push(LayoutNode {
            id,
            rect,
            kind: LayoutKind::Cell(
                cell.action,
                CellStyle::BackgammonPoint { from_top, dark },
                cell.selected,
            ),
            text_lines: Vec::new(),
        });
        if let Some(glyph) = cell.glyph {
            let count = cell
                .label
                .split_whitespace()
                .nth(3)
                .and_then(|count| count.parse::<u8>().ok())
                .unwrap_or(1)
                .clamp(1, 15);
            layout.nodes.push(LayoutNode {
                id,
                rect,
                kind: LayoutKind::BackgammonStack(glyph, count, from_top),
                text_lines: vec![cell.label.clone()],
            });
        }
        if let Some(number) = cell.corner {
            layout.nodes.push(LayoutNode {
                id,
                rect: Rect {
                    x: rect.x,
                    y: if from_top { y } else { top + board_height },
                    width: point,
                    height: numbers,
                },
                kind: LayoutKind::PointNumber(cell.tone),
                text_lines: vec![number.to_string()],
            });
        }
    }
    y + board_height + numbers * 2
}

fn draw_backgammon_stack(
    surface: &mut Surface,
    glyph: Glyph,
    count: u8,
    from_top: bool,
    rect: Rect,
    clip: Rect,
) {
    let drawn = count.min(5);
    // Keep five discs within their point even when the panel is short.
    let side = (rect.width * 7 / 10).min((rect.height - 4) * 3 / 11).max(1);
    let step = (side * 2 / 3).max(1);
    for index in 0..i32::from(drawn) {
        let y = if from_top {
            rect.y + 4 + index * step
        } else {
            rect.y + rect.height - side - 4 - index * step
        };
        let disc = Rect {
            x: rect.x + (rect.width - side) / 2,
            y,
            width: side,
            height: side,
        };
        let ink = if glyph == Glyph::LegalPoint {
            tone::MUTED
        } else {
            tone::INK
        };
        if let Some(ground) = vector::piece_ground(glyph) {
            draw_vector(surface, &ground, disc, clip, tone::PAPER);
        }
        draw_vector(surface, &vector::shapes(glyph), disc, clip, ink);
        if glyph == Glyph::BlackDraughtsKing {
            draw_vector(surface, &vector::king_inlay(), disc, clip, tone::PAPER);
        }
        // Past five the stack would run into the middle of the board, so the
        // fifth checker carries how many there are, the way a printed
        // diagram writes the count on the outermost checker.
        if count > 5 && index == 4 {
            let ink = if glyph == Glyph::BlackDisc {
                tone::PAPER
            } else {
                tone::INK
            };
            draw_centered(
                surface,
                &[count.to_string()],
                disc,
                FontSize::Caption,
                ink,
                clip,
            );
        }
    }
}

/// The horizontal run of a rounded rectangle on one of its rows, as a rect one
/// pixel tall, or `None` for a row outside the shape.
fn rounded_row(rect: Rect, radius: i32, row: i32) -> Option<Rect> {
    if row < 0 || row >= rect.height || rect.width <= 0 {
        return None;
    }
    let radius = radius.clamp(0, min(rect.width, rect.height) / 2);
    let inset = corner_inset(radius, min(row, rect.height - 1 - row));
    let width = rect.width - inset * 2;
    (width > 0).then(|| Rect {
        x: rect.x.saturating_add(inset),
        y: rect.y.saturating_add(row),
        width,
        height: 1,
    })
}

/// Fills a rectangle whose corners have been taken off.
fn fill_rounded_clipped(
    surface: &mut Surface,
    rect: Rect,
    radius: i32,
    paint: impl Into<Paint>,
    clip: Rect,
) {
    let paint = paint.into();
    for row in 0..rect.height {
        if let Some(span) = rounded_row(rect, radius, row) {
            fill_clipped(surface, span, paint, clip);
        }
    }
}

/// Outlines a rectangle whose corners have been taken off.
///
/// The border is the difference between the shape and the same shape inset by
/// the thickness, so it keeps its width around the curve instead of thickening
/// at the corners the way a per-row inset would. Only the ring is painted, so
/// whatever is inside the control is left alone.
fn stroke_rounded_clipped(
    surface: &mut Surface,
    rect: Rect,
    radius: i32,
    paint: impl Into<Paint>,
    thickness: i32,
    clip: Rect,
) {
    let paint = paint.into();
    let thickness = thickness
        .max(1)
        .min(rect.width.max(1) / 2)
        .min(rect.height.max(1) / 2);
    let inner = Rect {
        x: rect.x.saturating_add(thickness),
        y: rect.y.saturating_add(thickness),
        width: rect.width - thickness * 2,
        height: rect.height - thickness * 2,
    };
    for row in 0..rect.height {
        let Some(outer) = rounded_row(rect, radius, row) else {
            continue;
        };
        match rounded_row(inner, radius - thickness, row - thickness) {
            Some(hole) => {
                fill_clipped(
                    surface,
                    Rect {
                        width: hole.x - outer.x,
                        ..outer
                    },
                    paint,
                    clip,
                );
                let right = hole.x.saturating_add(hole.width);
                fill_clipped(
                    surface,
                    Rect {
                        x: right,
                        width: outer.x + outer.width - right,
                        ..outer
                    },
                    paint,
                    clip,
                );
            }
            None => fill_clipped(surface, outer, paint, clip),
        }
    }
}

fn draw_lines(
    surface: &mut Surface,
    lines: &[String],
    x: i32,
    y: i32,
    size: FontSize,
    tone: u8,
    clip: Rect,
) {
    draw_lines_in(surface, lines, x, y, size, Face::Text, tone, clip);
}

/// The same, in a named face.
#[allow(clippy::too_many_arguments)]
fn draw_lines_in(
    surface: &mut Surface,
    lines: &[String],
    x: i32,
    mut y: i32,
    size: FontSize,
    face: Face,
    tone: u8,
    clip: Rect,
) {
    for line in lines {
        draw_text_in(surface, line, x, y, size, face, tone, clip);
        y = y.saturating_add(size.line_height_in(face));
    }
}

/// Draws finished text: muted, with a rule through the middle of each line.
///
/// The strike is drawn only as wide as the text it crosses rather than the
/// whole column, because a line that runs past the last word looks like a
/// separator rather than a cancellation. It is a rule thickness, not one pixel:
/// a single pixel is under a tenth of a millimetre at this density and simply
/// is not there.
fn draw_struck_lines(
    surface: &mut Surface,
    lines: &[String],
    rect: Rect,
    metrics: &DisplayMetrics,
    size: FontSize,
    face: Face,
    clip: Rect,
) {
    let mut y = rect.y;
    let thickness = metrics.rule_thickness();
    for line in lines {
        draw_text_in(surface, line, rect.x, y, size, face, tone::MUTED, clip);
        let width = min(measure_text_in(line, size, face).0, rect.width);
        // Through the middle of the letters rather than the middle of the line
        // box, which sits under the baseline and reads as an underline.
        let middle = y
            .saturating_add(size.line_height_in(face) / 2)
            .saturating_sub(thickness / 2);
        fill_clipped(
            surface,
            Rect {
                x: rect.x,
                y: middle,
                width,
                height: thickness,
            },
            tone::MUTED,
            clip,
        );
        y = y.saturating_add(size.line_height_in(face));
    }
}

/// Draw a line in the installed interface face, clipped to the supplied area.
/// Coordinates and the clip are in surface pixels.
pub fn draw_text(
    surface: &mut Surface,
    text: &str,
    x: i32,
    y: i32,
    size: FontSize,
    tone: u8,
    clip: Rect,
) {
    draw_text_in(surface, text, x, y, size, Face::Text, tone, clip);
}

/// The advance every digit is given when a figure has to hold still.
///
/// The text face spaces its digits proportionally: at body size a one is
/// fifteen pixels and a zero is twenty-four. That is right for a digit inside
/// a sentence, and wrong for the clock, which is the only text on the panel
/// that changes while everything around it stays. Going from 07:59 to 08:00
/// makes the figure wider, so the colon and the minutes step sideways, and the
/// panel repaints the whole field rather than the digits that actually
/// changed.
///
/// The face carries no tabular set to switch to, so the cell is synthesised:
/// the widest digit's advance, with each digit centred in it. Only figures
/// that tick are drawn this way. A one padded to the width of a zero stands in
/// a visible gap, which is a fair price for a clock that does not twitch and a
/// bad one for a chapter number in a title.
fn digit_cell(size: FontSize, face: Face) -> i32 {
    ('0'..='9')
        .map(|digit| measure_text_in(&digit.to_string(), size, face).0)
        .max()
        .unwrap_or(0)
}

/// Whether a chip's label is a figure that counts down while the screen
/// around it stays, a game clock's minutes and seconds.
///
/// A clock in a chip was set like any word, so its digits took their own
/// widths and the figure shifted every time one changed, beside a status band
/// clock that holds still. Set on a fixed advance it holds still too.
fn ticking_figure(label: &str) -> bool {
    label.contains(':')
        && label.starts_with(|character: char| character.is_ascii_digit())
        && label
            .chars()
            .all(|character| character.is_ascii_digit() || matches!(character, ':' | '.'))
}

/// How wide a chip's label is set. A clock is measured on its fixed advance,
/// so its chip keeps one width while it runs.
fn chip_label_width(label: &str) -> i32 {
    if ticking_figure(label) {
        figures_width(label, FontSize::Caption, Face::Text)
    } else {
        measure_text(label, FontSize::Caption).0
    }
}

/// The width `draw_figures` will take, which does not depend on which digits
/// these are.
fn figures_width(text: &str, size: FontSize, face: Face) -> i32 {
    let cell = digit_cell(size, face);
    text.chars().fold(0, |width, character| {
        let advance = if character.is_ascii_digit() {
            cell
        } else {
            measure_text_in(&character.to_string(), size, face).0
        };
        width.saturating_add(advance)
    })
}

/// Draws a figure with its digits on a common advance, so that it counts
/// without moving.
///
/// Everything that is not a digit keeps the width the face gave it, so a colon
/// stays as tight as it was drawn to be.
#[allow(clippy::too_many_arguments)]
fn draw_figures(
    surface: &mut Surface,
    text: &str,
    x: i32,
    y: i32,
    size: FontSize,
    face: Face,
    tone: u8,
    clip: Rect,
) {
    let cell = digit_cell(size, face);
    let mut pen = x;
    let mut buffer = [0_u8; 4];
    for character in text.chars() {
        let glyph = &*character.encode_utf8(&mut buffer);
        let natural = measure_text_in(glyph, size, face).0;
        if character.is_ascii_digit() {
            draw_text_in(
                surface,
                glyph,
                pen + (cell - natural) / 2,
                y,
                size,
                face,
                tone,
                clip,
            );
            pen = pen.saturating_add(cell);
        } else {
            draw_text_in(surface, glyph, pen, y, size, face, tone, clip);
            pen = pen.saturating_add(natural);
        }
    }
}

/// Sets one row of a terminal, cell by cell where it has to be.
///
/// A row of letters in plain ink is set in one pass, exactly as every row was
/// before styles, so a terminal without them draws the frame it always did.
/// Box, block and braille characters are drawn as shapes filling their cells,
/// and a character the face lacks is set as the nearest it has.
#[allow(clippy::too_many_arguments)]
fn draw_terminal_line(
    surface: &mut Surface,
    line: &str,
    x: i32,
    y: i32,
    paint: Paint,
    solid: Paint,
    bold: bool,
    clip: Rect,
) {
    with_text_scale(reading_scale(), || {
        draw_terminal_cells(surface, line, x, y, paint, solid, bold, clip);
    });
}

/// [`draw_terminal_line`] with the terminal's own size already in force.
#[allow(clippy::too_many_arguments)]
fn draw_terminal_cells(
    surface: &mut Surface,
    line: &str,
    x: i32,
    y: i32,
    paint: Paint,
    solid: Paint,
    bold: bool,
    clip: Rect,
) {
    let (cell_width, cell_height) = mono_cell(TERMINAL_SIZE);
    let drawable = |character: char| {
        character.is_ascii()
            || with_typesetter(Face::Mono, |typesetter| {
                typesetter.has_glyph(character, Face::Mono)
            })
            .unwrap_or(true)
    };
    let simple = line
        .chars()
        .all(|character| !terminal_cells::is_shape(character) && drawable(character));
    let set = |surface: &mut Surface, text: &str, at: i32| {
        for offset in if bold { 0..2 } else { 0..1 } {
            draw_text_paint(surface, text, at + offset, y, paint, clip);
        }
    };
    if simple {
        set(surface, line, x);
        return;
    }
    let mut column = 0_i32;
    let mut run = String::new();
    let mut run_start = 0_i32;
    for character in line.chars() {
        let width = UnicodeWidthChar::width(character).unwrap_or(0) as i32;
        if width == 0 {
            run.push(character);
            continue;
        }
        let character = if terminal_cells::is_shape(character) || drawable(character) {
            character
        } else {
            terminal_cells::stand_in(character)
        };
        let cell = Rect {
            x: x + column * cell_width,
            y,
            width: cell_width * width,
            height: cell_height,
        };
        if terminal_cells::is_shape(character) {
            if !run.is_empty() {
                set(surface, &run, x + run_start * cell_width);
                run.clear();
            }
            terminal_cells::draw_shape(surface, character, cell, solid, clip);
        } else {
            if run.is_empty() {
                run_start = column;
            }
            run.push(character);
        }
        column += width;
    }
    if !run.is_empty() {
        set(surface, &run, x + run_start * cell_width);
    }
}

/// [`draw_text_in`] in a colour as well as a grey, at the terminal's size.
fn draw_text_paint(surface: &mut Surface, text: &str, x: i32, y: i32, paint: Paint, clip: Rect) {
    match paint {
        Paint::Grey(value) => {
            draw_text_in(surface, text, x, y, TERMINAL_SIZE, Face::Mono, value, clip);
        }
        Paint::Colour(rgb) => {
            if with_typesetter(Face::Mono, |typesetter| {
                typesetter.draw(
                    text,
                    x,
                    y,
                    TERMINAL_SIZE,
                    Face::Mono,
                    &mut |px, py, coverage| {
                        if coverage > 0 && clip.contains(px, py) {
                            surface.blend_colour(px, py, rgb, coverage);
                        }
                    },
                );
            })
            .is_none()
            {
                draw_fallback_text(surface, text, x, y, TERMINAL_SIZE, luma(rgb), None, clip);
            }
        }
    }
}

/// Draws one run of text in a chosen face.
#[allow(clippy::too_many_arguments)]
fn draw_text_in(
    surface: &mut Surface,
    text: &str,
    x: i32,
    y: i32,
    size: FontSize,
    face: Face,
    tone: u8,
    clip: Rect,
) {
    if with_typesetter(face, |typesetter| {
        typesetter.draw_rows(text, x, y, size, face, &mut |x, y, coverage| {
            surface.blend_row(x, y, tone, coverage, clip);
        });
    })
    .is_some()
    {
        return;
    }
    draw_fallback_text(surface, text, x, y, size, tone, None, clip);
}

#[allow(clippy::too_many_arguments)]
/// How far a pixel of an emphasised run moves sideways, `down` pixels below
/// the top of a line `line` pixels tall.
///
/// The upright glyphs are leaned about the middle of the line, the top a
/// fourteenth of a line right and the foot as far left, rather than about
/// the foot. Leaned about the foot, the top of the last letter went a whole
/// seventh of a line into the space after the word, and "very remarkable"
/// read as one word. The run keeps the advance it was measured with, so
/// wrapping, links and selection all stay where they were.
fn emphasis_skew(line: i32, down: i32) -> i32 {
    let line = line.max(1);
    (line / 2 - down.clamp(0, line)) / 7
}

#[allow(clippy::too_many_arguments)]
fn draw_rich_text(
    surface: &mut Surface,
    text: &str,
    rect: Rect,
    size: FontSize,
    face: Face,
    presentation: TextPresentation,
    tone: u8,
    clip: Rect,
) {
    let line = size.line_height_in(face).max(1);
    // A raised or lowered run is set small, inside the line it belongs to.
    // It used to be drawn at the size of the text and moved a quarter of a
    // line, which put the top of a note's number into the line above and
    // made a paragraph with a citation in every sentence look as though its
    // lines had been set at two different leadings. The layout places the
    // run by the width it has at this size, so what follows it stands close.
    if let Some(font) = presentation.book_font {
        return with_reading_font(Some(font), || {
            draw_rich_text(
                surface,
                text,
                rect,
                size,
                face,
                TextPresentation {
                    book_font: None,
                    ..presentation
                },
                tone,
                clip,
            );
        });
    }
    let caps;
    let text = if presentation.small_caps {
        caps = text.to_uppercase();
        &caps
    } else {
        text
    };
    let size = run_size(size, presentation);
    let vertical = if presentation.superscript {
        -line / 16
    } else if presentation.small_caps {
        line.saturating_sub(size.line_height_in(face)) * 4 / 5
    } else if presentation.subscript {
        line.saturating_sub(size.line_height_in(face))
            .saturating_add(line / 12)
    } else {
        0
    };
    let y = rect.y.saturating_add(vertical);
    // A real italic is already slanted; leaning it again would set it at
    // twice the angle its designer drew.
    let italic = presentation.emphasis && sets_true_italic(face);
    let plain = !presentation.emphasis && !presentation.strong && presentation.foreground.is_none();
    if with_typesetter(face, |typesetter| {
        if plain {
            typesetter.draw_rows(text, rect.x, y, size, face, &mut |x, y, coverage| {
                surface.blend_row(x, y, tone, coverage, clip);
            });
            return;
        }
        let mut plot = |pixel_x: i32, pixel_y: i32, coverage: u8| {
            let skew = if presentation.emphasis && !italic {
                emphasis_skew(line, pixel_y - y)
            } else {
                0
            };
            let x = pixel_x.saturating_add(skew);
            if coverage > 0 && clip.contains(x, pixel_y) {
                blend_run_ink(surface, x, pixel_y, tone, presentation.foreground, coverage);
                if presentation.strong && clip.contains(x + 1, pixel_y) {
                    blend_run_ink(
                        surface,
                        x + 1,
                        pixel_y,
                        tone,
                        presentation.foreground,
                        coverage,
                    );
                }
            }
        };
        if italic {
            typesetter.draw_italic(text, rect.x, y, size, face, &mut plot);
        } else {
            typesetter.draw(text, rect.x, y, size, face, &mut plot);
        }
    })
    .is_none()
    {
        draw_fallback_text(
            surface,
            text,
            rect.x,
            y,
            size,
            tone,
            presentation.foreground,
            clip,
        );
        if presentation.strong {
            draw_fallback_text(
                surface,
                text,
                rect.x + 1,
                y,
                size,
                tone,
                presentation.foreground,
                clip,
            );
        }
    }
    if presentation.underline {
        fill_clipped(
            surface,
            Rect {
                x: rect.x,
                y: rect.y.saturating_add(line).saturating_sub(2),
                width: rect.width,
                height: 1,
            },
            tone,
            clip,
        );
    }
}

/// Draws with the built-in bitmap when no typeface is installed.
///
/// This is uppercase-only and coarse on purpose: it exists so that a host test
/// or a bare simulator still produces a deterministic image, not because it is
/// fit to put in front of a reader.
/// The last-resort face, for a panel whose typesetter could not be built.
///
/// It takes the run's authored ink for the same reason the typeset path does:
/// a page drawn without fonts must still be the page that was asked for, and a
/// coloured run that turns black only when the fonts are missing is a bug that
/// shows up on exactly the device nobody can debug.
#[allow(clippy::too_many_arguments)]
fn draw_fallback_text(
    surface: &mut Surface,
    text: &str,
    mut x: i32,
    y: i32,
    size: FontSize,
    tone: u8,
    ink: Option<[u8; 3]>,
    clip: Rect,
) {
    let scale = size.scale();
    for character in text.chars() {
        let glyph = glyph(character);
        for (row, pattern) in glyph.iter().copied().enumerate() {
            for column in 0..5 {
                if pattern & (1 << (4 - column)) != 0 {
                    let pixel = Rect {
                        x: x.saturating_add(column * scale),
                        y: y.saturating_add(
                            i32::try_from(row).unwrap_or(i32::MAX).saturating_mul(scale),
                        ),
                        width: scale,
                        height: scale,
                    };
                    if let Some(pixel) = pixel.intersection(clip) {
                        for pixel_y in pixel.y..pixel.y.saturating_add(pixel.height) {
                            for pixel_x in pixel.x..pixel.x.saturating_add(pixel.width) {
                                blend_run_ink(surface, pixel_x, pixel_y, tone, ink, 255);
                            }
                        }
                    }
                }
            }
        }
        x = x.saturating_add(6 * scale);
    }
}

fn glyph(character: char) -> [u8; 7] {
    match character.to_ascii_uppercase() {
        'A' => [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'B' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110,
        ],
        'C' => [
            0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110,
        ],
        'D' => [
            0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110,
        ],
        'E' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
        'F' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'G' => [
            0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110,
        ],
        'H' => [
            0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'I' => [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b11111,
        ],
        'J' => [
            0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100,
        ],
        'K' => [
            0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001,
        ],
        'L' => [
            0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
        ],
        'M' => [
            0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
        ],
        'N' => [
            0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001,
        ],
        'O' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'P' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'Q' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101,
        ],
        'R' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
        ],
        'S' => [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        'T' => [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'U' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'V' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100,
        ],
        'W' => [
            0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b10101, 0b01010,
        ],
        'X' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001,
        ],
        'Y' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'Z' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111,
        ],
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
        ],
        '3' => [
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b00001, 0b00001, 0b11110,
        ],
        '6' => [
            0b01110, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110,
        ],
        '.' => [0, 0, 0, 0, 0, 0b00110, 0b00110],
        ':' => [0, 0b00110, 0b00110, 0, 0b00110, 0b00110, 0],
        '-' => [0, 0, 0, 0b11111, 0, 0, 0],
        '+' => [0, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0, 0b00100],
        _ => [0, 0, 0, 0, 0, 0, 0],
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod page_turn_tests;

#[cfg(test)]
mod chrome_tests;

#[cfg(test)]
mod row_tests;

#[cfg(test)]
mod authored_ink_tests;
#[cfg(test)]
mod controls_tests;

#[cfg(test)]
mod tile_tests;

#[cfg(test)]
mod struck_tests;

#[cfg(test)]
mod choice_tests;

#[cfg(test)]
mod loading_tests;

#[cfg(test)]
mod prose_tests;

#[cfg(test)]
mod orientation_tests;

#[cfg(test)]
mod press_feedback_tests;

#[cfg(test)]
mod figure_tests;

#[cfg(test)]
#[path = "colour_orientation_tests.rs"]
mod colour_orientation_tests;

#[cfg(test)]
mod colour_tests;
#[cfg(test)]
mod sweep_tests;
#[cfg(test)]
mod terminal_cells_tests;
#[cfg(test)]
mod terminal_field_tests;
