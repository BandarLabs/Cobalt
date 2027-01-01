//! The welcome drawn whole, on a reader held upright at an ordinary text size.
//! Any other gets the same words laid out, which grow with the type.
//!
//! Two tones and the paper between them: a dark ground and a pale one, both
//! grey, or both Cobalt blue on a reader that shows colour. The engravings are
//! printed in one ink. The words keep their size on every reader and a larger
//! panel has larger figures.
//!
//! A [`Page`] is everything one screen says. It is drawn again only when that
//! changes.

use crate::figure::{Cut, Figure, Stand};
use kobo_sdk::{Accent, Drawing, Glyph, Letters, Part, PictureLink, Room};

/// What a button is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Weight {
    Quiet,
    /// The next step.
    Main,
    /// The next step, before it can be taken.
    Off,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Button {
    pub action: &'static str,
    pub words: String,
    pub weight: Weight,
}

impl Button {
    pub fn new(action: &'static str, words: impl Into<String>, weight: Weight) -> Self {
        Self {
            action,
            words: words.into(),
            weight,
        }
    }

    pub fn quiet(action: &'static str, words: impl Into<String>) -> Self {
        Self::new(action, words, Weight::Quiet)
    }

    pub fn main(action: &'static str, words: impl Into<String>) -> Self {
        Self::new(action, words, Weight::Main)
    }
}

/// Something that can be ticked, and a line or two about it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Choice {
    pub action: String,
    pub title: String,
    pub about: String,
    pub ticked: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Page {
    /// A figure across the top, and under it what is happening.
    Plate {
        figure: Figure,
        title: String,
        body: String,
        note: String,
        back: bool,
        /// Which app of how many is being installed.
        progress: Option<(usize, usize)>,
        buttons: Vec<Button>,
    },
    /// Books or apps.
    Start {
        note: &'static str,
        opening: &'static str,
    },
    /// One row for each bundle.
    Choose {
        rows: Vec<Choice>,
        buttons: Vec<Button>,
    },
    /// The apps about to be installed.
    Review {
        figure: Figure,
        title: String,
        /// What is true of all of them.
        notes: Vec<String>,
        rows: Vec<Choice>,
        earlier: bool,
        later: bool,
        buttons: Vec<Button>,
    },
    Poem {
        /// Four to a stanza.
        lines: &'static [&'static str],
        buttons: Vec<Button>,
    },
}

/// A part of the page and what tapping it does.
type Place = (Part, String);

/// Keep the six interest illustrations while reviewing apps. Recutting all
/// six on Back can exceed the shell’s two-second grace period on a Clara.
#[derive(Debug, Default)]
pub struct Cuts {
    interests: Vec<Kept>,
    current: Vec<Kept>,
}

/// A cut and what it was made for.
type Kept = ((Stand, Part, (u32, u32)), Cut);

const MARGIN: i32 = 48;
/// The buttons at the foot, and the room they stand in: a little over them,
/// and under them the margin the page has at its sides. Lower than that a
/// touch is not the page's.
const TALL: i32 = 112;
const OVER: i32 = 22;
const FOOT: i32 = OVER + TALL + MARGIN;
/// Where a row's words begin, after its box.
const WORDS: i32 = 142;
const BOX: i32 = 60;
/// The strip that leads to the rest of a list.
const STRIP: i32 = 96;
const INK: [u8; 3] = [0; 3];
const PAPER: [u8; 3] = [255; 3];
const QUIET: [u8; 3] = [68; 3];
const RULE: [u8; 3] = [153; 3];

#[derive(Clone, Copy, Eq, PartialEq)]
enum Tone {
    Dark,
    Pale,
}

impl Tone {
    fn ground(self, colour: bool) -> [u8; 3] {
        match (self, colour) {
            (Self::Dark, true) => cobalt(),
            (Self::Dark, false) => [51; 3],
            (Self::Pale, true) => [187, 204, 238],
            (Self::Pale, false) => [204; 3],
        }
    }

    /// What a figure is printed in. Cobalt itself would not show on Cobalt.
    fn ink(self, colour: bool) -> [u8; 3] {
        match (self, colour) {
            (Self::Dark, true) => [0, 17, 51],
            (Self::Pale, true) => cobalt(),
            (_, false) => INK,
        }
    }
}

fn cobalt() -> [u8; 3] {
    Accent::Cobalt.shades().strong
}

/// Sets one line on its baseline.
fn line(
    on: &mut Drawing,
    (x, base): (i32, i32),
    words: &str,
    letters: Letters,
    size: i32,
    rgb: [u8; 3],
) {
    on.words((x, base - above(letters, size)), words, letters, size, rgb);
}

/// How far the top of a line is above its baseline.
const fn above(letters: Letters, size: i32) -> i32 {
    match letters {
        Letters::Plain => size * 950 / 1000,
        Letters::Title | Letters::Reading => size * 1177 / 1000,
    }
}

/// The largest size up to `size` at which `words` are no wider than `room`.
fn fitted(on: &Drawing, words: &str, letters: Letters, size: i32, room: i32) -> i32 {
    let mut fits = size;
    while fits > size / 2 && on.width(words, letters, fits) > room {
        fits -= 1;
    }
    fits
}

/// How a figure stands on `block`. The numbers place it on a six inch reader,
/// where the block is `usual` deep. A deeper one has a larger figure.
fn stand(figure: Figure, block: Part, usual: i32, scale: i32) -> Stand {
    let grown = |n: i32| n * block.height / usual.max(1);
    let scale = grown(scale);
    let pixels = |n: i32| n * scale / 1000;
    let (x, y) = match figure {
        Figure::Rabbit => (block.width / 2 - pixels(560), grown(26) - pixels(18)),
        Figure::Chair => (block.width - grown(690), grown(14)),
        Figure::Kings => (block.width - grown(652), grown(-96)),
        Figure::Turtle => (block.width / 2 - pixels(985), grown(34) - pixels(54)),
        Figure::Humpty => (block.width / 2 - pixels(648), block.height - pixels(590)),
        Figure::Gryphon => (
            block.width - pixels(1320),
            block.height - pixels(829) + grown(100),
        ),
        Figure::Footmen => (
            block.width / 2 - pixels(625),
            block.height - pixels(863) + 3,
        ),
        Figure::Reader => (block.width / 2 - pixels(370), grown(26) - pixels(130)),
    };
    Stand {
        figure,
        scale,
        x,
        y,
        flipped: figure == Figure::Gryphon,
    }
}

/// How a figure stands in the narrow cell at the end of a row.
fn in_cell(figure: Figure, block: Part) -> Stand {
    let (x, y, scale) = match figure {
        Figure::Turtle | Figure::Gryphon => (-95, -14, 300),
        Figure::Humpty => (-30, -8, 310),
        Figure::Kings | Figure::Chair => (-40, -54, 400),
        Figure::Reader => (40, -52, 370),
        Figure::Rabbit => (-20, -5, 290),
        Figure::Footmen => (-20, -46, 300),
    };
    let grown = |n: i32| n * block.height / 165;
    Stand {
        figure,
        scale: grown(scale),
        x: grown(x) + (block.width - grown(300)) / 2,
        y: grown(y),
        flipped: false,
    }
}

/// The figure each bundle is known by.
pub fn figure_of(bundle: &str) -> Figure {
    match bundle {
        "puzzles" => Figure::Humpty,
        "games" => Figure::Kings,
        "news" => Figure::Reader,
        "habits" => Figure::Rabbit,
        "home" => Figure::Footmen,
        _ => Figure::Turtle,
    }
}

impl Page {
    /// Draws the page and gives back what can be tapped on it.
    pub fn draw(&self, on: &mut Drawing, cuts: &mut Cuts, native_back: bool) -> Vec<Place> {
        let cache = if matches!(self, Self::Choose { .. }) {
            &mut cuts.interests
        } else {
            &mut cuts.current
        };
        let mut held = std::mem::take(cache);
        let mut pen = Pen {
            on,
            native_back,
            held: &mut held,
            used: Vec::new(),
            places: Vec::new(),
        };
        match self {
            Self::Plate { .. } => pen.plate(self),
            Self::Start { note, opening } => pen.start(note, opening),
            Self::Choose { rows, buttons } => pen.choose(rows, buttons),
            Self::Review { .. } => pen.review(self),
            Self::Poem { lines, buttons } => pen.poem(lines, buttons),
        }
        *cache = pen.used;
        pen.places
    }
}

/// The links that go with the places [`Page::draw`] gave back.
pub fn links(room: Room, places: &[Place]) -> Vec<PictureLink> {
    places
        .iter()
        .map(|(part, action)| Drawing::link(room, *part, kobo_sdk::action_id(action)))
        .collect()
}

/// Which of `rows` go on each page of the list, with `notes` over them.
pub fn folds(on: &Drawing, notes: &[String], rows: &[Choice]) -> Vec<(usize, usize)> {
    let deep: Vec<i32> = rows.iter().map(|row| depth(on, row)).collect();
    let whole = on.height() - LIST - FOOT - said(on, notes);
    shared(&deep, whole, whole - STRIP)
}

/// Shares rows this `deep` over pages: all on one that has `whole`, or on as
/// few as will do with `part` each.
fn shared(deep: &[i32], whole: i32, part: i32) -> Vec<(usize, usize)> {
    let fits = |from: usize, to: usize, room: i32| deep[from..to].iter().sum::<i32>() <= room;
    let count = deep.len();
    if fits(0, count, whole) {
        return vec![(0, count)];
    }
    let mut pages = Vec::new();
    let mut from = 0;
    while from < count {
        let mut to = from + 1;
        while to < count && fits(from, to + 1, part) {
            to += 1;
        }
        pages.push((from, to));
        from = to;
    }
    // Evenly where that fits, so that the last page is not a single row.
    let each = count.div_ceil(pages.len());
    let even: Vec<(usize, usize)> = (0..count)
        .step_by(each)
        .map(|from| (from, (from + each).min(count)))
        .collect();
    if even.iter().all(|&(from, to)| fits(from, to, part)) {
        even
    } else {
        pages
    }
}

/// How far down the list of apps begins.
const LIST: i32 = 367;

/// The least a row of the list takes, down the page.
fn depth(on: &Drawing, row: &Choice) -> i32 {
    let room = on.across() - WORDS - MARGIN;
    let lines = on.count(&row.about, Letters::Plain, 28, room);
    46 + 36 * lines + 28
}

/// How much room the notes over the list take.
fn said(on: &Drawing, notes: &[String]) -> i32 {
    let room = on.across() - 2 * MARGIN;
    let lines: i32 = notes
        .iter()
        .map(|note| on.count(note, Letters::Plain, 30, room))
        .sum();
    if lines == 0 {
        0
    } else {
        lines * 40 + 40
    }
}

struct Pen<'a> {
    native_back: bool,
    on: &'a mut Drawing,
    held: &'a mut Vec<Kept>,
    used: Vec<Kept>,
    places: Vec<Place>,
}

impl Pen<'_> {
    fn wide(&self) -> i32 {
        self.on.across()
    }

    fn colour(&self) -> bool {
        self.on.shows_colour()
    }

    fn touch(&mut self, part: Part, action: &str) {
        self.places.push((part, action.to_owned()));
    }

    /// A ground with a figure on it. It stays as it is on a dark screen, where
    /// an engraving would otherwise come out as its own negative.
    fn scene(&mut self, block: Part, tone: Tone, stand: Stand) {
        let colour = self.colour();
        self.on.fill(block, tone.ground(colour));
        self.on.keep(block);
        let key = (stand, block, self.on.pixels_of(block));
        let cut = match self.held.iter().position(|(held, _)| *held == key) {
            Some(at) => Some(self.held.swap_remove(at).1),
            None => stand.cut(block, key.2, tone == Tone::Dark),
        };
        if let Some(cut) = cut {
            cut.print(self.on, block, tone.ink(colour));
            self.used.push((key, cut));
        }
    }

    fn back(&mut self, ink: [u8; 3]) {
        if self.native_back {
            return;
        }
        self.on.glyph((30, 19), Glyph::Previous, 60, ink);
        self.touch(Part::new(0, 0, 200, 110), crate::welcome::BACK);
    }

    /// The buttons at the foot: one across the page, or the quiet one as wide
    /// as its words need and the next step in the rest, or three alike.
    fn foot(&mut self, buttons: &[Button]) {
        const GAP: i32 = 24;
        const SIZE: i32 = 37;
        let y = self.on.height() - FOOT + OVER;
        let room = self.wide() - 2 * MARGIN;
        let widths = if let [first, _] = buttons {
            let words = self.on.width(&first.words, Letters::Plain, SIZE);
            let first = (words + 180).clamp(250, (room - GAP) / 2);
            vec![first, room - GAP - first]
        } else {
            let many = i32::try_from(buttons.len()).unwrap_or(1).max(1);
            vec![(room - GAP * (many - 1)) / many; buttons.len()]
        };
        let main = if self.colour() { cobalt() } else { INK };
        let mut x = MARGIN;
        for (button, width) in buttons.iter().zip(widths) {
            let part = Part::new(x, y, width, TALL);
            match button.weight {
                Weight::Quiet => self.on.button(part, &button.words, SIZE, None),
                Weight::Main => self.on.button(part, &button.words, SIZE, Some(main)),
                Weight::Off => self.on.button_off(part, &button.words, SIZE),
            }
            if button.weight != Weight::Off {
                self.touch(part, button.action);
            }
            x += width + GAP;
        }
    }

    fn tick(&mut self, (x, y): (i32, i32), ticked: bool, ink: [u8; 3], ground: [u8; 3]) {
        let part = Part::new(x, y, BOX, BOX);
        if ticked {
            self.on.button(part, "", 1, Some(ink));
            self.on
                .glyph((x + 8, y + 8), Glyph::Check, BOX - 16, ground);
        } else {
            self.on.button(part, "", 1, None);
        }
    }

    fn plate(&mut self, page: &Page) {
        let Page::Plate {
            figure,
            title,
            body,
            note,
            back,
            progress,
            buttons,
        } = page
        else {
            return;
        };
        let room = self.wide() - 2 * MARGIN;
        let lines = self.on.count(body, Letters::Plain, 36, room);
        let words = 170
            + if body.is_empty() { 0 } else { lines * 48 }
            + if note.is_empty() { 0 } else { 52 }
            + if progress.is_some() { 130 } else { 0 };
        let height = self.on.height() - FOOT - words;
        let block = Part::new(0, 0, self.wide(), height);
        let (tone, usual, scale) = match figure {
            Figure::Turtle => (Tone::Pale, 891, 1130),
            Figure::Rabbit => (Tone::Dark, 877, 1160),
            Figure::Humpty => (Tone::Dark, 891, 1240),
            Figure::Footmen => (Tone::Dark, 957, 858),
            Figure::Kings => (Tone::Pale, 476, 860),
            Figure::Reader => (Tone::Pale, 877, 1000),
            Figure::Chair | Figure::Gryphon => (Tone::Pale, 891, 1000),
        };
        let stand = match figure {
            // The two of them stand at the right of the page they were drawn
            // for, and alone they stand in the middle.
            Figure::Kings => centred(*figure, block),
            _ => stand(*figure, block, usual, scale),
        };
        self.scene(block, tone, stand);
        if *back {
            self.back(if tone == Tone::Dark { PAPER } else { INK });
        }
        let size = fitted(self.on, title, Letters::Reading, 124, room);
        line(
            self.on,
            (MARGIN - 4, height + 124),
            title,
            Letters::Reading,
            size,
            INK,
        );
        let mut y = height + 188;
        if !body.is_empty() {
            for words in self.broken(body, Letters::Plain, 36, room) {
                line(self.on, (MARGIN, y), &words, Letters::Plain, 36, INK);
                y += 48;
            }
        }
        if !note.is_empty() {
            line(self.on, (MARGIN, y + 6), note, Letters::Plain, 30, QUIET);
        }
        if let Some((at, of)) = progress {
            let words = format!("{at} of {of}");
            line(self.on, (MARGIN, y + 14), &words, Letters::Plain, 44, INK);
            let bar = Part::new(MARGIN, y + 60, room, 22);
            self.on.frame(bar, 3, INK);
            let done = i32::try_from((at.saturating_sub(1)) * 1000 / of.max(&1)).unwrap_or(0);
            self.on
                .fill(Part::new(bar.x, bar.y, room * done / 1000, bar.height), INK);
        }
        self.foot(buttons);
    }

    fn broken(&self, words: &str, letters: Letters, size: i32, room: i32) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        for word in words.split_whitespace() {
            if let Some(last) = lines.last_mut() {
                let longer = format!("{last} {word}");
                if self.on.width(&longer, letters, size) <= room {
                    *last = longer;
                    continue;
                }
            }
            lines.push(word.to_owned());
        }
        lines
    }

    /// A title on one line or on two about as long as each other.
    fn title(&self, words: &str, size: i32, room: i32) -> Vec<String> {
        let wide = |words: &str| self.on.width(words, Letters::Reading, size);
        if wide(words) <= room {
            return vec![words.to_owned()];
        }
        words
            .match_indices(' ')
            .map(|(at, _)| (&words[..at], &words[at + 1..]))
            .min_by_key(|(first, second)| wide(first).max(wide(second)))
            .map_or_else(
                || vec![words.to_owned()],
                |(first, second)| vec![first.to_owned(), second.to_owned()],
            )
    }

    fn start(&mut self, note: &str, opening: &str) {
        use crate::welcome::{APPS, BOOKS, HOME, LAST, SAMPLE, SKIP};
        let wide = self.wide();
        let foot = self.on.height() - FOOT;
        self.back(INK);
        self.on
            .words_to((wide - MARGIN, 34), "Skip", Letters::Plain, 33, INK);
        self.touch(Part::new(wide - 200, 0, 200, 110), SKIP);
        let top = (foot * 46 / 100).max(400);
        let h = top - 211;
        let w = (h * 17 / 10).min(wide - 400);
        let part = Part::new((wide - w) / 2, 58, w, h);
        let (width, height) = self.on.pixels_of(part);
        if let Some(cut) = crate::Art::Train.cut(width, height, false) {
            self.on.art(
                part,
                kobo_sdk::Art {
                    width,
                    height,
                    grey: &cut.grey,
                    colour: None,
                },
            );
        }
        for (text, size, font, y) in [
            ("Where should Cobalt open?", 55, Letters::Title, top - 135),
            (note, 30, Letters::Plain, top - 56),
        ] {
            let width = self.on.width(text, font, size);
            self.on
                .words(((wide - width) / 2, y), text, font, size, INK);
        }
        let each = (foot - top) / 3;
        for (i, (id, name, words)) in (0..).zip([
            (
                HOME,
                "Home",
                "Pinned apps, Send to Kobo and recent activity.",
            ),
            (
                BOOKS,
                "Library",
                "Go straight to books, articles and audiobooks.",
            ),
            (LAST, "Last app", "Return to your most recently used app."),
        ]) {
            let y = top + i * each;
            self.on.rule((MARGIN, y), wide - 2 * MARGIN);
            self.on.glyph(
                (MARGIN, y + each / 2 - 25),
                if id == opening {
                    Glyph::Check
                } else {
                    Glyph::Circle
                },
                50,
                INK,
            );
            self.on.words(
                (MARGIN + 80, y + each / 2 - 60),
                name,
                Letters::Title,
                42,
                INK,
            );
            self.on.words(
                (MARGIN + 80, y + each / 2 + 10),
                words,
                Letters::Plain,
                30,
                INK,
            );
            self.touch(Part::new(0, y, wide, each), id);
        }
        self.foot(&[
            Button::quiet(SAMPLE, "Try a poem"),
            Button::main(APPS, "Continue"),
        ]);
    }

    fn choose(&mut self, rows: &[Choice], buttons: &[Button]) {
        const TOP: i32 = 247;
        let wide = self.wide();
        let foot = self.on.height() - FOOT;
        self.back(INK);
        line(
            self.on,
            (MARGIN - 3, 159),
            crate::welcome::CHOOSE_TITLE,
            Letters::Reading,
            82,
            INK,
        );
        let room = wide - 2 * MARGIN;
        let size = fitted(
            self.on,
            crate::welcome::CHOOSE_HINT,
            Letters::Plain,
            33,
            room,
        );
        line(
            self.on,
            (MARGIN, 215),
            crate::welcome::CHOOSE_HINT,
            Letters::Plain,
            size,
            INK,
        );
        let many = i32::try_from(rows.len()).unwrap_or(1).max(1);
        let edge = |nth: i32| TOP + (foot - TOP) * nth / many;
        for (nth, (row, bundle)) in (0..).zip(rows.iter().zip(crate::BUNDLES)) {
            let (y, height) = (edge(nth), edge(nth + 1) - edge(nth));
            let cell = Part::new(wide - height * 300 / 165, y, height * 300 / 165, height);
            let tone = if nth % 2 == 0 { Tone::Pale } else { Tone::Dark };
            self.scene(cell, tone, in_cell(figure_of(bundle.id), cell));
            let ground = Tone::Dark.ground(self.colour());
            let label = Part::new(0, y, cell.x, height);
            let ink = if row.ticked {
                self.on.block(label, ground);
                if nth > 0 {
                    self.on.fill(Part::new(0, y, cell.x, 2), PAPER);
                }
                PAPER
            } else {
                if nth > 0 {
                    self.on.fill(Part::new(0, y, cell.x, 2), RULE);
                }
                INK
            };
            let middle = y + height / 2;
            self.tick((MARGIN, middle - BOX / 2), row.ticked, ink, ground);
            let room = cell.x - WORDS - 16;
            let title = fitted(self.on, &row.title, Letters::Reading, 48, room);
            let at = (WORDS - 4, middle - 10);
            line(self.on, at, &row.title, Letters::Reading, title, ink);
            let size = fitted(self.on, &row.about, Letters::Plain, 29, room).max(26);
            let about = self.on.shortened(&row.about, Letters::Plain, size, room);
            let at = (WORDS - 3, middle + 36);
            line(self.on, at, &about, Letters::Plain, size, ink);
            self.touch(Part::new(0, y, wide, height), &row.action);
        }
        self.foot(buttons);
    }

    fn review(&mut self, page: &Page) {
        let Page::Review {
            figure,
            title,
            notes,
            rows,
            earlier,
            later,
            buttons,
        } = page
        else {
            return;
        };
        let wide = self.wide();
        let head = Part::new(0, 0, wide, LIST);
        self.scene(head, Tone::Pale, at_right(*figure, head));
        self.back(INK);
        let room = wide - MARGIN - 470;
        let size = self.on.unbroken(title, Letters::Reading, 88, room);
        let lines = self.title(title, size, room);
        let mut y = if lines.len() > 1 { 191 } else { 239 };
        for words in &lines {
            line(self.on, (MARGIN - 3, y), words, Letters::Reading, size, INK);
            y += 96;
        }
        let mut top = LIST;
        if !notes.is_empty() {
            let mut y = LIST + 52;
            for note in notes {
                for words in self.broken(note, Letters::Plain, 30, wide - 2 * MARGIN) {
                    line(self.on, (MARGIN, y), &words, Letters::Plain, 30, QUIET);
                    y += 40;
                }
            }
            top += said(self.on, notes);
        }
        let paged = *earlier || *later;
        let foot = self.on.height() - FOOT;
        let end = if paged { foot - STRIP } else { foot };
        let deep: Vec<i32> = rows.iter().map(|row| depth(self.on, row)).collect();
        let many = i32::try_from(rows.len()).unwrap_or(1).max(1);
        // Spread over the room there is, but never so far apart that a short
        // list looks as if some of it were missing.
        let air = ((end - top - deep.iter().sum::<i32>()) / many).clamp(0, 60);
        for (nth, (row, deep)) in rows.iter().zip(deep).enumerate() {
            let part = Part::new(0, top, wide, deep + air);
            self.app(part, row);
            if nth > 0 || !notes.is_empty() {
                let rule = Part::new(WORDS, top, wide - WORDS - MARGIN, 2);
                self.on.fill(rule, RULE);
            }
            top += part.height;
        }
        if paged {
            self.strip(foot - STRIP, *earlier, *later);
        }
        self.foot(buttons);
    }

    fn app(&mut self, part: Part, row: &Choice) {
        let room = part.width - WORDS - MARGIN;
        let about = self.broken(&row.about, Letters::Plain, 28, room);
        let deep = 46 + 36 * i32::try_from(about.len()).unwrap_or(1);
        let mut y = part.y + (part.height - deep) / 2 + 38;
        self.tick(
            (MARGIN, part.y + (part.height - BOX) / 2),
            row.ticked,
            INK,
            PAPER,
        );
        line(self.on, (WORDS, y), &row.title, Letters::Reading, 42, INK);
        for words in about {
            y += if y == part.y + (part.height - deep) / 2 + 38 {
                42
            } else {
                36
            };
            line(self.on, (WORDS + 1, y), &words, Letters::Plain, 28, INK);
        }
        self.touch(part, &row.action);
    }

    /// The way to the rest of the list, on the side it lies.
    fn strip(&mut self, y: i32, earlier: bool, later: bool) {
        let wide = self.wide();
        self.on
            .fill(Part::new(MARGIN, y, wide - 2 * MARGIN, 2), RULE);
        let half = wide / 2;
        if earlier {
            self.on
                .glyph((MARGIN - 12, y + 22), Glyph::Previous, 52, INK);
            line(
                self.on,
                (MARGIN + 52, y + 60),
                "Back",
                Letters::Plain,
                34,
                INK,
            );
            self.touch(Part::new(0, y, half, STRIP), crate::welcome::LESS);
        }
        if later {
            let words = self.on.width("More", Letters::Plain, 34);
            self.on
                .glyph((wide - MARGIN - 40, y + 22), Glyph::Next, 52, INK);
            line(
                self.on,
                (wide - MARGIN - 52 - words, y + 60),
                "More",
                Letters::Plain,
                34,
                INK,
            );
            self.touch(Part::new(half, y, wide - half, STRIP), crate::welcome::MORE);
        }
    }

    fn poem(&mut self, lines: &[&str], buttons: &[Button]) {
        const LEAD: i32 = 52;
        const SPACE: i32 = 28;
        let wide = self.wide();
        let whole = |n: usize| i32::try_from(n).unwrap_or(0);
        let breaks = lines.len().div_ceil(4).saturating_sub(1);
        let verse = whole(lines.len()) * LEAD + whole(breaks) * SPACE;
        // The poem has what it needs first, and the block over it the rest.
        let height = (self.on.height() - FOOT - verse - 130).max(417);
        let block = Part::new(0, 0, wide, height);
        self.scene(block, Tone::Dark, stand(Figure::Gryphon, block, 417, 600));
        self.back(PAPER);
        line(self.on, (102, 64), "Verses", Letters::Plain, 38, PAPER);
        let mut y = height - 212;
        for words in ["Hope is the thing", "with feathers"] {
            line(self.on, (MARGIN - 3, y), words, Letters::Reading, 76, PAPER);
            y += 84;
        }
        line(
            self.on,
            (MARGIN, height - 52),
            "Emily Dickinson",
            Letters::Plain,
            34,
            PAPER,
        );
        let mut y = height + 80;
        for stanza in lines.chunks(4) {
            for words in stanza {
                line(self.on, (MARGIN, y), words, Letters::Reading, 46, INK);
                y += LEAD;
            }
            y += SPACE;
        }
        self.foot(buttons);
    }
}

/// A figure at the right of the block over a list, beside the title.
fn at_right(figure: Figure, block: Part) -> Stand {
    // Its wing runs off the edge of the engraving, so it stands against the
    // edge of the page.
    if figure == Figure::Gryphon {
        return stand(figure, block, 417, 560);
    }
    // The part of the engraving with the figure's head in it, 440 across.
    let (left, top, scale) = match figure {
        Figure::Turtle => (653, 38, 600),
        Figure::Humpty => (330, 24, 600),
        Figure::Kings => (170, 150, 700),
        Figure::Reader => (60, 140, 640),
        Figure::Rabbit => (300, 14, 480),
        Figure::Footmen => (590, 30, 620),
        Figure::Chair | Figure::Gryphon => (120, 0, 400),
    };
    let grown = |n: i32| n * block.height / LIST;
    let scale = grown(scale);
    Stand {
        figure,
        scale,
        x: block.width - grown(430) - left * scale / 1000,
        y: grown(20) - top * scale / 1000,
        flipped: false,
    }
}

/// The two chessmen in the middle of a block of their own.
fn centred(figure: Figure, block: Part) -> Stand {
    let scale = 1050 * block.height / 891;
    Stand {
        figure,
        scale,
        x: block.width / 2 - 505 * scale / 1000,
        y: block.height / 30 - 165 * scale / 1000,
        flipped: false,
    }
}

#[cfg(test)]
mod tests {
    use super::shared;

    #[test]
    fn a_list_takes_as_few_pages_as_it_needs_and_leaves_no_lone_row() {
        assert_eq!(shared(&[110; 7], 800, 700), [(0, 7)]);
        assert_eq!(shared(&[110; 8], 800, 700), [(0, 4), (4, 8)]);
        assert_eq!(shared(&[110; 9], 800, 700), [(0, 5), (5, 9)]);
        assert_eq!(shared(&[], 800, 700), [(0, 0)]);
    }

    #[test]
    fn deep_rows_are_never_shared_onto_a_page_they_do_not_fit() {
        let deep = [300, 300, 100, 100, 100];
        for (from, to) in shared(&deep, 600, 600) {
            assert!(deep[from..to].iter().sum::<i32>() <= 600);
        }
        // One deeper than a page is still on one.
        assert_eq!(shared(&[900, 100], 600, 600), [(0, 1), (1, 2)]);
    }
}
