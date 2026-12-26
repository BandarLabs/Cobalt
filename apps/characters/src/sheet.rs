//! Setting a page of type as one picture.
//!
//! A title across a whole page, a rule thick over thin and two columns under
//! a chapter heading are what a printed page is made of, and no list of rows
//! looks like one. Pages here are composed at the panel's own size. Every
//! measure is in tenths of a millimetre, so a page has the same type in the
//! hand on every reader, and the text size the owner chose is followed too.
//!
//! What can be tapped is a whole part of the page and never a small mark.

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
    /// What the page says, in the order it was set, for the tests to read.
    #[cfg(test)]
    pub words: String,
    #[cfg(test)]
    pub lost: usize,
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
        curled(text)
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

/// A straight quotation mark is set curled, as most of the quotations have it,
/// so that a page does not have two kinds. One that opens a word turns the
/// other way, except where it stands for letters left out.
pub fn curled(text: &str) -> impl Iterator<Item = char> + '_ {
    const CUT_SHORT: [&str; 9] = [
        "tis", "twas", "twere", "twill", "twould", "twixt", "em", "un", "cause",
    ];
    text.char_indices().map(move |(at, letter)| {
        if letter != '\'' {
            return letter;
        }
        let opens = text[..at]
            .chars()
            .next_back()
            .is_none_or(|before| !before.is_alphanumeric() && !".,;:!?)\u{2026}".contains(before));
        let word: String = text[at + 1..]
            .chars()
            .take_while(|letter| letter.is_alphabetic())
            .flat_map(char::to_lowercase)
            .collect();
        if opens && !word.is_empty() && !CUT_SHORT.contains(&word.as_str()) {
            '\u{2018}'
        } else {
            '\u{2019}'
        }
    })
}

/// One line ready to be drawn.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Line {
    pub text: String,
    /// How far in it starts, for the first line of a paragraph.
    pub indent: i32,
    /// The last line of a paragraph, which is not stretched to the edge.
    pub ends: bool,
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
    words: String,
    /// Ink that fell off the page.
    #[cfg(test)]
    lost: usize,
}

impl Sheet {
    pub fn new((width, height): (i32, i32)) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        let area = usize::try_from(width).unwrap_or(1) * usize::try_from(height).unwrap_or(1);
        Self {
            width,
            height,
            grey: vec![255; area],
            places: Vec::new(),
            #[cfg(test)]
            words: String::new(),
            #[cfg(test)]
            lost: 0,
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
            #[cfg(test)]
            lost: self.lost,
        }
    }

    fn dot(&mut self, x: i32, y: i32, ink: u8) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            #[cfg(test)]
            {
                self.lost += usize::from(ink > 128);
            }
            return;
        }
        let at = usize::try_from(y * self.width + x).unwrap_or(usize::MAX);
        if let Some(paper) = self.grey.get_mut(at) {
            *paper = (*paper).min(255 - ink);
        }
    }

    pub fn rule(&mut self, x: i32, y: i32, width: i32, height: i32) {
        for row in y..y + height {
            for column in x..x + width {
                self.dot(column, row, 255);
            }
        }
    }

    pub fn write(&mut self, face: &mut Type, text: &str, x: i32, y: i32, setting: Setting) {
        self.set(face, text, (x, y), setting, 0);
        // Two names side by side are not one.
        #[cfg(test)]
        self.words.push('\n');
    }

    /// Draws one line, with `slack` pixels shared out among its spaces.
    fn set(
        &mut self,
        face: &mut Type,
        text: &str,
        (x, y): (i32, i32),
        setting: Setting,
        slack: i32,
    ) {
        #[cfg(test)]
        {
            self.words.push_str(text);
            self.words.push(' ');
        }
        let (natural, ascent) = face.line(setting.size, setting.cut);
        let baseline = y + (setting.leading - natural) / 2 + ascent;
        let spaces = i32::try_from(text.matches(' ').count()).unwrap_or(0);
        let (mut pen, mut passed) = (x, 0);
        for letter in curled(text) {
            if let Some(glyph) = face.letter(letter, setting.size, setting.cut) {
                let across = usize::try_from(glyph.width).unwrap_or(0);
                if across > 0 {
                    for (row, inks) in glyph.coverage.chunks(across).enumerate() {
                        let y = baseline + glyph.top + i32::try_from(row).unwrap_or(0);
                        for (column, &ink) in inks.iter().enumerate() {
                            if ink > 0 {
                                let x = pen + glyph.left + i32::try_from(column).unwrap_or(0);
                                self.dot(x, y, ink);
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
        facts: (&str, &str),
        y: i32,
        measures: &Measures,
    ) -> i32 {
        self.ends_in(face, facts, measures.small, y, measures)
    }

    /// The same with something to tap at the far end, which is set heavier.
    pub fn choice_line(
        &mut self,
        face: &mut Type,
        facts: (&str, &str),
        y: i32,
        measures: &Measures,
    ) -> i32 {
        let end = Setting {
            cut: Cut::Heading,
            ..measures.small
        };
        self.ends_in(face, facts, end, y, measures)
    }

    fn ends_in(
        &mut self,
        face: &mut Type,
        (left, right): (&str, &str),
        end: Setting,
        y: i32,
        measures: &Measures,
    ) -> i32 {
        let small = measures.small;
        let words = y + measures.mm(5);
        let left = one_line(face, left, measures.line, small);
        let left = left.as_str();
        self.write(face, left, measures.margin, words, small);
        let across = face.width(right, end);
        // At the largest text size the two would run into each other. The
        // first is the one a page cannot go without.
        if face.width(left, small) + across + measures.gutter <= measures.line {
            let x = measures.margin + measures.line - across;
            self.write(face, right, x, words, end);
        }
        let below = words + small.leading + measures.mm(5);
        self.rule(measures.margin, below, measures.line, measures.light);
        below + measures.light
    }

    /// Lines already broken, one under another. Returns where they end.
    pub fn set_lines(
        &mut self,
        face: &mut Type,
        set: &[Line],
        (x, y): (i32, i32),
        width: i32,
        setting: Setting,
    ) -> i32 {
        let mut y = y;
        for paragraph in set.split_inclusive(|line| line.ends) {
            let even = even_edge(face, paragraph, width, setting);
            for line in paragraph {
                let slack = if even && !line.ends {
                    (width - line.indent - face.width(&line.text, setting)).max(0)
                } else {
                    0
                };
                self.set(face, &line.text, (x + line.indent, y), setting, slack);
                y += setting.leading;
            }
        }
        y
    }

    /// Lines with an uneven right edge, for a column too narrow to stretch.
    pub fn set_ragged(
        &mut self,
        face: &mut Type,
        set: &[Line],
        (x, y): (i32, i32),
        setting: Setting,
    ) -> i32 {
        let mut y = y;
        for line in set {
            self.set(face, &line.text, (x, y), setting, 0);
            y += setting.leading;
        }
        #[cfg(test)]
        self.words.push('\n');
        y
    }

    /// A passage across the page that opens with a large letter, as a chapter
    /// does. Returns where it ends.
    pub fn opening(
        &mut self,
        face: &mut Type,
        text: &str,
        y: i32,
        setting: Setting,
        measures: &Measures,
    ) -> i32 {
        let (drop, set) = opening_lines(face, text, setting, measures);
        if let Some(letter) = &drop.letter {
            let big = drop.setting;
            // The large letter stands on the line it goes down to, whatever
            // the natural height of its own line is.
            let (own, ascent) = face.line(big.size, big.cut);
            let (natural, small_ascent) = face.line(setting.size, setting.cut);
            let last = y + setting.leading * (drop.lines - 1);
            let baseline = last + (setting.leading - natural) / 2 + small_ascent;
            let top = baseline - ascent - (big.leading - own) / 2;
            self.write(face, letter, measures.margin, top, big);
        }
        let rows = i32::try_from(set.len()).unwrap_or(0).max(drop.lines);
        self.set_lines(face, &set, (measures.margin, y), measures.line, setting);
        y + rows * setting.leading
    }

    /// A line of an index: a name, and something small at the far edge.
    pub fn index_line(
        &mut self,
        face: &mut Type,
        entry: &Entry,
        (x, y): (i32, i32),
        (width, height): (i32, i32),
        measures: &Measures,
    ) {
        let (name, note) = (measures.entry, measures.entry_note);
        let middle = |setting: Setting| y + (height - setting.leading) / 2;
        let noted = face.width(&entry.note, note);
        let room = if noted == 0 {
            width
        } else {
            width - noted - measures.gap
        };
        // A long name is set a little smaller before any of it is left out.
        let mut name = name;
        let least = name.size * 4 / 5;
        while name.size > least && face.width(&entry.name, name) > room {
            name.size -= 1;
        }
        let shown = one_line(face, &entry.name, room, name);
        self.write(face, &shown, x, middle(name), name);
        self.write(face, &entry.note, x + width - noted, middle(note), note);
        let reach = measures.gutter / 2;
        self.place(
            entry.action.clone(),
            x - reach,
            y,
            width + 2 * reach,
            height,
        );
    }

    /// An index in two columns with its foot at `foot`, under a thick rule.
    /// Returns where it starts.
    pub fn index(
        &mut self,
        face: &mut Type,
        entries: &[Entry],
        foot: i32,
        measures: &Measures,
    ) -> i32 {
        let count = i32::try_from(entries.len()).unwrap_or(0);
        let rows = (count + 1) / 2;
        let height = measures.foot_row;
        let top = foot - rows * height;
        for (number, entry) in entries.iter().enumerate() {
            let number = i32::try_from(number).unwrap_or(0);
            let (row, column) = (number / 2, number % 2);
            let x = measures.margin + column * (measures.column + measures.gutter);
            let y = top + row * height;
            if row > 0 {
                self.rule(x, y, measures.column, measures.light);
            }
            self.index_line(face, entry, (x, y), (measures.column, height), measures);
        }
        self.rule(
            measures.margin,
            top - measures.heavy,
            measures.line,
            measures.heavy,
        );
        top - measures.heavy
    }

    /// The foot of a page that is one of several. Returns where it starts.
    pub fn pager(
        &mut self,
        face: &mut Type,
        (page, pages): (usize, usize),
        measures: &Measures,
    ) -> i32 {
        let foot = self.height - measures.mm(12);
        if pages < 2 {
            return foot;
        }
        let height = measures.foot_row;
        let top = foot - height;
        self.rule(measures.margin, top, measures.line, measures.light);
        let setting = Setting {
            leading: height,
            ..measures.small
        };
        self.centred(face, &format!("{} of {pages}", page + 1), top, setting);
        let strong = Setting {
            cut: Cut::Heading,
            ..setting
        };
        let third = self.width / 3;
        if page > 0 {
            self.write(face, "Back a page", measures.margin, top, strong);
            self.place("previous", 0, top, third, height);
        }
        if page + 1 < pages {
            let across = face.width("Next page", strong);
            let x = measures.margin + measures.line - across;
            self.write(face, "Next page", x, top, strong);
            self.place("next", 2 * third, top, third, height);
        }
        top
    }
}

/// One line of an index: what is there and how much of it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Entry {
    pub action: String,
    pub name: String,
    pub note: String,
}

impl Entry {
    pub fn new(
        action: impl Into<String>,
        name: impl Into<String>,
        note: impl Into<String>,
    ) -> Self {
        Self {
            action: action.into(),
            name: name.into(),
            note: note.into(),
        }
    }
}

fn opening_lines<'a>(
    face: &mut Type,
    text: &'a str,
    setting: Setting,
    measures: &Measures,
) -> (Drop<'a>, Vec<Line>) {
    // Short enough for a large letter to be most of it, a passage has none.
    let plain = broken(face, text, measures.line, setting);
    let drop = Drop::of(face, text, setting, plain.len());
    if drop.letter.is_none() {
        return (drop, plain);
    }
    let shape = Shape {
        width: measures.line,
        notch: drop.width,
        notch_lines: usize::try_from(drop.lines).unwrap_or(0),
    };
    let mut set = Vec::new();
    paragraph_lines(face, drop.rest, shape, setting, &mut set);
    (drop, set)
}

/// How tall [`Sheet::opening`] will be.
pub fn opening_height(face: &mut Type, text: &str, setting: Setting, measures: &Measures) -> i32 {
    let (drop, set) = opening_lines(face, text, setting, measures);
    i32::try_from(set.len()).unwrap_or(0).max(drop.lines) * setting.leading
}

/// A paragraph broken for a column, each line as full as it will go.
pub fn broken(face: &mut Type, text: &str, width: i32, setting: Setting) -> Vec<Line> {
    let shape = Shape {
        width,
        notch: 0,
        notch_lines: 0,
    };
    let mut set = Vec::new();
    paragraph_lines(face, text, shape, setting, &mut set);
    set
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
    fn of(face: &mut Type, text: &'a str, setting: Setting, rows: usize) -> Self {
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
        if rows < 4 {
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
    /// Room kept clear on the left of the first lines, for a large letter.
    notch: i32,
    notch_lines: usize,
}

impl Shape {
    fn room(&self, line: usize) -> (i32, i32) {
        let indent = if line < self.notch_lines {
            self.notch
        } else {
            0
        };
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
        });
        at = next;
    }
    set
}

/// Whether a paragraph is stretched to the edge. Two or three lines of large
/// type gain nothing by it, and a line whose spaces would be twice as wide has
/// holes in it, which is worse than an uneven edge. The lines of a paragraph
/// are all set the same way.
fn even_edge(face: &mut Type, paragraph: &[Line], width: i32, setting: Setting) -> bool {
    let space = face.width(" ", setting);
    paragraph.len() > 3
        && paragraph.iter().all(|line| {
            let spaces = i32::try_from(line.text.matches(' ').count()).unwrap_or(0);
            let short = width - line.indent - face.width(&line.text, setting);
            line.ends || short <= spaces * space
        })
}

/// Fills lines one after another. For prose that is stretched to the edge,
/// where what matters is that no line has a hole in it.
fn paragraph_lines(
    face: &mut Type,
    text: &str,
    shape: Shape,
    setting: Setting,
    set: &mut Vec<Line>,
) {
    let space = face.width(" ", setting);
    let mut line = String::new();
    let mut used = 0;
    let mut number = 0;
    for word in text.split_whitespace() {
        let measured = face.width(word, setting);
        let (indent, room) = shape.room(number);
        if !line.is_empty() && used + space + measured > room {
            set.push(Line {
                text: std::mem::take(&mut line),
                indent,
                ends: false,
            });
            number += 1;
            used = 0;
        }
        if !line.is_empty() {
            line.push(' ');
            used += space;
        }
        line.push_str(word);
        used += measured;
    }
    if !line.is_empty() {
        set.push(Line {
            text: line,
            indent: shape.room(number).0,
            ends: true,
        });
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
    let whole = broken(face, text, width, setting);
    first_lines(face, whole, 1, width, setting)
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
        // "The" is not left on a line of its own over the one word it goes with.
        let alone = set.len() > 1 && matches!(set[0].text.as_str(), "The" | "A" | "An");
        let fits = set.len() <= most
            && !alone
            && widest.unwrap_or(0) <= width
            && tall.saturating_mul(setting.leading) <= room;
        last = (set, setting);
        if fits {
            break;
        }
    }
    last
}

#[cfg(test)]
mod tests {
    use super::curled;

    #[test]
    fn a_straight_mark_that_opens_a_word_turns_the_other_way_from_an_apostrophe() {
        for (typed, set) in [
            (
                "'Dear me,' cried Petito",
                "\u{2018}Dear me,\u{2019} cried Petito",
            ),
            ("alarm, 'not yet!'", "alarm, \u{2018}not yet!\u{2019}"),
            ("Clonbrony's woman", "Clonbrony\u{2019}s woman"),
            ("the ladies' maid", "the ladies\u{2019} maid"),
            (
                "'Tis he, and I told 'em",
                "\u{2019}Tis he, and I told \u{2019}em",
            ),
        ] {
            assert_eq!(curled(typed).collect::<String>(), set);
        }
    }
}
