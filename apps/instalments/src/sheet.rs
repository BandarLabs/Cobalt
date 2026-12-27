//! Setting a page of type as one picture.
//!
//! A title across a whole page, a rule thick over thin and two columns under
//! a chapter heading are what a printed page is made of, and no list of rows
//! looks like one. Pages here are composed at the panel's own size. Every
//! measure is in tenths of a millimetre, so a page has the same type in the
//! hand on every reader, and the text size the owner chose is followed too.
//!
//! What can be tapped is a whole part of the page and never a small mark.

mod lists;

pub use lists::{holds, Entry, Item, EARLIER, LATER};

/// Where English words may break. The reading page breaks them by the same
/// file, but it is private to the crate that draws the page, so it is named
/// here by its path. Only one of its two spellings is asked for.
#[allow(dead_code)]
#[path = "../../../crates/kobo-ui/src/hyphenate.rs"]
mod hyphenate;

use hyphenate::Hyphenation;
use kobo_sdk::DisplayMetrics;
use kobo_text::page_font_session::{PageFontSession, PageGlyph};
use std::collections::HashMap;
use std::rc::Rc;

/// A part of the page that answers a tap, in pixels from the top left.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Place {
    pub action: String,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// A finished page.
#[derive(Clone, Debug)]
pub struct Printed {
    pub width: u32,
    pub height: u32,
    /// One grey byte a pixel, row by row.
    pub grey: Vec<u8>,
    pub places: Vec<Place>,
    /// Every line that was set, for tests to read what a page says.
    #[cfg(test)]
    pub words: Vec<Set>,
}

/// One line of a page as it was set: its words and the ink they take up.
#[cfg(test)]
#[derive(Clone, Debug)]
pub struct Set {
    pub text: String,
    pub left: i32,
    pub right: i32,
    pub top: i32,
    pub foot: i32,
}

/// Which cut of the typeface.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Cut {
    Text,
    Heading,
    Italic,
}

impl Cut {
    const fn styles(self) -> (bool, bool) {
        match self {
            Self::Text => (false, false),
            Self::Heading => (true, false),
            Self::Italic => (false, true),
        }
    }
}

/// A size of type and the distance between its lines, both in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Setting {
    pub size: u32,
    pub leading: i32,
    pub cut: Cut,
}

/// The typeface pages are set in, with the letters already drawn.
pub struct Type {
    faces: PageFontSession,
    /// A page uses each letter a few dozen times. Drawing one takes longer
    /// than anything else done with it, so it is done once.
    letters: HashMap<(char, u32, Cut), Option<Rc<PageGlyph>>>,
    widths: HashMap<(char, u32, Cut), i32>,
}

/// How many letters are kept drawn. A list of authors in four sizes needs
/// about three hundred.
const MOST_LETTERS: usize = 900;

impl Type {
    /// The book face the reader itself sets prose in, so a page and the text
    /// behind it are one book.
    ///
    /// # Errors
    ///
    /// Only when the compiled-in fonts cannot be parsed.
    pub fn new() -> Result<Self, &'static str> {
        let mut faces =
            PageFontSession::from_bytes(kobo_text::SERIF_FONT, kobo_text::SERIF_HEADING_FONT)?;
        faces.set_italic(kobo_text::SERIF_ITALIC_FONT, kobo_text::SERIF_ITALIC_FONT)?;
        Ok(Self {
            faces,
            letters: HashMap::new(),
            widths: HashMap::new(),
        })
    }

    /// Whether nearly all of `text` can be drawn. A book in a script this
    /// face does not have gets an ordinary screen instead of a page of gaps.
    pub fn can_set(&self, text: &str) -> bool {
        let letters = text.chars().filter(|letter| !letter.is_whitespace());
        let (mut all, mut gone) = (0_usize, 0_usize);
        for letter in letters {
            all += 1;
            gone += usize::from(!self.faces.has_glyph(letter, true, false));
        }
        gone * 12 <= all
    }

    pub fn width(&mut self, text: &str, setting: Setting) -> i32 {
        let Setting { size, cut, .. } = setting;
        let (bold, italic) = cut.styles();
        let faces = &self.faces;
        text.chars()
            .map(|letter| {
                *self.widths.entry((letter, size, cut)).or_insert_with(|| {
                    faces
                        .advance(letter, size, bold, italic)
                        .map_or(0, |advance| i32::try_from(advance).unwrap_or(0))
                })
            })
            .sum()
    }

    fn letter(&mut self, letter: char, size: u32, cut: Cut) -> Option<Rc<PageGlyph>> {
        let (bold, italic) = cut.styles();
        if self.letters.len() > MOST_LETTERS {
            self.letters.clear();
        }
        let faces = &self.faces;
        self.letters
            .entry((letter, size, cut))
            .or_insert_with(|| faces.raster(letter, size, bold, italic).map(Rc::new))
            .clone()
    }

    /// How tall a line of this size is by nature, and how far down it the
    /// letters stand.
    fn line(&self, size: u32, cut: Cut) -> (i32, i32) {
        let (bold, italic) = cut.styles();
        self.faces
            .line_metrics(size, bold, italic)
            .map_or((0, 0), |(height, ascent)| {
                (i32::try_from(height).unwrap_or(0), ascent)
            })
    }
}

/// One line ready to be drawn.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Line {
    pub text: String,
    /// How far in it starts, for the first line of a paragraph.
    pub indent: i32,
    /// The last line of a paragraph, which is not stretched to the edge.
    pub ends: bool,
    /// It ends in the middle of a word.
    pub broken: bool,
}

/// The measures every page is built from.
#[derive(Clone, Copy, Debug)]
pub struct Measures {
    pub margin: i32,
    pub gutter: i32,
    /// Half the page less half the gutter.
    pub column: i32,
    /// The whole page between its margins.
    pub line: i32,
    pub heavy: i32,
    pub light: i32,
    pub gap: i32,
    pub body: Setting,
    pub large: Setting,
    pub kicker: Setting,
    pub small: Setting,
    pub entry: Setting,
    pub entry_note: Setting,
    pub foot_row: i32,
    metrics: DisplayMetrics,
}

fn pixels(length: i32) -> u32 {
    u32::try_from(length.clamp(8, 400)).unwrap_or(8)
}

impl Measures {
    pub fn of(metrics: &DisplayMetrics) -> Self {
        let percent = metrics.text_scale.percent();
        // Headings grow half as fast as the text. At the largest size a
        // heading that grew in step would be the whole page.
        let head_percent = (100 + percent) / 2;
        let mm = |tenths: i32| metrics.tenth_mm(tenths).max(1);
        let setting = |tenths: i32, percent: i32, leading: i32, cut: Cut| {
            let size = metrics.tenth_mm(tenths) * percent / 100;
            Setting {
                size: pixels(size),
                leading: size * leading / 100,
                cut,
            }
        };
        let margin = metrics.screen_margin().max(mm(30));
        let gutter = mm(32);
        let entry = setting(29, head_percent, 118, Cut::Heading);
        Self {
            margin,
            gutter,
            column: (metrics.width - 2 * margin - gutter) / 2,
            line: metrics.width - 2 * margin,
            heavy: mm(3),
            light: mm(1),
            gap: mm(12),
            body: setting(27, percent, 134, Cut::Text),
            large: setting(36, percent, 134, Cut::Text),
            kicker: setting(26, percent, 130, Cut::Italic),
            small: setting(23, percent, 130, Cut::Text),
            entry_note: setting(23, head_percent, 126, Cut::Text),
            foot_row: mm(80).max(entry.leading + mm(26)),
            entry,
            metrics: *metrics,
        }
    }

    pub fn mm(&self, tenths: i32) -> i32 {
        self.metrics.tenth_mm(tenths).max(1)
    }

    /// Heading type of a size in tenths of a millimetre.
    pub fn heading(&self, tenths: i32) -> Setting {
        let percent = (100 + self.metrics.text_scale.percent()) / 2;
        let size = self.metrics.tenth_mm(tenths) * percent / 100;
        Setting {
            size: pixels(size),
            leading: size * 110 / 100,
            cut: Cut::Heading,
        }
    }
}

/// The page being printed on.
pub struct Sheet {
    pub width: i32,
    pub height: i32,
    grey: Vec<u8>,
    places: Vec<Place>,
    #[cfg(test)]
    words: Vec<Set>,
}

impl Sheet {
    pub fn new(metrics: &DisplayMetrics) -> Self {
        let (width, height) = (metrics.width.max(1), metrics.height.max(1));
        let area = usize::try_from(width).unwrap_or(1) * usize::try_from(height).unwrap_or(1);
        Self {
            width,
            height,
            grey: vec![255; area],
            places: Vec::new(),
            #[cfg(test)]
            words: Vec::new(),
        }
    }

    pub fn finish(self) -> Printed {
        Printed {
            width: u32::try_from(self.width).unwrap_or(1),
            height: u32::try_from(self.height).unwrap_or(1),
            grey: self.grey,
            places: self.places,
            #[cfg(test)]
            words: self.words,
        }
    }

    /// Ink on paper, or paper left clear in a band of ink.
    fn dot(&mut self, x: i32, y: i32, ink: u8, clear: bool) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return;
        }
        let at = usize::try_from(y * self.width + x).unwrap_or(usize::MAX);
        if let Some(paper) = self.grey.get_mut(at) {
            *paper = if clear {
                (*paper).max(ink)
            } else {
                (*paper).min(255 - ink)
            };
        }
    }

    pub fn rule(&mut self, x: i32, y: i32, width: i32, height: i32) {
        for row in y..y + height {
            for column in x..x + width {
                self.dot(column, row, 255, false);
            }
        }
    }

    pub fn write(&mut self, face: &mut Type, text: &str, x: i32, y: i32, setting: Setting) {
        self.set(face, text, (x, y), setting, 0, false);
    }

    /// Type left white in a band that is already black.
    fn write_clear(&mut self, face: &mut Type, text: &str, x: i32, y: i32, setting: Setting) {
        self.set(face, text, (x, y), setting, 0, true);
    }

    /// Draws one line, with `slack` pixels shared out among its spaces.
    fn set(
        &mut self,
        face: &mut Type,
        text: &str,
        (x, y): (i32, i32),
        setting: Setting,
        slack: i32,
        clear: bool,
    ) {
        let (natural, ascent) = face.line(setting.size, setting.cut);
        let baseline = y + (setting.leading - natural) / 2 + ascent;
        #[cfg(test)]
        self.words.push(Set {
            text: text.to_owned(),
            left: x,
            right: x + face.width(text, setting) + slack,
            top: baseline - i32::try_from(setting.size).unwrap_or(0) * 7 / 10,
            foot: baseline,
        });
        let spaces = i32::try_from(text.matches(' ').count()).unwrap_or(0);
        let (mut pen, mut passed) = (x, 0);
        for letter in text.chars() {
            if let Some(glyph) = face.letter(letter, setting.size, setting.cut) {
                let across = usize::try_from(glyph.width).unwrap_or(0);
                if across > 0 {
                    for (row, inks) in glyph.coverage.chunks(across).enumerate() {
                        let y = baseline + glyph.top + i32::try_from(row).unwrap_or(0);
                        for (column, &ink) in inks.iter().enumerate() {
                            if ink > 0 {
                                let x = pen + glyph.left + i32::try_from(column).unwrap_or(0);
                                self.dot(x, y, ink, clear);
                            }
                        }
                    }
                }
            }
            let mut buffer = [0; 4];
            pen += face.width(letter.encode_utf8(&mut buffer), setting);
            if letter == ' ' && spaces > 0 {
                passed += 1;
                pen += slack * passed / spaces - slack * (passed - 1) / spaces;
            }
        }
    }

    pub fn centred(&mut self, face: &mut Type, text: &str, y: i32, setting: Setting) -> i32 {
        let across = face.width(text, setting);
        self.write(face, text, (self.width - across) / 2, y, setting);
        y + setting.leading
    }

    pub fn place(&mut self, action: impl Into<String>, x: i32, y: i32, width: i32, height: i32) {
        let edge = |at: i32, most: i32| u32::try_from(at.clamp(0, most)).unwrap_or(0);
        let (left, top) = (edge(x, self.width), edge(y, self.height));
        let (right, foot) = (edge(x + width, self.width), edge(y + height, self.height));
        if right > left && foot > top {
            self.places.push(Place {
                action: action.into(),
                x: left,
                y: top,
                width: right - left,
                height: foot - top,
            });
        }
    }

    /// The name of the page between a thick rule and a thin one, with a line
    /// of facts left and right. Returns where what follows may start.
    pub fn nameplate(
        &mut self,
        face: &mut Type,
        name: &str,
        (left, right): (&str, &str),
        measures: &Measures,
    ) -> i32 {
        let mut setting = measures.heading(92);
        while setting.size > 20 && face.width(name, setting) > measures.line * 88 / 100 {
            setting.size -= 2;
        }
        // Room for the tails of the letters above the rule.
        setting.leading = i32::try_from(setting.size).unwrap_or(0) * 130 / 100;
        let y = self.centred(face, name, measures.mm(14), setting);
        let y = y + measures.mm(6);
        self.rule(measures.margin, y, measures.line, measures.heavy);
        self.fact_line(face, (left, right), y + measures.heavy, measures)
    }

    /// A line of small type with something at each end, over a thin rule.
    pub fn fact_line(
        &mut self,
        face: &mut Type,
        (left, right): (&str, &str),
        y: i32,
        measures: &Measures,
    ) -> i32 {
        let small = measures.small;
        let words = y + measures.mm(5);
        self.write(face, left, measures.margin, words, small);
        let across = face.width(right, small);
        // At the largest text size the two would run into each other. The
        // first is the one a page cannot go without.
        if face.width(left, small) + across + measures.gutter <= measures.line {
            let x = measures.margin + measures.line - across;
            self.write(face, right, x, words, small);
        }
        let below = words + small.leading + measures.mm(5);
        self.rule(measures.margin, below, measures.line, measures.light);
        below + measures.light
    }

    /// The one thing the page is for: a black band across it, tall enough to
    /// be hit without looking. Drawn with its foot at `foot`.
    pub fn band(
        &mut self,
        face: &mut Type,
        action: &str,
        (words, note): (&str, &str),
        foot: i32,
        measures: &Measures,
    ) -> i32 {
        let setting = Setting {
            leading: measures.entry.leading.max(measures.mm(36)),
            ..measures.heading(33)
        };
        let height = setting.leading + measures.mm(60);
        let top = foot - height;
        self.rule(measures.margin, top, measures.line, height);
        let inset = measures.mm(36);
        let y = top + (height - setting.leading) / 2;
        let said = face.width(words, setting);
        let quiet = Setting {
            leading: setting.leading,
            ..measures.small
        };
        let noted = face.width(note, quiet);
        if note.is_empty() || said + noted + inset * 3 > measures.line {
            self.write_clear(face, words, (self.width - said) / 2, y, setting);
        } else {
            self.write_clear(face, words, measures.margin + inset, y, setting);
            let x = measures.margin + measures.line - inset - noted;
            self.write_clear(face, note, x, y, quiet);
        }
        self.place(action, 0, top, self.width, height);
        top
    }

    /// Prose in columns with a large first letter, stretched to both edges,
    /// from `top` down to `foot`. Says whether all of it was printed.
    pub fn prose(
        &mut self,
        face: &mut Type,
        text: &str,
        (top, foot): (i32, i32),
        columns: i32,
        setting: Setting,
        measures: &Measures,
    ) -> bool {
        let rows = (foot - top) / setting.leading.max(1);
        if rows < 1 {
            return text.is_empty();
        }
        let width = if columns > 1 {
            measures.column
        } else {
            measures.line
        };
        let most = usize::try_from(rows * columns).unwrap_or(0);
        let drop = Drop::of(face, text, setting, rows);
        let (set, whole) = Self::fitted(face, &drop, width, most, setting);
        if let Some(letter) = &drop.letter {
            let big = drop.setting;
            // The large letter stands on the line it goes down to, whatever
            // the natural height of its own line is.
            let (_, ascent) = face.line(big.size, big.cut);
            let (natural, small_ascent) = face.line(setting.size, setting.cut);
            let last = top + setting.leading * (drop.lines - 1);
            let baseline = last + (setting.leading - natural) / 2 + small_ascent;
            let (own, _) = face.line(big.size, big.cut);
            let y = baseline - ascent - (big.leading - own) / 2;
            self.write(face, letter, measures.margin, y, big);
        }
        for (number, line) in set.iter().enumerate() {
            let number = i32::try_from(number).unwrap_or(0);
            let (column, row) = (number / rows, number % rows);
            let x = measures.margin + column * (measures.column + measures.gutter);
            let y = top + row * setting.leading;
            let across = face.width(&line.text, setting);
            // A line of two or three long words is left short, since holes in
            // it would be seen before the words are.
            let left = (width - line.indent - across).max(0);
            let gaps = i32::try_from(line.text.matches(' ').count()).unwrap_or(0);
            let most = gaps * i32::try_from(setting.size).unwrap_or(0) * 9 / 10;
            let slack = if line.ends || left > most { 0 } else { left };
            self.set(
                face,
                &line.text,
                (x + line.indent, y),
                setting,
                slack,
                false,
            );
        }
        if columns > 1 {
            let x = measures.margin + measures.column + measures.gutter / 2;
            self.rule(x, top, measures.light, rows * setting.leading);
        }
        whole
    }

    /// Prose the whole width of the page, with no large letter to open it.
    fn prose_plain(
        &mut self,
        face: &mut Type,
        text: &str,
        (top, foot): (i32, i32),
        setting: Setting,
        measures: &Measures,
    ) {
        let most = usize::try_from((foot - top) / setting.leading.max(1)).unwrap_or(0);
        let shape = Shape {
            width: measures.line,
            indent: 0,
            notch: 0,
            notch_lines: 0,
        };
        let mut set = Vec::new();
        paragraph_lines(face, text, shape, setting, &mut set);
        let mut y = top;
        for line in first_lines(face, set, most, measures.line, setting) {
            let across = face.width(&line.text, setting);
            let slack = if line.ends { 0 } else { measures.line - across };
            self.set(
                face,
                &line.text,
                (measures.margin, y),
                setting,
                slack,
                false,
            );
            y += setting.leading;
        }
    }

    fn fitted(
        face: &mut Type,
        drop: &Drop<'_>,
        width: i32,
        most: usize,
        setting: Setting,
    ) -> (Vec<Line>, bool) {
        let mut set = Vec::new();
        for (number, paragraph) in drop.rest.split('\n').enumerate() {
            let shape = Shape {
                width,
                indent: if number == 0 {
                    0
                } else {
                    i32::try_from(setting.size).unwrap_or(0)
                },
                notch: if number == 0 { drop.width } else { 0 },
                notch_lines: usize::try_from(drop.lines).unwrap_or(0),
            };
            paragraph_lines(face, paragraph, shape, setting, &mut set);
            if set.len() > most {
                break;
            }
        }
        let whole = set.len() <= most;
        (first_lines(face, set, most, width, setting), whole)
    }
}

/// The large letter a chapter opens with.
struct Drop<'a> {
    letter: Option<String>,
    setting: Setting,
    /// How much of the first lines it takes, and how many of them.
    width: i32,
    lines: i32,
    rest: &'a str,
}

impl<'a> Drop<'a> {
    fn of(face: &mut Type, text: &'a str, setting: Setting, rows: i32) -> Self {
        const LINES: i32 = 3;
        let none = Self {
            letter: None,
            setting,
            width: 0,
            lines: 0,
            rest: text,
        };
        // The mark that opens a speech goes with its letter.
        let mut letters = text.char_indices();
        let mut end = None;
        for (at, letter) in letters.by_ref().take(3) {
            if letter.is_alphabetic() {
                end = Some(at + letter.len_utf8());
                break;
            }
            if !"\u{201c}\u{2018}\"'".contains(letter) {
                return none;
            }
        }
        let Some(end) = end else {
            return none;
        };
        if rows < LINES + 2 {
            return none;
        }
        let big = Setting {
            // Capitals are about seven tenths of the size they are asked for
            // at, and are to reach from the first line to the third.
            size: pixels(
                (setting.leading * (LINES - 1) + i32::try_from(setting.size).unwrap_or(0) * 7 / 10)
                    * 10
                    / 7,
            ),
            leading: setting.leading * LINES,
            cut: Cut::Heading,
        };
        let letter = text[..end].to_owned();
        let width = face.width(&letter, big) + i32::try_from(setting.size / 5).unwrap_or(0);
        Self {
            letter: Some(letter),
            setting: big,
            width,
            lines: LINES,
            rest: &text[end..],
        }
    }
}

/// The room a paragraph is set in.
#[derive(Clone, Copy)]
struct Shape {
    width: i32,
    indent: i32,
    /// Room kept clear on the left of the first lines, for a large letter.
    notch: i32,
    notch_lines: usize,
}

impl Shape {
    fn room(&self, line: usize) -> (i32, i32) {
        let mut indent = if line == 0 { self.indent } else { 0 };
        if line < self.notch_lines {
            indent += self.notch;
        }
        (indent, self.width - indent)
    }
}

/// Breaks text into lines no wider than `width`, with the slack shared out so
/// that no line is much shorter than its neighbours.
pub fn lines(face: &mut Type, text: &str, width: i32, setting: Setting) -> Vec<Line> {
    let words: Vec<(&str, i32)> = text
        .split_whitespace()
        .map(|word| (word, face.width(word, setting)))
        .collect();
    let space = face.width(" ", setting);
    let count = words.len();
    let mut cost = vec![i64::MAX; count + 1];
    let mut stop = vec![count; count + 1];
    cost[count] = 0;
    for first in (0..count).rev() {
        let mut used = -space;
        for last in first..count {
            used += words[last].1 + space;
            if used > width && last > first {
                break;
            }
            let slack = i64::from((width - used).max(0));
            let total = (slack * slack).saturating_add(cost[last + 1]);
            if total < cost[first] {
                cost[first] = total;
                stop[first] = last + 1;
            }
        }
    }
    let mut set = Vec::new();
    let mut at = 0;
    while at < count {
        let next = stop[at].max(at + 1);
        let words: Vec<&str> = words[at..next].iter().map(|(word, _)| *word).collect();
        set.push(Line {
            text: words.join(" "),
            indent: 0,
            ends: next == count,
            broken: false,
        });
        at = next;
    }
    set
}

/// A word of a paragraph, or the part of one up to a dash, where a line may
/// end too.
struct Piece<'a> {
    text: &'a str,
    width: i32,
    /// The space before it, or nothing when it follows a dash.
    gap: i32,
    /// Whether a line that ends with it is given a hyphen.
    broken: bool,
}

fn pieces<'a>(face: &mut Type, text: &'a str, setting: Setting) -> Vec<Piece<'a>> {
    let space = face.width(" ", setting);
    let mut all = Vec::new();
    for word in text.split_whitespace() {
        let mut gap = space;
        for part in word.split_inclusive('\u{2014}') {
            let core = part.trim_matches(|letter: char| !letter.is_alphabetic());
            let from = part.find(core).unwrap_or(0);
            let mut ends: Vec<usize> = hyphenate::breaks(core, Hyphenation::UsEnglish)
                .into_iter()
                .map(|at| from + at)
                .collect();
            ends.push(part.len());
            let mut start = 0;
            for end in ends {
                let text = &part[start..end];
                all.push(Piece {
                    text,
                    width: face.width(text, setting),
                    gap,
                    broken: end < part.len(),
                });
                (start, gap) = (end, 0);
            }
        }
    }
    all
}

/// Breaks prose that is stretched to the edge. Where every line ends is
/// chosen together, so that one line is not all holes because the one above
/// it was filled to the last letter.
fn paragraph_lines(
    face: &mut Type,
    text: &str,
    shape: Shape,
    setting: Setting,
    set: &mut Vec<Line>,
) {
    let pieces = pieces(face, text, setting);
    let count = pieces.len();
    let hyphen = face.width("-", setting);
    // A hyphen is worth having when it saves a good deal of white.
    let price = i64::from(shape.width) * i64::from(shape.width) / 400;
    // Lines after the ones beside a large letter all have the same room.
    let kinds = shape.notch_lines.max(1) + 1;
    let mut cost = vec![vec![0_i64; count + 1]; kinds];
    let mut stop = vec![vec![count; count + 1]; kinds];
    for first in (0..count).rev() {
        for kind in 0..kinds {
            let (_, room) = shape.room(kind);
            let (mut used, mut gaps) = (0, 0_i64);
            let mut best = i64::MAX;
            for (last, piece) in pieces.iter().enumerate().skip(first) {
                if last > first {
                    used += piece.gap;
                    gaps += i64::from(piece.gap > 0);
                }
                used += piece.width;
                if used > room && last > first {
                    break;
                }
                let mark = if piece.broken { hyphen } else { 0 };
                if used + mark > room && last > first {
                    continue;
                }
                let slack = i64::from((room - used - mark).max(0));
                let hole = if last + 1 == count {
                    0
                } else {
                    slack * slack / gaps.max(1) * if gaps == 0 { 4 } else { 1 }
                        + if piece.broken { price } else { 0 }
                };
                let after = cost[(kind + 1).min(kinds - 1)][last + 1];
                if hole + after < best {
                    best = hole + after;
                    stop[kind][first] = last + 1;
                }
            }
            cost[kind][first] = best;
        }
    }
    let (mut at, mut number) = (0, 0);
    while at < count {
        let next = stop[number.min(kinds - 1)][at].max(at + 1);
        let mut line = String::new();
        for piece in &pieces[at..next] {
            if piece.gap > 0 && !line.is_empty() {
                line.push(' ');
            }
            line.push_str(piece.text);
        }
        let broken = pieces[next - 1].broken;
        if broken {
            line.push('-');
        }
        set.push(Line {
            text: line,
            indent: shape.room(number).0,
            ends: next == count,
            broken,
        });
        at = next;
        number += 1;
    }
}

/// The first `most` lines, with the last one marked when there was more.
pub fn first_lines(
    face: &mut Type,
    mut set: Vec<Line>,
    most: usize,
    width: i32,
    setting: Setting,
) -> Vec<Line> {
    if set.len() <= most {
        return set;
    }
    set.truncate(most);
    if let Some(line) = set.last_mut() {
        line.ends = true;
        if std::mem::take(&mut line.broken) {
            let whole = line.text.rfind(' ').unwrap_or(0);
            line.text.truncate(whole);
        }
        loop {
            let marked = format!(
                "{}\u{2026}",
                line.text.trim_end_matches([',', '.', ';', ':', ' '])
            );
            if face.width(&marked, setting) + line.indent <= width {
                line.text = marked;
                break;
            }
            match line.text.rfind(' ') {
                Some(at) => line.text.truncate(at),
                None => break,
            }
        }
    }
    set
}

/// One line of text cut to a width.
pub fn one_line(face: &mut Type, text: &str, width: i32, setting: Setting) -> String {
    let whole = Line {
        text: text.split_whitespace().collect::<Vec<_>>().join(" "),
        indent: 0,
        ends: true,
        broken: false,
    };
    if face.width(&whole.text, setting) <= width {
        return whole.text;
    }
    // Two of them, so that the first is marked as not being all there is.
    first_lines(face, vec![whole.clone(), whole], 1, width, setting)
        .pop()
        .map_or_else(String::new, |line| line.text)
}

/// A title at the size it is best set in: the largest that takes the fewest
/// lines and leaves room for what stands under it. A long one is set smaller
/// and never cut, since the title is the book's name.
pub fn title_lines(
    face: &mut Type,
    title: &str,
    width: i32,
    room: i32,
    measures: &Measures,
) -> (Vec<Line>, Setting) {
    const SIZES: [(i32, usize); 12] = [
        (150, 1),
        (130, 1),
        (112, 2),
        (100, 2),
        (90, 2),
        (80, 2),
        (72, 3),
        (62, 3),
        (54, 3),
        (47, 4),
        (40, 5),
        (32, 8),
    ];
    let mut last = (Vec::new(), measures.heading(32));
    for (tenths, most) in SIZES {
        let setting = measures.heading(tenths);
        let set = lines(face, title, width, setting);
        let widest = set.iter().map(|line| face.width(&line.text, setting)).max();
        let tall = i32::try_from(set.len()).unwrap_or(i32::MAX);
        // "The" on a line of its own is half a title. A smaller size that
        // brings it down to the next word reads better.
        let is_split =
            set.len() > 1 && ["The", "A", "An"].contains(&set[0].text.as_str()) && tenths > 62;
        let fits = set.len() <= most
            && !is_split
            && widest.unwrap_or(0) <= width
            && tall.saturating_mul(setting.leading) <= room;
        last = (set, setting);
        if fits {
            break;
        }
    }
    last
}
