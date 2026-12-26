//! Type and rules drawn straight on paper.
//!
//! A playbill is lines of very different sizes centred one under another, and
//! a cast list is names and figures joined by dots. No list of rows looks like
//! either, so those pages are composed here and shown as pictures. A page is
//! made of several strips rather than one sheet: each answers its own taps,
//! and one that has not changed is not sent to the panel again.

use kobo_sdk::{action_id, ActionId, DisplayMetrics};
use kobo_text::page_font_session::{PageFontSession, PageGlyph};
use kobo_ui::PictureLink;
use std::collections::HashMap;
use std::rc::Rc;

/// The largest letters drawn. The rasteriser stops a little above this.
const LARGEST: i32 = 248;

/// Which cut of the typeface.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Cut {
    Text,
    Bold,
    Italic,
}

impl Cut {
    const fn styles(self) -> (bool, bool) {
        match self {
            Self::Text => (false, false),
            Self::Bold => (true, false),
            Self::Italic => (false, true),
        }
    }
}

/// A size of type and the distance between its lines, both in pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Setting {
    pub size: u32,
    pub leading: i32,
    pub cut: Cut,
    /// How dark it is printed. Words that only lead up to others are lighter.
    pub ink: u8,
}

impl Setting {
    pub fn new(size: i32, leading_percent: i32, cut: Cut) -> Self {
        let size = size.clamp(8, LARGEST);
        Self {
            size: u32::try_from(size).unwrap_or(8),
            leading: size * leading_percent / 100,
            cut,
            ink: u8::MAX,
        }
    }

    /// The same, printed lighter.
    pub const fn light(self) -> Self {
        Self { ink: 150, ..self }
    }

    /// The space put between spaced capitals.
    fn apart(self) -> i32 {
        i32::try_from(self.size).unwrap_or(0) * 14 / 100
    }

    pub const fn cut(self, cut: Cut) -> Self {
        Self { cut, ..self }
    }
}

/// The typeface, with the letters already drawn kept for the next line. A page
/// uses each letter many times, and drawing one takes longer than anything
/// else done with it.
pub struct Face {
    faces: PageFontSession,
    letters: HashMap<(char, u32, Cut), Option<Rc<PageGlyph>>>,
    widths: HashMap<(char, u32, Cut), i32>,
}

impl Face {
    /// The book face that the reader sets the play itself in, so the bill and
    /// the pages behind it are one print.
    ///
    /// # Errors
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

    fn advance(&mut self, letter: char, size: u32, cut: Cut) -> i32 {
        let (bold, italic) = cut.styles();
        let faces = &self.faces;
        *self.widths.entry((letter, size, cut)).or_insert_with(|| {
            faces
                .advance(letter, size, bold, italic)
                .map_or(0, |advance| i32::try_from(advance).unwrap_or(0))
        })
    }

    pub fn width(&mut self, text: &str, setting: Setting) -> i32 {
        text.chars()
            .map(|letter| self.advance(letter, setting.size, setting.cut))
            .sum()
    }

    pub fn spaced_width(&mut self, text: &str, setting: Setting) -> i32 {
        let text = text.to_uppercase();
        let count = i32::try_from(text.chars().count()).unwrap_or(0);
        self.width(&text, setting) + (count - 1).max(0) * setting.apart()
    }

    fn letter(&mut self, letter: char, setting: Setting) -> Option<Rc<PageGlyph>> {
        let (bold, italic) = setting.cut.styles();
        // The largest letters are used once each and take tens of kilobytes,
        // so only the ones that come back are worth keeping.
        if setting.size > 100 {
            return self
                .faces
                .raster(letter, setting.size, bold, italic)
                .map(Rc::new);
        }
        let faces = &self.faces;
        self.letters
            .entry((letter, setting.size, setting.cut))
            .or_insert_with(|| {
                faces
                    .raster(letter, setting.size, bold, italic)
                    .map(Rc::new)
            })
            .clone()
    }

    /// How tall a line of this size is by nature, and how far down it the
    /// letters stand.
    fn line(&self, setting: Setting) -> (i32, i32) {
        let (bold, italic) = setting.cut.styles();
        self.faces
            .line_metrics(setting.size, bold, italic)
            .map_or((0, 0), |(height, ascent)| {
                (i32::try_from(height).unwrap_or(0), ascent)
            })
    }

    /// `text` cut to `width`, with a mark where words were left out.
    pub fn clipped(&mut self, text: &str, setting: Setting, width: i32) -> String {
        if self.width(text, setting) <= width {
            return text.to_owned();
        }
        let mut kept = text;
        while let Some(at) = kept.rfind(' ') {
            kept = kept[..at].trim_end_matches([',', '.', ';', ':', ' ', '\u{2014}']);
            let marked = format!("{kept}\u{2026}");
            if self.width(&marked, setting) <= width {
                return marked;
            }
        }
        let mut letters = text.to_owned();
        while letters.pop().is_some() {
            let marked = format!("{letters}\u{2026}");
            if self.width(&marked, setting) <= width {
                return marked;
            }
        }
        String::new()
    }

    /// Breaks text into at most `most` lines no wider than `width`.
    pub fn lines(&mut self, text: &str, setting: Setting, width: i32, most: usize) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        let mut words = text.split_whitespace().peekable();
        let mut line = String::new();
        while let Some(word) = words.next() {
            let longer = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if self.width(&longer, setting) <= width || line.is_empty() {
                line = longer;
                continue;
            }
            if lines.len() + 1 == most {
                let rest = std::iter::once(word)
                    .chain(words.by_ref())
                    .collect::<Vec<_>>()
                    .join(" ");
                line = format!("{line} {rest}");
                break;
            }
            lines.push(std::mem::replace(&mut line, word.to_owned()));
        }
        if !line.is_empty() {
            lines.push(self.clipped(&line, setting, width));
        }
        lines
    }
}

/// One strip of a page.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Sheet {
    pub width: i32,
    pub height: i32,
    /// One grey byte a pixel, row by row.
    pub grey: Vec<u8>,
    pub links: Vec<PictureLink>,
    /// What is written on it, a line for each piece of text.
    pub words: String,
    /// Text that ran off the paper or over other ink, for the tests.
    #[cfg(test)]
    pub faults: Vec<String>,
}

impl Sheet {
    pub fn new(width: i32, height: i32) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        let size = usize::try_from(width * height).unwrap_or(1);
        Self {
            width,
            height,
            grey: vec![255; size],
            links: Vec::new(),
            words: String::new(),
            #[cfg(test)]
            faults: Vec::new(),
        }
    }

    fn dot(&mut self, x: i32, y: i32, ink: u8) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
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

    /// Reverses a box, for the one thing in a row that is chosen.
    pub fn reverse(&mut self, x: i32, y: i32, width: i32, height: i32) {
        for row in y.max(0)..(y + height).min(self.height) {
            for column in x.max(0)..(x + width).min(self.width) {
                let at = usize::try_from(row * self.width + column).unwrap_or(usize::MAX);
                if let Some(paper) = self.grey.get_mut(at) {
                    *paper = 255 - *paper;
                }
            }
        }
    }

    pub fn write(&mut self, face: &mut Face, text: &str, x: i32, y: i32, setting: Setting) {
        self.words.push_str(text);
        self.words.push('\n');
        self.set(face, text, x, y, setting);
    }

    fn set(&mut self, face: &mut Face, text: &str, x: i32, y: i32, setting: Setting) {
        let strength = u16::from(setting.ink);
        let (natural, ascent) = face.line(setting);
        let baseline = y + (setting.leading - natural) / 2 + ascent;
        let mut pen = x;
        #[cfg(test)]
        let mut bad = 0;
        for letter in text.chars() {
            if let Some(glyph) = face.letter(letter, setting) {
                let across = usize::try_from(glyph.width).unwrap_or(0);
                if across > 0 {
                    for (row, inks) in glyph.coverage.chunks(across).enumerate() {
                        let y = baseline + glyph.top + i32::try_from(row).unwrap_or(0);
                        for (column, &ink) in inks.iter().enumerate() {
                            if ink > 0 {
                                let x = pen + glyph.left + i32::try_from(column).unwrap_or(0);
                                let ink = u16::from(ink) * strength / 255;
                                #[cfg(test)]
                                {
                                    bad += i32::from(ink > 90 && !self.is_bare(x, y));
                                }
                                self.dot(x, y, u8::try_from(ink).unwrap_or(u8::MAX));
                            }
                        }
                    }
                }
            }
            pen += face.advance(letter, setting.size, setting.cut);
        }
        // Two letters may touch in a pixel or two.
        #[cfg(test)]
        if bad > 6 {
            self.faults.push(format!("{text} at {x}, {y}: {bad}"));
        }
    }

    #[cfg(test)]
    fn is_bare(&self, x: i32, y: i32) -> bool {
        let is_on = (0..self.width).contains(&x) && (0..self.height).contains(&y);
        let at = usize::try_from(y * self.width + x).unwrap_or(usize::MAX);
        is_on && self.grey.get(at).is_some_and(|paper| *paper > 128)
    }

    pub fn centred(&mut self, face: &mut Face, text: &str, y: i32, setting: Setting) {
        let x = (self.width - face.width(text, setting)) / 2;
        self.write(face, text, x, y, setting);
    }

    /// Capitals set apart from one another, for the small lines of a bill.
    pub fn spaced(&mut self, face: &mut Face, text: &str, x: i32, y: i32, setting: Setting) {
        self.words.push_str(text);
        self.words.push('\n');
        let mut pen = x;
        for letter in text.to_uppercase().chars() {
            self.set(face, letter.encode_utf8(&mut [0; 4]), pen, y, setting);
            pen += face.advance(letter, setting.size, setting.cut) + setting.apart();
        }
    }

    pub fn spaced_centred(&mut self, face: &mut Face, text: &str, y: i32, setting: Setting) {
        let x = (self.width - face.spaced_width(text, setting)) / 2;
        self.spaced(face, text, x, y, setting);
    }

    /// Writes so that the text ends at `right`, and says where it began.
    pub fn ending(
        &mut self,
        face: &mut Face,
        text: &str,
        right: i32,
        y: i32,
        setting: Setting,
    ) -> i32 {
        let x = right - face.width(text, setting);
        self.write(face, text, x, y, setting);
        x
    }

    /// The dots between a name and its figure. They stand on one grid across
    /// the page, so the dots of one line are under those of the line before.
    pub fn leaders(&mut self, face: &mut Face, from: i32, to: i32, y: i32, setting: Setting) {
        let step = i32::try_from(setting.size).unwrap_or(16) * 6 / 10;
        let mut x = (from / step + 1) * step;
        while x + step / 2 < to {
            self.set(face, ".", x, y, setting);
            x += step;
        }
    }

    /// The heavy and the light rule a bill is divided by. Returns what is left
    /// under them.
    pub fn double_rule(&mut self, x: i32, y: i32, width: i32, m: &Measures) -> i32 {
        self.rule(x, y, width, m.heavy);
        let light = y + m.heavy + m.mm(4);
        self.rule(x, light, width, m.light);
        light + m.light
    }

    /// Makes a box answer a tap.
    pub fn link(&mut self, name: &str, x: i32, y: i32, width: i32, height: i32) {
        self.link_to(action_id(name), x, y, width, height);
    }

    fn link_to(&mut self, action: ActionId, x: i32, y: i32, width: i32, height: i32) {
        let edge = |at: i32, most: i32| u32::try_from(at.clamp(0, most)).unwrap_or(0);
        let (left, top) = (edge(x, self.width), edge(y, self.height));
        let (right, foot) = (edge(x + width, self.width), edge(y + height, self.height));
        if right > left && foot > top {
            self.links.push(PictureLink {
                action,
                x: left,
                y: top,
                width: right - left,
                height: foot - top,
            });
        }
    }
}

/// Every measure the drawn pages share, taken from the panel in tenths of a
/// millimetre so that a bill is the same size in the hand on every reader.
#[derive(Clone, Copy, Debug)]
pub struct Measures {
    metrics: DisplayMetrics,
    /// The heavy rule and the light one.
    pub heavy: i32,
    pub light: i32,
    pub margin: i32,
    pub gap: i32,
    /// The least height of anything that answers a tap.
    pub touch: i32,
    pub body: Setting,
    pub small: Setting,
    pub name: Setting,
    /// Small capitals set apart, over a block.
    pub kicker: Setting,
    /// The title of a play in a list.
    pub title: Setting,
}

impl Measures {
    pub fn of(metrics: DisplayMetrics) -> Self {
        let mm = |tenths: i32| metrics.tenth_mm(tenths).max(1);
        let scale = metrics.text_scale.percent();
        // Titles grow half as fast as the text. At the largest size one that
        // grew in step would be the whole page.
        let slow = (100 + scale) / 2;
        let sized = |tenths: i32, percent: i32| metrics.tenth_mm(tenths) * percent / 100;
        Self {
            metrics,
            heavy: mm(4),
            light: mm(1).max(2),
            margin: mm(46),
            gap: mm(12),
            touch: mm(72),
            body: Setting::new(sized(28, scale), 132, Cut::Text),
            small: Setting::new(sized(24, scale), 130, Cut::Text),
            name: Setting::new(sized(28, scale), 132, Cut::Bold),
            kicker: Setting::new(sized(21, slow), 130, Cut::Bold),
            title: Setting::new(sized(40, slow), 114, Cut::Bold),
        }
    }

    pub fn mm(&self, tenths: i32) -> i32 {
        self.metrics.tenth_mm(tenths).max(1)
    }
}

/// A title broken into lines, each with the size it is set at.
pub type Lines = Vec<(String, Setting)>;

/// Words that a printer sets small on a line of their own.
fn is_small(word: &str) -> bool {
    matches!(
        word,
        "THE" | "A" | "AN" | "OF" | "OR" | "AND" | "IN" | "TO" | "WITH" | "FOR" | "ON" | "BY"
    )
}

/// Sets a title the way a playbill does: every line as wide as the page
/// allows, so a short word is set larger than a long one.
///
/// Of all the ways to break the words that fit in `height`, the one that puts
/// the most ink on the page is taken.
pub fn display(
    face: &mut Face,
    title: &str,
    width: i32,
    height: i32,
    largest: i32,
    most_lines: usize,
) -> Lines {
    let title = title.to_uppercase();
    let words: Vec<&str> = title.split_whitespace().collect();
    let mut best: Option<(i64, Lines)> = None;
    let mut cuts = Vec::new();
    breaks(words.len(), most_lines, 0, &mut cuts, &mut |ends| {
        let mut lines = Vec::new();
        let (mut tall, mut ink) = (0, 0_i64);
        let mut from = 0;
        for &end in ends {
            let line = &words[from..end];
            from = end;
            let text = line.join(" ");
            let most = if line.iter().all(|word| is_small(word)) {
                largest * 2 / 5
            } else {
                largest
            };
            let trial = Setting::new(100, 100, Cut::Bold);
            let natural = face.width(&text, trial).max(1);
            let mut size = (width * 100 / natural).min(most).min(LARGEST);
            while size > 8 && face.width(&text, Setting::new(size, 100, Cut::Bold)) > width {
                size -= 1;
            }
            let setting = Setting::new(size, 104, Cut::Bold);
            tall += setting.leading;
            ink += i64::from(size) * i64::from(face.width(&text, setting));
            lines.push((text, setting));
        }
        if tall > height {
            return;
        }
        if best.as_ref().is_none_or(|(most, _)| ink > *most) {
            best = Some((ink, lines));
        }
    });
    if let Some((_, lines)) = best {
        return lines;
    }
    // Nothing fits as display type, so it is set as a plain line.
    let setting = Setting::new((height / 2).min(largest), 104, Cut::Bold);
    vec![(face.clipped(&title, setting, width), setting)]
}

/// Every way of ending up to `lines` lines among `count` words.
fn breaks(
    count: usize,
    lines: usize,
    from: usize,
    ends: &mut Vec<usize>,
    each: &mut impl FnMut(&[usize]),
) {
    if from == count {
        if count > 0 {
            each(ends);
        }
        return;
    }
    if ends.len() == lines {
        return;
    }
    // The last line takes what is left, whatever it is.
    let first = if ends.len() + 1 == lines {
        count
    } else {
        from + 1
    };
    for end in first..=count {
        ends.push(end);
        breaks(count, lines, end, ends, each);
        ends.pop();
    }
}

pub fn height(lines: &Lines) -> i32 {
    lines.iter().map(|(_, setting)| setting.leading).sum()
}
