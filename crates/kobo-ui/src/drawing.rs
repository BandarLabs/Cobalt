//! A page an application draws whole, as one picture, when what it shows is
//! set by the panel it fills: a book's cover beside its name on a ground of
//! its own, a year of days, a number large enough to be the page.
//!
//! Measured in units that are as large on every reader: a six inch one is
//! [`ACROSS`] of them wide and a larger one more. So a letter or a button is
//! drawn once and is the size of a letter or a button everywhere, and what a
//! larger panel has more of is room. How much is asked of [`Drawing::across`]
//! and [`Drawing::height`], and [`Room::fit`] says how many of a thing go in.
//!
//! Nothing here is laid out for the caller and nothing here can be tapped.
//! [`Drawing::link`] turns a part of the page into the picture link that is.
#![allow(
    clippy::cast_precision_loss,
    reason = "a page is about a thousand units each way"
)]

use super::lettering::{Cut, Style};
use super::wallpaper::{ground, put};
use super::{
    luma, typesetter, vector, Accent, ActionId, DisplayMetrics, Face, Glyph, PictureLink, Surface,
};
use kobo_image::Picture;

/// How many units wide a six inch reader is, held upright.
pub const ACROSS: i32 = 1072;

/// How large a page is.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Room {
    /// In pixels.
    pub width: u32,
    pub height: u32,
    /// In units, which are three hundred to the inch and a little larger on a
    /// panel that is held further away.
    pub across: i32,
}

impl Room {
    /// `height` pixels of a panel, all the way across it.
    #[must_use]
    pub fn on(metrics: &DisplayMetrics, height: u32) -> Self {
        let width = metrics.width.max(1);
        let across = width * 300 / metrics.pixels_per_inch.max(1);
        Self {
            width: u32::try_from(width).unwrap_or(1),
            height,
            // Six inch readers differ from one another by a unit or two.
            across: if across < ACROSS + 16 { ACROSS } else { across },
        }
    }

    /// The same page with `pixels` fewer down it.
    #[must_use]
    pub const fn less(self, pixels: u32) -> Self {
        Self {
            height: self.height.saturating_sub(pixels),
            ..self
        }
    }

    #[must_use]
    pub const fn pixels(self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// How far down it goes, in units.
    #[must_use]
    pub fn down(self) -> i32 {
        i32::try_from(
            u64::from(self.height) * u64::from(self.across.unsigned_abs())
                / u64::from(self.width.max(1)),
        )
        .unwrap_or(i32::MAX)
    }

    /// How many things at least `each` units long go into `length`, and never
    /// fewer than `least`.
    #[must_use]
    pub fn fit(length: i32, each: i32, least: i32) -> i32 {
        (length / each.max(1)).max(least)
    }

    /// Where a point of the page is, in units, given it in pixels.
    #[must_use]
    pub fn at(self, (x, y): (u32, u32)) -> (i32, i32) {
        let units = |pixels: u32| {
            i32::try_from(
                u64::from(pixels) * u64::from(self.across.unsigned_abs())
                    / u64::from(self.width.max(1)),
            )
            .unwrap_or(i32::MAX)
        };
        (units(x), units(y))
    }
}

/// A page that is on no reader: one to keep as a file. It is [`ACROSS`] wide
/// whatever its pixels.
impl From<(u32, u32)> for Room {
    fn from((width, height): (u32, u32)) -> Self {
        Self {
            width,
            height,
            across: ACROSS,
        }
    }
}

/// What a line of a drawn page is set in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Letters {
    /// The reading face, heavy: names, headlines and large numbers.
    Title,
    /// The reading face as a book sets it.
    Reading,
    /// The interface's own face.
    Plain,
}

impl Letters {
    /// The face and its cut, then how tall its capitals are and how far its
    /// baseline is below the top of a line, in thousandths of the size.
    const fn parts(self) -> (Face, Cut, i32, i32) {
        match self {
            Self::Title => (Face::Reading, Cut::Heavy, 700, 1177),
            Self::Reading => (Face::Reading, Cut::Regular, 700, 1177),
            Self::Plain => (Face::Text, Cut::Regular, 668, 950),
        }
    }
}

/// Part of a page, in units.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Part {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Part {
    #[must_use]
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// A picture to set on a page, as an application keeps its covers.
#[derive(Clone, Copy, Debug)]
pub struct Art<'a> {
    pub width: u32,
    pub height: u32,
    pub grey: &'a [u8],
    pub colour: Option<&'a [u8]>,
}

/// What a book's cover is drawn from.
#[derive(Clone, Copy, Debug)]
pub enum Jacket<'a> {
    /// Its own, cut to the shape of a book.
    Own(Art<'a>),
    /// Its own, shown whole because cutting it would take letters off it: a
    /// square one.
    Whole(Art<'a>),
    /// Its name on a ground of its own.
    Lettered([u8; 3]),
}

/// The ground of the cover of a book that has none of its own. It goes by
/// what the book is called where it is kept, so it is the same book wherever
/// it is shown.
#[must_use]
pub fn cover_ground(id: &str, colour: bool) -> [u8; 3] {
    const GREYS: [[u8; 3]; 4] = [[68; 3], [204; 3], [238; 3], [34; 3]];
    const PAPERS: [[u8; 3]; 8] = [
        [0x88, 0xBB, 0xEE], // cornflower
        [0xEE, 0x99, 0x77], // terracotta
        [0x88, 0xCC, 0xAA], // sage
        [0xEE, 0xBB, 0x66], // ochre
        [0xBB, 0xAA, 0xDD], // lilac
        [0x77, 0xCC, 0xCC], // teal
        [0xEE, 0xAA, 0xBB], // rose
        [0xCC, 0xCC, 0x88], // olive
    ];
    let hash = ActionId::from_name(id).0 as usize;
    if colour {
        PAPERS[hash % PAPERS.len()]
    } else {
        GREYS[hash % GREYS.len()]
    }
}

/// A book as a page shows it.
#[derive(Clone, Copy, Debug)]
pub struct BookCell<'a> {
    pub jacket: Jacket<'a>,
    pub title: &'a str,
    pub author: &'a str,
    /// How far in it is, in words.
    pub state: &'a str,
    /// How far in it is, of a thousand, when that is worth a bar.
    pub read: Option<u16>,
}

/// The tones of words and of a bar on one ground: the name, what is quieter
/// than it, the bar and the rest of the bar.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Inks {
    pub title: [u8; 3],
    pub quiet: [u8; 3],
    pub bar: [u8; 3],
    pub rest: [u8; 3],
}

impl Inks {
    #[must_use]
    pub fn on(ground: [u8; 3]) -> Self {
        if luma(ground) < 128 {
            Self {
                title: [255; 3],
                quiet: [204; 3],
                bar: [255; 3],
                rest: [119; 3],
            }
        } else {
            // A strong colour has less room under it than paper or a pale
            // grey, so what is quiet there is quiet by its size alone.
            let quiet = if luma(ground) < 210 { [17; 3] } else { [85; 3] };
            Self {
                title: [0; 3],
                quiet,
                bar: [0; 3],
                rest: [170; 3],
            }
        }
    }
}

/// The line around a card and the one between its rows. The first is a tone
/// darker, so a card is seen before what divides it.
const CARD_LINE: [u8; 3] = [136; 3];
const RULE_LINE: [u8; 3] = [187; 3];

/// How far a point is outside `part` with its corners rounded off, and how
/// far inside when that is less than nothing.
fn rounded(part: Part) -> impl Fn(f32, f32) -> f32 + Copy {
    const ROUND: f32 = 16.0;
    let across = part.x as f32 + part.width as f32 / 2.0;
    let down = part.y as f32 + part.height as f32 / 2.0;
    let (wide, tall) = (part.width as f32 / 2.0, part.height as f32 / 2.0);
    move |x, y| {
        let x = (x - across).abs() - wide + ROUND;
        let y = (y - down).abs() - tall + ROUND;
        x.max(0.0).hypot(y.max(0.0)) + x.max(y).min(0.0) - ROUND
    }
}

/// A page being drawn. See the module.
pub struct Drawing {
    surface: Surface,
    size: (u32, u32),
    across: i32,
    /// What stays as it is when the page turns to paper on ink.
    kept: Vec<Part>,
}

impl Drawing {
    /// A white page of `size` pixels. `None` when there is nothing to set
    /// words with, or no such page.
    #[must_use]
    pub fn new(room: impl Into<Room>, colour: bool) -> Option<Self> {
        typesetter()?;
        let room = room.into();
        let size = room.pixels();
        let drawable = |length| (1..=8192).contains(&length);
        (drawable(size.0) && drawable(size.1)).then(|| Self::on(room, colour))
    }

    /// The same, with a typeface or without one.
    pub(crate) fn on(room: Room, colour: bool) -> Self {
        let size = room.pixels();
        let mut surface = Surface::new(size.0 as usize, size.1 as usize);
        ground(&mut surface, colour, [255; 3]);
        Self {
            surface,
            size,
            across: room.across,
            kept: Vec::new(),
        }
    }

    /// What was drawn, for a page the runtime puts on the panel itself.
    pub(crate) fn into_surface(self) -> Surface {
        self.surface
    }

    /// A page for a test, which has no typeface: every letter is a block as
    /// wide as its capitals are tall, and what is asked is where things go.
    #[cfg(test)]
    pub(crate) fn blank(room: impl Into<Room>) -> Self {
        Self::on(room.into(), false)
    }

    /// Whether what is drawn on the page keeps its colour.
    #[must_use]
    pub const fn shows_colour(&self) -> bool {
        self.surface.chroma.is_some()
    }

    /// How far down the page goes, in units.
    #[must_use]
    pub fn height(&self) -> i32 {
        self.room().down()
    }

    /// How wide the page is, in units.
    #[must_use]
    pub const fn across(&self) -> i32 {
        self.across
    }

    /// How large the page is.
    #[must_use]
    pub const fn room(&self) -> Room {
        Room {
            width: self.size.0,
            height: self.size.1,
            across: self.across,
        }
    }

    fn pixels(&self, units: i32) -> i32 {
        let across = i64::from(self.size.0);
        i32::try_from(
            (i64::from(units) * across + i64::from(self.across) / 2)
                .div_euclid(i64::from(self.across)),
        )
        .unwrap_or(i32::MAX)
    }

    fn units(&self, pixels: i32) -> i32 {
        let across = i64::from(self.size.0);
        i32::try_from((i64::from(pixels) * i64::from(self.across) + across - 1).div_euclid(across))
            .unwrap_or(i32::MAX)
    }

    /// How many pixels `part` takes, for a picture made to fit it.
    #[must_use]
    pub fn pixels_of(&self, part: Part) -> (u32, u32) {
        let across = self.pixels(part.x + part.width) - self.pixels(part.x);
        let down = self.pixels(part.y + part.height) - self.pixels(part.y);
        (
            u32::try_from(across).unwrap_or(0),
            u32::try_from(down).unwrap_or(0),
        )
    }

    /// Keeps `part` as it is drawn when the owner has a dark screen. The rest
    /// of a page turns with every other screen, so nothing has to be drawn
    /// twice. A cover or a photograph is kept without asking.
    pub fn keep(&mut self, part: Part) {
        self.kept.push(part);
    }

    /// Fills `part` with the ground of what is about to stand on it.
    ///
    /// A deep colour with white letters is what a dark screen is made of
    /// already, so it stays: turned, a dark green comes out as mint and a dark
    /// red as pink. A pale one turns and is deep in its turn. Greys all turn,
    /// or two that were told apart on paper would not be on ink.
    pub fn block(&mut self, part: Part, ground: [u8; 3]) {
        self.fill(part, ground);
        let (most, least) = (
            ground.iter().max().copied().unwrap_or(0),
            ground.iter().min().copied().unwrap_or(0),
        );
        if self.shows_colour() && most - least > 17 && luma(ground) < 128 {
            self.keep(part);
        }
    }

    /// The links that make the page turn on a dark screen, and keep what is
    /// kept. They take no taps and go before the page's own.
    #[must_use]
    pub fn turning(&self) -> Vec<PictureLink> {
        let whole = PictureLink {
            action: ActionId::PICTURE_TURNS,
            x: 0,
            y: 0,
            width: self.size.0,
            height: self.size.1,
        };
        let kept = self
            .kept
            .iter()
            .map(|part| Self::link(self.room(), *part, ActionId::PICTURE_KEEPS));
        std::iter::once(whole).chain(kept).collect()
    }

    /// The link that makes `part` of a page something to tap, kept within the
    /// page.
    #[must_use]
    pub fn link(room: impl Into<Room>, part: Part, action: ActionId) -> PictureLink {
        let room = room.into();
        let size = room.pixels();
        let at = |units: i32, most: u32| {
            u32::try_from(i64::from(units.max(0)) * i64::from(size.0) / i64::from(room.across))
                .unwrap_or(most)
                .min(most)
        };
        let (x, y) = (at(part.x, size.0), at(part.y, size.1));
        PictureLink {
            action,
            x,
            y,
            width: at(part.x + part.width, size.0).saturating_sub(x),
            height: at(part.y + part.height, size.1).saturating_sub(y),
        }
    }

    pub fn fill(&mut self, part: Part, rgb: [u8; 3]) {
        let (left, right) = (self.pixels(part.x), self.pixels(part.x + part.width));
        let (top, bottom) = (self.pixels(part.y), self.pixels(part.y + part.height));
        for y in top.max(0)..bottom {
            for x in left.max(0)..right {
                put(&mut self.surface, x, y, rgb, 255);
            }
        }
    }

    /// A line `thick` wide just inside the edge of `part`.
    pub fn frame(&mut self, part: Part, thick: i32, rgb: [u8; 3]) {
        let Part {
            x,
            y,
            width,
            height,
        } = part;
        self.fill(Part::new(x, y, width, thick), rgb);
        self.fill(Part::new(x, y + height - thick, width, thick), rgb);
        self.fill(Part::new(x, y, thick, height), rgb);
        self.fill(Part::new(x + width - thick, y, thick, height), rgb);
    }

    /// Fills what `away` says is within a shape, given how far a point is
    /// outside it. `part` holds the whole of the shape.
    pub(crate) fn shape(&mut self, part: Part, rgb: [u8; 3], away: impl Fn(f32, f32) -> f32) {
        let (left, right) = (self.pixels(part.x) - 1, self.pixels(part.x + part.width));
        let (top, bottom) = (self.pixels(part.y) - 1, self.pixels(part.y + part.height));
        let unit = self.across as f32 / self.size.0 as f32;
        for y in top.max(0)..=bottom {
            for x in left.max(0)..=right {
                let out = away((x as f32 + 0.5) * unit, (y as f32 + 0.5) * unit) / unit;
                let covered = (0.5 - out).clamp(0.0, 1.0);
                if covered > 0.0 {
                    put(&mut self.surface, x, y, rgb, (covered * 255.0) as u8);
                }
            }
        }
    }

    /// The outline of a control with round ends, `thick` wide.
    pub fn pill(&mut self, part: Part, thick: i32, rgb: [u8; 3]) {
        let radius = part.height as f32 / 2.0;
        let from = part.x as f32 + radius;
        let to = (part.x + part.width) as f32 - radius;
        let middle = part.y as f32 + radius;
        self.shape(part, rgb, |x, y| {
            let edge = (x - x.clamp(from, to)).hypot(y - middle) - radius;
            edge.max(-edge - thick as f32)
        });
    }

    /// `part` with its corners rounded off, filled.
    pub fn plate(&mut self, part: Part, rgb: [u8; 3]) {
        self.shape(part, rgb, rounded(part));
    }

    /// The thin line around things that belong together, just inside `part`.
    /// What stands in it is drawn after, and is not cut by the corners.
    pub fn card(&mut self, part: Part) {
        let edge = rounded(part);
        self.shape(part, CARD_LINE, |x, y| edge(x, y).max(-edge(x, y) - 2.5));
    }

    /// The line between two rows of a list or of a card.
    pub fn rule(&mut self, (x, y): (i32, i32), width: i32) {
        self.fill(Part::new(x, y, width, 2), RULE_LINE);
    }

    /// One of a few ways to see a page, and whether it is the one in use.
    /// Gives back the part it takes, which is as wide as its words.
    pub fn chip(&mut self, (x, y): (i32, i32), words: &str, chosen: bool) -> Part {
        let width = self.width(words, Letters::Plain, 29) + 48;
        let part = Part::new(x, y, width, 66);
        let ink = if chosen {
            self.plate(part, [34; 3]);
            [255; 3]
        } else {
            self.card(part);
            [0; 3]
        };
        self.words((x + 24, y + 16), words, Letters::Plain, 29, ink);
        part
    }

    /// A button that says what it does: on `ground` when it is the one thing
    /// to do here, and an outline on the page without.
    pub fn button(&mut self, part: Part, words: &str, size: i32, ground: Option<[u8; 3]>) {
        let edge = rounded(part);
        let ink = if let Some(ground) = ground {
            self.shape(part, ground, edge);
            Inks::on(ground).title
        } else {
            self.shape(part, [0; 3], |x, y| edge(x, y).max(-edge(x, y) - 3.0));
            [0; 3]
        };
        let words = self.shortened(words, Letters::Plain, size, part.width - 32);
        let x = part.x + (part.width - self.width(&words, Letters::Plain, size)) / 2;
        let y = part.y + (part.height - size * 12 / 10) / 2;
        self.words((x, y), &words, Letters::Plain, size, ink);
    }

    /// A button that cannot be used yet, in the place it will have when it can.
    pub fn button_off(&mut self, part: Part, words: &str, size: i32) {
        self.button(part, "", size, Some([221; 3]));
        let words = self.shortened(words, Letters::Plain, size, part.width - 32);
        let x = part.x + (part.width - self.width(&words, Letters::Plain, size)) / 2;
        let y = part.y + (part.height - size * 12 / 10) / 2;
        self.words((x, y), &words, Letters::Plain, size, [102; 3]);
    }

    /// Puts `rgb` on `part` through a stencil: `size` pixels, each covered as
    /// far as `covered` says. Made for a `part` of just that many pixels, see
    /// [`Self::pixels_of`], and not scaled to any other.
    pub fn stencil(&mut self, part: Part, size: (u32, u32), covered: &[u8], rgb: [u8; 3]) {
        let (left, top) = (self.pixels(part.x), self.pixels(part.y));
        let across = size.0.max(1) as usize;
        for (y, row) in (top..).zip(covered.chunks(across).take(size.1 as usize)) {
            for (x, &covered) in (left..).zip(row) {
                if covered > 0 {
                    put(&mut self.surface, x, y, rgb, covered);
                }
            }
        }
    }

    /// The mark of a word that opens a list under it, `size` across.
    pub fn fold(&mut self, (x, y): (i32, i32), size: i32, rgb: [u8; 3]) {
        let part = Part::new(x, y, size, size);
        let (middle, top, half) = (x as f32 + size as f32 / 2.0, y as f32, size as f32 / 2.0);
        self.shape(part, rgb, |x, y| {
            let across = (x - middle).abs();
            // Two strokes at forty-five degrees that meet at the bottom.
            let from = (across + (y - top) - half - 1.5).abs() * std::f32::consts::FRAC_1_SQRT_2;
            (from - 1.5).max(across - half)
        });
    }

    /// A magnifying glass, `part` from the rim to the end of its handle.
    pub fn glass(&mut self, part: Part, thick: i32, rgb: [u8; 3]) {
        let (x0, y0) = (part.x as f32, part.y as f32);
        let across = part.width.min(part.height) as f32;
        let half = thick as f32 / 2.0;
        let radius = across * 0.35;
        let middle = radius + half;
        let start = middle + radius * std::f32::consts::FRAC_1_SQRT_2;
        let end = across - half;
        self.shape(part, rgb, |x, y| {
            let (x, y) = (x - x0, y - y0);
            let rim = ((x - middle).hypot(y - middle) - radius).abs() - half;
            // The nearest point of a line at forty-five degrees.
            let along = x.midpoint(y).clamp(start, end);
            let handle = (x - along).hypot(y - along) - half * 1.2;
            rim.min(handle)
        });
    }

    /// How tall the part [`Self::turn`] is given has to be.
    pub const TURN: i32 = 100;

    /// Where the line under [`Self::headed`] is.
    pub const UNDER_TITLE: i32 = 168;

    /// The way to the other pages of a list, across the page at `part`: Back
    /// and More, each where there is a page that way, and between them how far
    /// along this one is. Gives back where a tap means either, which is more
    /// than the button.
    ///
    /// For a list that is not plainly a book. Somebody holding a book turns
    /// its pages unasked, and the same person takes a list that ends at the
    /// bottom of the panel for the whole of it.
    pub fn turn(&mut self, part: Part, at: usize, of: usize) -> (Option<Part>, Option<Part>) {
        const MARGIN: i32 = 48;
        const WIDE: i32 = 176;
        const HIGH: i32 = 72;
        self.rule((part.x + MARGIN, part.y), part.width - 2 * MARGIN);
        let words = format!("{} of {of}", at + 1);
        let x = part.x + (part.width - self.width(&words, Letters::Plain, 30)) / 2;
        self.words((x, part.y + 32), &words, Letters::Plain, 30, [85; 3]);
        let y = part.y + (Self::TURN - HIGH) / 2 + 2;
        let (back, more) = Self::ways(part, at, of);
        if back.is_some() {
            let button = Part::new(part.x + MARGIN, y, WIDE, HIGH);
            self.button(button, "Back", 32, None);
        }
        if more.is_some() {
            let right = part.x + part.width;
            let button = Part::new(right - MARGIN - WIDE, y, WIDE, HIGH);
            self.button(button, "More", 32, None);
        }
        (back, more)
    }

    /// Where a tap means the page before and the page after on what
    /// [`Self::turn`] draws at `part`, for a page that was drawn earlier.
    #[must_use]
    pub fn ways(part: Part, at: usize, of: usize) -> (Option<Part>, Option<Part>) {
        let third = part.width / 3;
        let there = |x| Part::new(x, part.y, third, part.height);
        (
            (at > 0).then(|| there(part.x)),
            (at + 1 < of).then(|| there(part.x + part.width - third)),
        )
    }

    /// The foot of a page `size` large, where [`Self::listed`] puts the way to
    /// the others.
    #[must_use]
    pub fn turned(size: Room) -> Part {
        Part::new(0, size.down() - Self::TURN, size.across, Self::TURN)
    }

    /// The title of one of Cobalt's own pages, what can be done to it from the
    /// right, and the line under it with a tab for each of its parts. Returns
    /// what of it can be tapped, by the names given.
    ///
    /// Library is drawn by two applications, and somebody going from the
    /// books to the audiobooks should see nothing of it move.
    pub fn headed<T: Copy>(
        &mut self,
        title: &str,
        marks: &[(T, Glyph)],
        tabs: &[(T, &str)],
        at: usize,
    ) -> Vec<(Part, T)> {
        const EDGE: i32 = 48;
        let mut links = Vec::new();
        let mut right = self.across() - EDGE;
        for (action, glyph) in marks {
            self.glyph((right - 52, 24), *glyph, 52, [0; 3]);
            links.push((Part::new(right - 74, 0, 96, 100), *action));
            right -= 100;
        }
        let title = self.shortened(title, Letters::Title, 56, right - 20 - EDGE);
        self.words((EDGE, 12), &title, Letters::Title, 56, [0; 3]);
        let line = Self::UNDER_TITLE;
        self.rule((EDGE, line), self.across() - 2 * EDGE);
        let mut x = EDGE;
        for (nth, (action, label)) in tabs.iter().enumerate() {
            let width = self.width(label, Letters::Plain, 31);
            let ink = if nth == at { [0; 3] } else { [85; 3] };
            self.words((x, line - 54), label, Letters::Plain, 31, ink);
            if nth == at {
                self.fill(Part::new(x, line - 4, width, 6), [0; 3]);
            }
            links.push((Part::new(x - 22, line - 70, width + 44, 82), *action));
            x += width + 48;
        }
        links
    }

    /// Both of what says that a list has more pages, [`Self::turn`] at the
    /// foot of this one and [`Self::how_far`] beside the list from `top` down
    /// to it, or neither where the list is all here.
    pub fn listed(&mut self, top: i32, at: usize, of: usize) {
        if of < 2 {
            return;
        }
        let foot = Self::turned(self.room());
        self.how_far(Part::new(0, top, foot.width, foot.y - top), at, of);
        self.turn(foot, at, of);
    }

    /// The links of a page of `size` pixels that [`Self::listed`] drew on.
    #[must_use]
    pub fn listed_links(
        size: Room,
        (at, of): (usize, usize),
        (back, more): (ActionId, ActionId),
    ) -> Vec<PictureLink> {
        let ways = Self::ways(Self::turned(size), at, of);
        [(ways.0, back), (ways.1, more)]
            .into_iter()
            .filter_map(|(part, action)| Some(Self::link(size, part?, action)))
            .collect()
    }

    /// A fine line down the right margin beside the list at `part`, with the
    /// part of the list that is up marked on it: as much of it as the page is
    /// of the whole, and moved by a page at a time, as the list is.
    pub fn how_far(&mut self, part: Part, at: usize, of: usize) {
        const LEAST: i32 = 24;
        let whole = |count: usize| i32::try_from(count).unwrap_or(1);
        let (at, of) = (whole(at), whole(of).max(1));
        let (top, tall) = (part.y + 16, part.height - 32);
        let x = part.x + part.width - 28;
        self.fill(Part::new(x + 3, top, 2, tall), [170; 3]);
        let (mut from, to) = (tall * at / of, tall * (at + 1) / of);
        // Of hundreds of pages, one is too small a piece to be seen.
        let long = (to - from).max(LEAST.min(tall));
        if long > to - from {
            from = (tall - long) * at / (of - 1).max(1);
        }
        let mark = if self.shows_colour() {
            Accent::Cobalt.shades().strong
        } else {
            [34; 3]
        };
        self.fill(Part::new(x, top + from, 8, long), mark);
    }

    /// A tick, from one end of `part` to the other.
    pub fn tick(&mut self, part: Part, thick: i32, rgb: [u8; 3]) {
        let (x0, y0) = (part.x as f32, part.y as f32);
        let across = part.width as f32;
        let half = thick as f32 / 2.0;
        let near = |(x, y): (f32, f32), from: (f32, f32), to: (f32, f32)| {
            let (wide, tall) = (to.0 - from.0, to.1 - from.1);
            let along = ((x - from.0) * wide + (y - from.1) * tall) / wide.hypot(tall).powi(2);
            let along = along.clamp(0.0, 1.0);
            (x - from.0 - along * wide).hypot(y - from.1 - along * tall)
        };
        let at = |x: f32, y: f32| (x * across, y * across);
        let (start, turn, end) = (at(0.1, 0.52), at(0.4, 0.8), at(0.92, 0.2));
        self.shape(part, rgb, |x, y| {
            let here = (x - x0, y - y0);
            near(here, start, turn).min(near(here, turn, end)) - half
        });
    }

    /// An icon, as wide as it is tall, with its top left corner at `x`, `y`.
    pub fn glyph(&mut self, at: (i32, i32), glyph: Glyph, size: i32, rgb: [u8; 3]) {
        self.draw_mark(at, &vector::shapes(glyph), size, rgb);
    }

    /// A large app mark, with the ordinary glyph as fallback.
    pub fn app_icon(&mut self, at: (i32, i32), glyph: Glyph, size: i32, rgb: [u8; 3]) {
        self.draw_mark(at, &vector::icon(glyph), size, rgb);
    }

    /// The same app identity in the launcher, recent activity and Store.
    /// Unrecognised applications get the glyph from their manifest.
    pub fn app_mark(&mut self, at: (i32, i32), id: &str, glyph: Glyph, size: i32, rgb: [u8; 3]) {
        self.draw_mark(at, &vector::app_mark(id, glyph), size, rgb);
    }

    fn draw_mark(&mut self, (x, y): (i32, i32), paths: &[vector::Shape], size: i32, rgb: [u8; 3]) {
        let across = self.pixels(size);
        if across <= 0 {
            return;
        }
        let coverage = vector::render(paths, across);
        let (left, top) = (self.pixels(x), self.pixels(y));
        for row in 0..across {
            for column in 0..across {
                let covered = coverage.at(column, row);
                if covered > 0 {
                    put(&mut self.surface, left + column, top + row, rgb, covered);
                }
            }
        }
    }

    /// A number in a disc: how many are waiting behind the icon it sits on.
    pub fn badge(
        &mut self,
        middle: (i32, i32),
        radius: i32,
        words: &str,
        disc: [u8; 3],
        ink: [u8; 3],
    ) {
        let (across, down) = (middle.0 as f32, middle.1 as f32);
        let half = (self.width(words, Letters::Plain, radius) / 2 + radius / 2).max(radius);
        let part = Part::new(middle.0 - half, middle.1 - radius, half * 2, radius * 2);
        let straight = (half - radius) as f32;
        self.shape(part, disc, |x, y| {
            let x = ((x - across).abs() - straight).max(0.0);
            x.hypot(y - down) - radius as f32
        });
        let size = radius * 5 / 4;
        let x = middle.0 - self.width(words, Letters::Plain, size) / 2;
        self.words(
            (x, middle.1 - size * 6 / 10),
            words,
            Letters::Plain,
            size,
            ink,
        );
    }

    /// A disc with a play mark on it.
    pub fn play(&mut self, middle: (i32, i32), radius: i32, disc: [u8; 3], mark: [u8; 3]) {
        let (across, down) = (middle.0 as f32, middle.1 as f32);
        let part = Part::new(middle.0 - radius, middle.1 - radius, radius * 2, radius * 2);
        self.shape(part, disc, |x, y| {
            (x - across).hypot(y - down) - radius as f32
        });
        let size = radius as f32;
        let (left, right, half) = (across - size * 0.286, across + size * 0.536, size * 0.5);
        let slope = half / (right - left);
        let length = 1.0_f32.hypot(slope);
        self.shape(part, mark, |x, y| {
            let slant = ((y - down).abs() - (right - x) * slope) / length;
            slant.max(left - x)
        });
    }

    fn style(&self, letters: Letters, size: i32) -> Style {
        let (face, cut, cap, _) = letters.parts();
        let cap = i64::from(size) * i64::from(self.size.0) * i64::from(cap);
        let whole = i64::from(self.across) * 1000;
        let cap = i32::try_from((cap + whole / 2) / whole).unwrap_or(1).max(4);
        Style::new(face, cut, cap)
    }

    #[must_use]
    pub fn width(&self, words: &str, letters: Letters, size: i32) -> i32 {
        self.units(self.style(letters, size).width(words))
    }

    /// Sets one line with its left edge at `x` and the top of the line at `y`.
    pub fn words(
        &mut self,
        (x, y): (i32, i32),
        words: &str,
        letters: Letters,
        size: i32,
        rgb: [u8; 3],
    ) {
        let (.., ascent) = letters.parts();
        let base = i64::from(size) * i64::from(self.size.0) * i64::from(ascent);
        let whole = i64::from(self.across) * 1000;
        let base = i32::try_from((base + whole - 1) / whole).unwrap_or(0);
        let at = (self.pixels(x), self.pixels(y) + base);
        self.style(letters, size)
            .draw(&mut self.surface, words, at, rgb);
    }

    /// The same with its right edge at `right`. Gives back where it starts.
    pub fn words_to(
        &mut self,
        (right, y): (i32, i32),
        words: &str,
        letters: Letters,
        size: i32,
        rgb: [u8; 3],
    ) -> i32 {
        let x = right - self.width(words, letters, size);
        self.words((x, y), words, letters, size, rgb);
        x
    }

    /// `words` on one line of `room`, with an ellipsis when they are cut.
    #[must_use]
    pub fn shortened(&self, words: &str, letters: Letters, size: i32, room: i32) -> String {
        self.style(letters, size)
            .shortened(words, self.pixels(room), false)
    }

    /// The largest size up to `size` at which no word of `words` has to be
    /// broken to fit `room`, down to about half of it.
    #[must_use]
    pub fn unbroken(&self, words: &str, letters: Letters, size: i32, room: i32) -> i32 {
        let widest = |size: i32| {
            words
                .split_whitespace()
                .map(|word| self.width(word, letters, size))
                .max()
                .unwrap_or(0)
        };
        let mut fits = size;
        while fits > size * 55 / 100 && widest(fits) > room {
            fits -= 1;
        }
        fits
    }

    /// How many lines `words` takes.
    #[must_use]
    pub fn count(&self, words: &str, letters: Letters, size: i32, room: i32) -> i32 {
        let lines = self
            .style(letters, size)
            .opening(words, self.pixels(room), 12);
        i32::try_from(lines.len()).unwrap_or(i32::MAX)
    }

    /// Sets up to `most` lines of `words`, `leading` apart, and gives back
    /// where the next line would go.
    #[allow(clippy::too_many_arguments, reason = "a paragraph is all of these")]
    pub fn lines(
        &mut self,
        (x, mut y): (i32, i32),
        words: &str,
        letters: Letters,
        size: i32,
        (room, leading): (i32, i32),
        most: usize,
        rgb: [u8; 3],
    ) -> i32 {
        let room = self.pixels(room);
        for line in self.style(letters, size).opening(words, room, most) {
            self.words((x, y), &line, letters, size, rgb);
            y += leading;
        }
        y
    }

    /// A name in the heavy face, smaller where a word of it would otherwise
    /// be broken, and never lower than `until`.
    pub fn name(
        &mut self,
        (x, y): (i32, i32),
        words: &str,
        size: i32,
        room: i32,
        (most, until): (usize, i32),
        rgb: [u8; 3],
    ) -> i32 {
        let set = self.unbroken(words, Letters::Title, size, room);
        let leading = set * 124 / 100;
        let fit = usize::try_from((until - y) / leading.max(1)).unwrap_or(1);
        self.lines(
            (x, y),
            words,
            Letters::Title,
            set,
            (room, leading),
            most.min(fit).max(1),
            rgb,
        )
    }

    /// How far along something is, of a thousand.
    pub fn bar(&mut self, part: Part, read: u16, inks: Inks) {
        self.fill(part, inks.rest);
        let width = part.width * i32::from(read.min(1000)) / 1000;
        self.fill(Part { width, ..part }, inks.bar);
    }

    /// Sets a picture into `part`, cut to its shape.
    ///
    /// One already within a thirtieth of the size is set as it is. A cover is
    /// kept in the panel's own greys, and those put through a scaler for a
    /// few pixels' difference come out as a pattern of their own.
    pub fn art(&mut self, part: Part, art: Art) {
        self.keep(part);
        let (left, top) = (self.pixels(part.x), self.pixels(part.y));
        let width = u32::try_from(self.pixels(part.x + part.width) - left).unwrap_or(0);
        let height = u32::try_from(self.pixels(part.y + part.height) - top).unwrap_or(0);
        let near = |this: u32, that: u32| this.abs_diff(that) * 30 <= that;
        let made = match art.colour {
            Some(rgb) => Picture::from_rgb(art.width, art.height, rgb.to_vec()),
            None => Picture::from_grey(art.width, art.height, art.grey.to_vec()),
        };
        let Ok(made) = made else { return };
        let shown = if near(art.width, width) && near(art.height, height) {
            made
        } else {
            match made.cover(width, height) {
                Ok(mut scaled) => {
                    if self.surface.chroma.is_none() {
                        scaled.dither(kobo_image::PANEL_GREYS);
                    }
                    scaled
                }
                Err(_) => return,
            }
        };
        let across = shown.width() as usize;
        for (nth, grey) in shown.grey().iter().enumerate() {
            let rgb = shown.colour().map_or([*grey; 3], |rgb| {
                [rgb[nth * 3], rgb[nth * 3 + 1], rgb[nth * 3 + 2]]
            });
            let (x, y) = (nth % across, nth / across);
            put(
                &mut self.surface,
                left + i32::try_from(x).unwrap_or(0),
                top + i32::try_from(y).unwrap_or(0),
                rgb,
                255,
            );
        }
    }

    /// A book's cover in `part`, which is the shape of a book.
    pub fn jacket(&mut self, part: Part, jacket: Jacket, title: &str, author: &str) {
        match jacket {
            Jacket::Own(art) => self.art(part, art),
            Jacket::Whole(art) => {
                let (wide, tall) = (i64::from(art.width.max(1)), i64::from(art.height.max(1)));
                let height = i64::from(part.width) * tall / wide;
                let height = i32::try_from(height).unwrap_or(part.height);
                self.art(
                    Part {
                        height: height.clamp(1, part.height),
                        ..part
                    },
                    art,
                );
            }
            Jacket::Lettered(paper) => self.lettered(part, paper, title, author),
        }
    }

    fn lettered(&mut self, part: Part, paper: [u8; 3], title: &str, author: &str) {
        let ink = if luma(paper) < 128 { [255; 3] } else { [0; 3] };
        self.keep(part);
        self.fill(part, paper);
        let pad = part.width / 11;
        let room = part.width - 2 * pad;
        let size = self.unbroken(title, Letters::Title, (part.width / 7).max(12), room);
        let below = (part.width / 11).max(10);
        let mut small = below;
        while small > 9 && self.width(author, Letters::Plain, small) > room {
            small -= 1;
        }
        let foot = part.y + part.height - pad - small * 13 / 10;
        let leading = size * 6 / 5;
        let most = ((foot - part.y - pad) / leading.max(1)).clamp(1, 5);
        self.lines(
            (part.x + pad, part.y + pad),
            title,
            Letters::Title,
            size,
            (room, leading),
            usize::try_from(most).unwrap_or(1),
            ink,
        );
        let author = self.shortened(author, Letters::Plain, small, room);
        self.words((part.x + pad, foot), &author, Letters::Plain, small, ink);
        // Paper this pale has no edge of its own on the page.
        if luma(paper) >= 221 {
            self.frame(part, 2, [136; 3]);
        }
    }

    /// A book in a part of the page it shares: its cover on the left and what
    /// it is beside that, on `ground`.
    pub fn book(&mut self, part: Part, ground: [u8; 3], size: i32, pad: i32, book: BookCell) {
        self.block(part, ground);
        let inks = Inks::on(ground);
        let tall = (part.height - 2 * pad).min(part.width * 52 / 100);
        let wide = tall * 2 / 3;
        let top = part.y + (part.height - tall) / 2;
        let cover = Part::new(part.x + pad, top, wide, tall);
        self.jacket(cover, book.jacket, book.title, book.author);
        let x = cover.x + wide + 28;
        let room = part.x + part.width - x - 28;
        let foot = top + tall;
        let state = foot - if book.read.is_some() { 56 } else { 32 };
        let last = state - if book.author.is_empty() { 8 } else { 44 };
        let y = self.name((x, top - 6), book.title, size, room, (4, last), inks.title);
        let author = self.shortened(book.author, Letters::Plain, 26, room);
        self.words((x, y + 6), &author, Letters::Plain, 26, inks.quiet);
        let words = self.shortened(book.state, Letters::Plain, 27, room);
        self.words((x, state), &words, Letters::Plain, 27, inks.title);
        if let Some(read) = book.read {
            self.bar(Part::new(x, foot - 10, room, 9), read, inks);
        }
    }

    /// The one book a page leads with, across the whole of it from the top.
    /// Returns how far down its name and author go.
    pub fn lead(&mut self, height: i32, ground: [u8; 3], size: i32, book: BookCell) -> i32 {
        const PAD: i32 = 60;
        self.block(Part::new(0, 0, self.across, height), ground);
        let inks = Inks::on(ground);
        let tall = height - 2 * PAD;
        let cover = Part::new(PAD, PAD, tall * 2 / 3, tall);
        self.jacket(cover, book.jacket, book.title, book.author);
        let x = PAD + cover.width + 48;
        let room = self.across - x - 52;
        let foot = PAD + tall;
        let last = foot - 62 - 60;
        let y = self.name((x, PAD - 14), book.title, size, room, (4, last), inks.title);
        let author = self.shortened(book.author, Letters::Plain, 31, room);
        self.words((x, y + 10), &author, Letters::Plain, 31, inks.quiet);
        let state = foot - if book.read.is_some() { 62 } else { 38 };
        let words = self.shortened(book.state, Letters::Plain, 32, room);
        self.words((x, state), &words, Letters::Plain, 32, inks.title);
        if let Some(read) = book.read {
            self.bar(Part::new(x, foot - 12, room, 12), read, inks);
        }
        y + 10 + 38
    }

    /// Weeks of days as a column of seven squares each, Monday first, the
    /// darker the more was done. `first` is the weekday of the first of
    /// `days`, 0 for Monday, and each day is the place of its shade in
    /// `shades`.
    pub fn days(
        &mut self,
        (x, y): (i32, i32),
        (pitch, square): (i32, i32),
        first: usize,
        days: &[u8],
        shades: &[[u8; 3]],
    ) {
        for (nth, level) in days.iter().enumerate() {
            let place = nth + first;
            let (column, row) = (place / 7, place % 7);
            let Some(shade) = shades
                .get(usize::from(*level))
                .or_else(|| shades.last())
                .copied()
            else {
                return;
            };
            let at = |n: usize| i32::try_from(n).unwrap_or(0) * pitch;
            self.fill(
                Part::new(x + at(column), y + at(row), square, square),
                shade,
            );
        }
    }

    /// The page as a picture. `None` only for a size no picture can have.
    #[must_use]
    pub fn finish(self) -> Option<Picture> {
        let (width, height) = self.size;
        match self.surface.chroma {
            Some(rgb) => Picture::from_rgb(width, height, rgb),
            None => Picture::from_grey(width, height, self.surface.pixels),
        }
        .ok()
    }
}

#[cfg(test)]
#[path = "drawing_tests.rs"]
mod tests;
