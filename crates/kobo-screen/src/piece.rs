//! One thing on the screen, copied out of the program it is in.

use unicode_normalization::UnicodeNormalization as _;

/// A rectangle on the screen, from its top left, in the screen's own points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    #[must_use]
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    #[must_use]
    pub fn right(&self) -> f64 {
        self.x + self.width
    }

    #[must_use]
    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }

    #[must_use]
    pub fn middle(&self) -> f64 {
        self.y + self.height / 2.0
    }

    #[must_use]
    pub fn centre(&self) -> f64 {
        self.x + self.width / 2.0
    }

    #[must_use]
    pub fn area(&self) -> f64 {
        self.width * self.height
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }

    #[must_use]
    pub fn holds(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    /// What two have in common, and nothing when they only touch.
    #[must_use]
    pub fn shared(&self, other: &Self) -> Option<Self> {
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        (right > left && bottom > top).then(|| Self::new(left, top, right - left, bottom - top))
    }

    /// The smallest that holds both.
    #[must_use]
    pub fn with(&self, other: &Self) -> Self {
        let left = self.x.min(other.x);
        let top = self.y.min(other.y);
        Self::new(
            left,
            top,
            self.right().max(other.right()) - left,
            self.bottom().max(other.bottom()) - top,
        )
    }

    /// The smallest that holds all of them, or nothing when there are none.
    #[must_use]
    pub fn around<'a>(all: impl IntoIterator<Item = &'a Self>) -> Option<Self> {
        all.into_iter()
            .fold(None, |held: Option<Self>, next| match held {
                Some(held) => Some(held.with(next)),
                None => Some(*next),
            })
    }
}

/// What a piece is.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Role {
    /// A run of words.
    Text,
    Link,
    /// A box. What sort of box is said by its [`Kind`].
    #[default]
    Group,
    Heading,
    Image,
    List,
    /// The bullet or the number an item of a list begins with.
    Marker,
    Table,
    Row,
    Cell,
    /// A field of several lines, or the text of a word processor.
    TextArea,
    Quote,
    /// A page in a browser, or one inside another.
    Page,
    Canvas,
    Button,
    /// A button that opens a list.
    Choice,
    MenuButton,
    Field,
    Combo,
    Check,
    Radio,
    Slider,
    Stepper,
    Switch,
    Disclosure,
    MenuItem,
    Tabs,
    /// Bars, menus and marks that are the program's and say nothing.
    Furniture,
}

impl Role {
    /// Something to operate and not to read.
    #[must_use]
    pub fn is_operated(self) -> bool {
        self.is_control()
            || matches!(
                self,
                Self::Stepper | Self::Switch | Self::Disclosure | Self::MenuItem
            )
    }

    /// Something to operate that is seen to be so at a glance.
    #[must_use]
    pub fn is_control(self) -> bool {
        matches!(
            self,
            Self::Button
                | Self::Choice
                | Self::MenuButton
                | Self::Field
                | Self::Combo
                | Self::Check
                | Self::Radio
                | Self::Slider
                | Self::Tabs
        )
    }
}

/// What a box is for, when the page says.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Kind {
    #[default]
    Plain,
    /// Something the page says of it that changes nothing here.
    Other,
    // Parts of a page.
    Navigation,
    Banner,
    Foot,
    Beside,
    Main,
    Article,
    Search,
    // Things laid over it.
    Dialog,
    Alert,
    Tip,
    // Ways of setting words.
    Strong,
    Emphasis,
    Code,
    Raised,
    Lowered,
    Struck,
    Inserted,
    // Blocks.
    Listing,
    Quote,
    Figure,
    /// What is said of a picture, where the page says that it is.
    Caption,
    Video,
    Audio,
    Terms,
    Term,
    Meaning,
    // A cell that is the head of its row or column.
    Head,
    // Formulas, by the names their own markup has.
    Math,
    Fraction,
    SquareRoot,
    Root,
    Scripts,
    UnderOver,
    MathTable,
    MathRow,
    MathCell,
    MathText,
    Identifier,
    Number,
    Operator,
}

/// Whether a box is part of the line it is in, where the program says.
///
/// A browser on a Mac does not, and there it is told by where things were
/// drawn.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Flow {
    #[default]
    Unsaid,
    InLine,
    Alone,
}

/// One thing on the screen, so that everything decided about it can be
/// decided away from the program it came from, and held to an example.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Piece {
    pub role: Role,
    pub kind: Kind,
    /// Said of a whole page, it also promises that every line the page ended
    /// on purpose has a line end in its words.
    pub flow: Flow,
    /// What it says: the letters of a run of text, or all of a text area's.
    pub value: String,
    pub title: String,
    /// What it is called for somebody who cannot see it.
    pub label: String,
    /// Where a link goes, or where a picture came from.
    pub address: String,
    /// A heading's depth.
    pub level: u8,
    pub frame: Rect,
    /// The names a page gives its boxes.
    pub id: String,
    pub class: String,
    pub children: Vec<Piece>,
}

impl Piece {
    #[must_use]
    pub fn new(role: Role) -> Self {
        Self {
            role,
            ..Self::default()
        }
    }

    /// The page without what is put in front of it and sold in it.
    #[must_use]
    pub fn cleared(self) -> Self {
        crate::adverts::removed(crate::notices::removed(self))
    }

    /// Letters in it, wherever they are.
    pub(crate) fn letters(&self) -> usize {
        count(&self.value) + letters(&self.children)
    }

    /// Whether there is a word in it.
    pub(crate) fn says(&self) -> bool {
        self.value.chars().any(|letter| !letter.is_whitespace())
            || self.children.iter().any(Self::says)
    }

    /// Every word in it, run together.
    pub(crate) fn said(&self) -> String {
        if self.role == Role::Text {
            return self
                .value
                .trim_matches(|letter: char| letter.is_whitespace() && !is_line_end(letter))
                .to_owned();
        }
        self.children.iter().map(Self::said).collect()
    }
}

/// Whether a letter ends a line and is not a space in one.
pub(crate) fn is_line_end(letter: char) -> bool {
    matches!(
        letter,
        '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

pub(crate) fn letters(pieces: &[Piece]) -> usize {
    pieces.iter().map(Piece::letters).sum()
}

pub(crate) fn count(words: &str) -> usize {
    if words.is_ascii() {
        words.len()
    } else {
        words.chars().count()
    }
}

/// The same words with every accent joined to its letter, and in letters a
/// typeface has.
///
/// Some pages write "ñ" as an "n" and a tilde to be put over it. Few
/// typefaces place one well, and on the reader the two stood apart. The
/// slanted and the heavy letters that formulas have to themselves, which some
/// people write their posts in as well, are in hardly any typeface at all.
#[must_use]
pub fn joined(words: String) -> String {
    // The marks to be put over a letter all begin with one of two bytes, and
    // the letters of formulas with another.
    if words.bytes().any(|byte| matches!(byte, 0xcc | 0xcd | 0xf0)) {
        let mut out = String::with_capacity(words.len());
        for letter in words.nfc() {
            if ('\u{1d400}'..='\u{1d7ff}').contains(&letter) {
                out.extend(std::iter::once(letter).nfkc());
            } else {
                out.push(letter);
            }
        }
        out
    } else {
        words
    }
}
