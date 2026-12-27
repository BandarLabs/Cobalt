//! Drawing the front page.
//!
//! The page is composed as one picture at the panel's own size, because a
//! newspaper's front page is columns, rules and a headline across all of
//! them, and no list of rows looks like one. Every measure is taken in tenths
//! of a millimetre from the panel, so a page has the same type size in the
//! hand on every reader, and the text size the owner chose is followed too.
//!
//! A story's whole box answers a tap, so nothing small has to be aimed at.

use crate::paper::{counted, dateline, Paper, IN_BRIEF};
use kobo_image::Picture;
use kobo_sdk::DisplayMetrics;
use kobo_text::page_font_session::{PageFontSession, PageGlyph};
use std::collections::HashMap;
use std::rc::Rc;

/// What the paper is called, across the top of every one.
pub const NAME: &str = "Morning Paper";

/// Where a tap on the front page leads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    /// The page a story starts on, by its number in the paper.
    Story(usize),
    /// The list of everything in the paper.
    Contents,
}

/// A part of the page that answers a tap, in pixels from the top left.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Place {
    pub target: Target,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// A finished front page.
#[derive(Clone, Debug)]
pub struct Front {
    pub width: u32,
    pub height: u32,
    /// One grey byte a pixel, row by row.
    pub grey: Vec<u8>,
    pub places: Vec<Place>,
}

/// Which cut of the typeface.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Cut {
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

/// The typeface the page is set in, with the letters already drawn.
pub struct Type {
    faces: PageFontSession,
    /// A front page uses each letter a few dozen times. Drawing one takes
    /// longer than anything else done with it, so it is done once.
    letters: HashMap<(char, u32, Cut), Option<Rc<PageGlyph>>>,
    widths: HashMap<(char, u32, Cut), i32>,
}

impl Type {
    /// The book face the reader itself sets prose in, so the front page and
    /// the stories behind it are one paper.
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

    /// Whether `text` can be drawn. A paper in a script this face does not
    /// have gets the list for its front page instead of a page of gaps. One
    /// stray sign in a headline is left out rather than costing the page.
    #[must_use]
    pub fn can_set(&self, text: &str) -> bool {
        let letters = text.chars().filter(|letter| !letter.is_whitespace());
        let (mut all, mut gone) = (0_usize, 0_usize);
        for letter in letters {
            all += 1;
            gone += usize::from(!self.faces.has_glyph(near(letter), true, false));
        }
        gone * 12 <= all
    }

    fn width(&mut self, text: &str, size: u32, cut: Cut) -> i32 {
        let (bold, italic) = cut.styles();
        text.chars()
            .map(|letter| {
                let letter = near(letter);
                let faces = &self.faces;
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
        let letter = near(letter);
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

/// The letter printed for one the face does not have but nearly has: the 2 of
/// a chemical formula, and the comma under a Romanian s or t.
const fn near(letter: char) -> char {
    match letter {
        '\u{2080}' => '0',
        '\u{2081}' => '1',
        '\u{2082}' => '2',
        '\u{2083}' => '3',
        '\u{2084}' => '4',
        '\u{2085}' => '5',
        '\u{2086}' => '6',
        '\u{2087}' => '7',
        '\u{2088}' => '8',
        '\u{2089}' => '9',
        '\u{218}' => '\u{15e}',
        '\u{219}' => '\u{15f}',
        '\u{21a}' => '\u{162}',
        '\u{21b}' => '\u{163}',
        '\u{2bb}' => '\u{2018}',
        _ => letter,
    }
}

/// A size of type and the distance between its lines, both in pixels.
#[derive(Clone, Copy, Debug)]
struct Setting {
    size: u32,
    leading: i32,
    cut: Cut,
}

/// One line ready to be drawn.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Line {
    text: String,
    /// How far in it starts, for the first line of a paragraph.
    indent: i32,
}

/// Something with a headline on the front page.
struct Entry<'a> {
    kicker: String,
    title: &'a str,
    opening: &'a str,
    target: Target,
}

/// The sheet being printed on.
struct Sheet {
    width: i32,
    height: i32,
    grey: Vec<u8>,
    places: Vec<Place>,
}

impl Sheet {
    fn dot(&mut self, x: i32, y: i32, ink: u8) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return;
        }
        let at = usize::try_from(y * self.width + x).unwrap_or(usize::MAX);
        if let Some(paper) = self.grey.get_mut(at) {
            *paper = (*paper).min(255 - ink);
        }
    }

    fn rule(&mut self, x: i32, y: i32, width: i32, height: i32) {
        for row in y..y + height {
            for column in x..x + width {
                self.dot(column, row, 255);
            }
        }
    }

    fn write(&mut self, face: &mut Type, text: &str, x: i32, y: i32, setting: Setting) {
        let (natural, ascent) = face.line(setting.size, setting.cut);
        let baseline = y + (setting.leading - natural) / 2 + ascent;
        let mut pen = x;
        for letter in text.chars() {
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
            pen += face.width(letter.encode_utf8(&mut buffer), setting.size, setting.cut);
        }
    }

    /// Prints a photograph in greys the panel has.
    fn photograph(&mut self, picture: &Picture, x: i32, y: i32, width: i32, height: i32) {
        let (Ok(across), Ok(down)) = (u32::try_from(width), u32::try_from(height)) else {
            return;
        };
        let Ok(mut picture) = picture.cover(across, down) else {
            return;
        };
        picture.dither(kobo_image::PANEL_GREYS);
        let across = usize::try_from(picture.width()).unwrap_or(0);
        if across == 0 {
            return;
        }
        for (row, greys) in picture.grey().chunks(across).enumerate() {
            for (column, &grey) in greys.iter().enumerate() {
                self.dot(
                    x + i32::try_from(column).unwrap_or(0),
                    y + i32::try_from(row).unwrap_or(0),
                    255 - grey,
                );
            }
        }
    }

    fn place(&mut self, target: Target, x: i32, y: i32, width: i32, height: i32) {
        let edge = |at: i32, most: i32| u32::try_from(at.clamp(0, most)).unwrap_or(0);
        let (left, top) = (edge(x, self.width), edge(y, self.height));
        let (right, foot) = (edge(x + width, self.width), edge(y + height, self.height));
        if right > left && foot > top {
            self.places.push(Place {
                target,
                x: left,
                y: top,
                width: right - left,
                height: foot - top,
            });
        }
    }
}

/// Breaks text into lines no wider than `width`.
///
/// Lines are chosen over the whole paragraph rather than filled one at a
/// time. A narrow column set line by line has a ragged edge that catches the
/// eye; the same words with the slack shared out read as a column.
fn lines(face: &mut Type, text: &str, width: i32, setting: Setting, indent: i32) -> Vec<Line> {
    let mut set = Vec::new();
    for (number, paragraph) in text.split('\n').enumerate() {
        let indent = if number == 0 { 0 } else { indent };
        paragraph_lines(face, paragraph, width, setting, indent, &mut set);
    }
    set
}

fn paragraph_lines(
    face: &mut Type,
    text: &str,
    width: i32,
    setting: Setting,
    indent: i32,
    set: &mut Vec<Line>,
) {
    let space = face.width(" ", setting.size, setting.cut);
    let mut words: Vec<(String, i32)> = Vec::new();
    for word in text.split_whitespace() {
        let measured = face.width(word, setting.size, setting.cut);
        if measured <= width - indent {
            words.push((word.to_owned(), measured));
            continue;
        }
        // An address or a run of letters wider than the column is broken
        // where it has to be.
        let mut part = String::new();
        for letter in word.chars() {
            part.push(letter);
            if face.width(&part, setting.size, setting.cut) > width - indent {
                part.pop();
                let measured = face.width(&part, setting.size, setting.cut);
                words.push((std::mem::take(&mut part), measured));
                part.push(letter);
            }
        }
        let measured = face.width(&part, setting.size, setting.cut);
        words.push((part, measured));
    }
    let count = words.len();
    // The least slack from each word to the end, and where its line stops.
    let mut cost = vec![i64::MAX; count + 1];
    let mut stop = vec![count; count + 1];
    cost[count] = 0;
    for first in (0..count).rev() {
        let room = if first == 0 { width - indent } else { width };
        let mut used = -space;
        for last in first..count {
            used += words[last].1 + space;
            if used > room && last > first {
                break;
            }
            let slack = i64::from((room - used).max(0));
            // The last line of a paragraph may end anywhere. The last line of
            // a headline is as much a part of its shape as the first, and one
            // word left by itself there looks like a mistake.
            let free = last + 1 == count && setting.cut != Cut::Heading;
            let here = if free { 0 } else { slack * slack };
            let total = here.saturating_add(cost[last + 1]);
            if total < cost[first] {
                cost[first] = total;
                stop[first] = last + 1;
            }
        }
    }
    let mut at = 0;
    while at < count {
        let next = stop[at].max(at + 1);
        let text = words[at..next]
            .iter()
            .map(|(word, _)| word.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        set.push(Line {
            text,
            indent: if at == 0 { indent } else { 0 },
        });
        at = next;
    }
}

/// The first `most` lines, with the last one marked when there was more.
fn first_lines(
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
        loop {
            let marked = format!(
                "{}\u{2026}",
                line.text.trim_end_matches([',', '.', ';', ':', ' '])
            );
            if face.width(&marked, setting.size, setting.cut) + line.indent <= width {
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

/// Every measure the page is built from.
struct Measures {
    margin: i32,
    gutter: i32,
    column: i32,
    /// The heavy rule, the light one, and the room beside them.
    heavy: i32,
    light: i32,
    gap: i32,
    body: Setting,
    kicker: Setting,
    small: Setting,
    second: Setting,
    index: Setting,
    index_count: Setting,
    foot_row: i32,
}

fn pixels(length: i32) -> u32 {
    u32::try_from(length.clamp(8, 250)).unwrap_or(8)
}

impl Measures {
    fn of(metrics: &DisplayMetrics) -> Self {
        let percent = metrics.text_scale.percent();
        // Headlines grow half as fast as the text. At the largest size a
        // headline that grew in step would be the whole page.
        let head_percent = (100 + percent) / 2;
        let mm = |tenths: i32| metrics.tenth_mm(tenths).max(1);
        let sized = |tenths: i32, percent: i32| metrics.tenth_mm(tenths) * percent / 100;
        let setting = |tenths: i32, percent: i32, leading: i32, cut: Cut| {
            let size = sized(tenths, percent);
            Setting {
                size: pixels(size),
                leading: size * leading / 100,
                cut,
            }
        };
        let margin = metrics.screen_margin().max(mm(30));
        let gutter = mm(32);
        let small = setting(23, percent, 130, Cut::Text);
        let index = setting(26, percent, 130, Cut::Heading);
        Self {
            margin,
            gutter,
            column: (metrics.width - 2 * margin - gutter) / 2,
            heavy: mm(3),
            light: mm(1),
            gap: mm(12),
            body: setting(27, percent, 132, Cut::Text),
            kicker: setting(25, percent, 130, Cut::Italic),
            small,
            second: setting(35, head_percent, 116, Cut::Heading),
            index_count: Setting {
                cut: Cut::Text,
                ..index
            },
            foot_row: mm(80).max(index.leading + mm(10)),
            index,
        }
    }
}

/// Composes the front page for a panel.
#[must_use]
pub fn compose(
    face: &mut Type,
    paper: &Paper,
    photo: Option<&Picture>,
    metrics: &DisplayMetrics,
) -> Front {
    let width = metrics.width.max(1);
    let height = metrics.height.max(1);
    let area = usize::try_from(width).unwrap_or(1) * usize::try_from(height).unwrap_or(1);
    let mut sheet = Sheet {
        width,
        height,
        grey: vec![255; area],
        places: Vec::new(),
    };
    let measures = Measures::of(metrics);
    let entries = entries(paper);
    let top = nameplate(face, &mut sheet, paper, &measures, metrics);
    let foot = index(face, &mut sheet, paper, &measures);
    let Some(lead) = entries.first() else {
        return sheet.finish();
    };
    // The two stories below the lead get a quarter of the sheet, and only
    // when that leaves the lead the larger half of what is left.
    let below = height * 27 / 100;
    let seconds = if entries.len() > 2 && foot - top > below * 2 {
        &entries[1..3]
    } else {
        &[]
    };
    let lead_foot = if seconds.is_empty() {
        foot - measures.gap
    } else {
        foot - below
    };
    print_lead(
        face,
        &mut sheet,
        lead,
        photo.map(|picture| (picture, paper.stories.first())),
        (top, lead_foot - measures.gap),
        &measures,
        metrics,
    );
    if !seconds.is_empty() {
        let line = width - 2 * measures.margin;
        sheet.rule(measures.margin, lead_foot, line, measures.light);
        let head = lead_foot + measures.light + measures.gap;
        for (number, entry) in seconds.iter().enumerate() {
            let x = measures.margin
                + i32::try_from(number).unwrap_or(0) * (measures.column + measures.gutter);
            print_second(
                face,
                &mut sheet,
                entry,
                x,
                (head, foot - measures.gap),
                &measures,
            );
        }
        sheet.rule(
            measures.margin + measures.column + measures.gutter / 2,
            head,
            measures.light,
            foot - measures.gap - head,
        );
    }
    sheet.finish()
}

impl Sheet {
    fn finish(self) -> Front {
        Front {
            width: u32::try_from(self.width).unwrap_or(1),
            height: u32::try_from(self.height).unwrap_or(1),
            grey: self.grey,
            places: self.places,
        }
    }
}

/// The lead and what stands under it: one story from each of two other
/// sections before a second from any section the page already has.
fn entries(paper: &Paper) -> Vec<Entry<'_>> {
    let mut order: Vec<usize> = Vec::new();
    for (_, first, _) in paper.sections() {
        order.push(first);
    }
    for number in 0..paper.stories.len() {
        if !order.contains(&number) {
            order.push(number);
        }
    }
    let mut entries: Vec<Entry<'_>> = order
        .into_iter()
        .take(3)
        .filter_map(|number| {
            let story = paper.stories.get(number)?;
            Some(Entry {
                kicker: format!("{}, {}", story.section, story.source),
                title: &story.title,
                opening: &story.opening,
                target: Target::Story(number),
            })
        })
        .collect();
    // A morning on which every feed sent only a few lines still has a front.
    for short in paper
        .shorts
        .iter()
        .take(3_usize.saturating_sub(entries.len()))
    {
        entries.push(Entry {
            kicker: format!("{IN_BRIEF}, {}", short.source),
            title: &short.title,
            opening: &short.text,
            target: Target::Story(paper.stories.len()),
        });
    }
    entries
}

/// The paper's name, its date and its size. Returns where the news begins.
fn nameplate(
    face: &mut Type,
    sheet: &mut Sheet,
    paper: &Paper,
    measures: &Measures,
    metrics: &DisplayMetrics,
) -> i32 {
    let line = sheet.width - 2 * measures.margin;
    let mut size = pixels(metrics.tenth_mm(92));
    while size > 20 && face.width(NAME, size, Cut::Heading) > line * 82 / 100 {
        size -= 2;
    }
    let name = Setting {
        size,
        // Room for the tails of the letters above the rule.
        leading: i32::try_from(size).unwrap_or(0) * 130 / 100,
        cut: Cut::Heading,
    };
    let y = metrics.tenth_mm(16);
    let across = face.width(NAME, size, Cut::Heading);
    sheet.write(face, NAME, (sheet.width - across) / 2, y, name);
    let rule = y + name.leading + metrics.tenth_mm(8);
    sheet.rule(measures.margin, rule, line, measures.heavy);
    let words = rule + measures.heavy + metrics.tenth_mm(5);
    let small = measures.small;
    let date = dateline(paper.date);
    let size = crate::paper::size(paper.count(), paper.minutes());
    let across = face.width(&size, small.size, small.cut);
    let dated = face.width(&date, small.size, small.cut);
    sheet.write(face, &date, measures.margin, words, small);
    // At the largest text size the two would run into each other. The date is
    // what a paper cannot go without.
    if dated + across + measures.gutter <= line {
        sheet.write(
            face,
            &size,
            sheet.width - measures.margin - across,
            words,
            small,
        );
    }
    let below = words + small.leading + metrics.tenth_mm(5);
    sheet.rule(measures.margin, below, line, measures.light);
    below + measures.light + measures.gap
}

/// What else is inside, across the foot of the page. Returns its top.
fn index(face: &mut Type, sheet: &mut Sheet, paper: &Paper, measures: &Measures) -> i32 {
    let mut cells: Vec<(String, String, Target)> = paper
        .sections()
        .into_iter()
        .map(|(name, first, count)| {
            (
                name.to_owned(),
                counted(count, "story", "stories"),
                Target::Story(first),
            )
        })
        .collect();
    if !paper.shorts.is_empty() {
        cells.push((
            IN_BRIEF.to_owned(),
            counted(
                u32::try_from(paper.shorts.len()).unwrap_or(u32::MAX),
                "item",
                "items",
            ),
            Target::Story(paper.stories.len()),
        ));
    }
    // The section the lead is in needs no pointing to when there are more
    // than fit.
    if cells.len() > 3 {
        cells.remove(0);
    }
    cells.truncate(3);
    cells.push((
        "Contents".to_owned(),
        counted(paper.count(), "story", "stories"),
        Target::Contents,
    ));
    let rows = i32::try_from(cells.len().div_ceil(2)).unwrap_or(1);
    // A tap below the margin is not on the page as far as the reader knows, and
    // a row that ran into it could not be tapped at all.
    let top = sheet.height - measures.margin - rows * measures.foot_row;
    let line = sheet.width - 2 * measures.margin;
    sheet.rule(measures.margin, top - measures.heavy, line, measures.heavy);
    for (number, (name, count, target)) in cells.into_iter().enumerate() {
        let number = i32::try_from(number).unwrap_or(0);
        let x = measures.margin + number % 2 * (measures.column + measures.gutter);
        let y = top + number / 2 * measures.foot_row;
        let words = y + (measures.foot_row - measures.index.leading) / 2;
        sheet.write(face, &name, x, words, measures.index);
        let across = face.width(&count, measures.index_count.size, measures.index_count.cut);
        let named = face.width(&name, measures.index.size, measures.index.cut);
        if named + across + measures.gap <= measures.column {
            sheet.write(
                face,
                &count,
                x + measures.column - across,
                words,
                measures.index_count,
            );
        }
        if number / 2 + 1 < rows {
            sheet.rule(x, y + measures.foot_row, measures.column, measures.light);
        }
        // Half the gutter belongs to each side, so there is no dead strip
        // down the middle of the foot.
        sheet.place(
            target,
            x - measures.gutter / 2,
            y,
            measures.column + measures.gutter,
            measures.foot_row,
        );
    }
    top - measures.heavy
}

/// One line of small italic saying where a story is from.
fn print_kicker(
    face: &mut Type,
    sheet: &mut Sheet,
    text: &str,
    (x, y): (i32, i32),
    width: i32,
    setting: Setting,
) -> i32 {
    let set = lines(face, text, width, setting, 0);
    for line in first_lines(face, set, 1, width, setting) {
        sheet.write(face, &line.text, x, y, setting);
    }
    y + setting.leading
}

fn print_lead(
    face: &mut Type,
    sheet: &mut Sheet,
    entry: &Entry<'_>,
    photo: Option<(&Picture, Option<&crate::paper::Story>)>,
    (top, foot): (i32, i32),
    measures: &Measures,
    metrics: &DisplayMetrics,
) {
    let width = sheet.width - 2 * measures.margin;
    let left = measures.margin;
    let mut y = print_kicker(
        face,
        sheet,
        &entry.kicker,
        (left, top),
        width,
        measures.kicker,
    );
    let (set, setting) = headline(face, entry.title, width, foot - top, metrics);
    for line in first_lines(face, set, 4, width, setting) {
        sheet.write(face, &line.text, left, y, setting);
        y += setting.leading;
    }
    // Twice the usual gap, or the tails of the last line touch the photograph.
    y += measures.gap * 2;
    let room = foot - y;
    let right = left + measures.column + measures.gutter;
    let mut under = y;
    if let Some((picture, story)) = photo.filter(|_| room > measures.column / 2) {
        let caption = story.map_or("", |story| story.caption.as_str());
        let caption = lines(face, caption, measures.column, measures.small, 0);
        let caption = first_lines(face, caption, 2, measures.column, measures.small);
        let said = i32::try_from(caption.len()).unwrap_or(0) * measures.small.leading;
        let said = if said > 0 { said + measures.gap / 2 } else { 0 };
        let height = photo_height(picture, measures, room - said);
        sheet.photograph(picture, left, y, measures.column, height);
        let mut words = y + height + measures.gap / 2;
        for line in caption {
            sheet.write(face, &line.text, left, words, measures.small);
            words += measures.small.leading;
        }
        under = y + height + said + measures.gap / 2;
    }
    let body = measures.body;
    let fits = |from: i32| usize::try_from((foot - from).max(0) / body.leading.max(1)).unwrap_or(0);
    let (first, second) = (fits(under), fits(y));
    // Two or three lines stranded under a photograph read as a second
    // caption, so the story starts beside it instead.
    let first = if under > y && first < 4 { 0 } else { first };
    let indent = i32::try_from(body.size).unwrap_or(0);
    let set = lines(face, entry.opening, measures.column, body, indent);
    let set = first_lines(face, set, first + second, measures.column, body);
    for (number, line) in set.iter().enumerate() {
        let (x, from, row) = if number < first {
            (left, under, number)
        } else {
            (right, y, number - first)
        };
        let at = from + i32::try_from(row).unwrap_or(0) * body.leading;
        sheet.write(face, &line.text, x + line.indent, at, body);
    }
    if second > 0 {
        sheet.rule(
            left + measures.column + measures.gutter / 2,
            y,
            measures.light,
            foot - y,
        );
    }
    sheet.place(entry.target, 0, top, sheet.width, foot - top);
}

/// The lead's headline, at the size it is best set in: the largest that takes
/// two lines, or failing that the largest that takes three and leaves room for
/// the story. A long one is set smaller rather than cut, since the headline is
/// the story's name.
fn headline(
    face: &mut Type,
    title: &str,
    width: i32,
    room: i32,
    metrics: &DisplayMetrics,
) -> (Vec<Line>, Setting) {
    const SIZES: [(i32, usize); 8] = [
        (70, 2),
        (64, 2),
        (58, 2),
        (62, 3),
        (54, 3),
        (47, 3),
        (41, 3),
        (36, 4),
    ];
    let percent = (100 + metrics.text_scale.percent()) / 2;
    let mut last = None;
    for (tenths, most) in SIZES {
        let size = metrics.tenth_mm(tenths) * percent / 100;
        let setting = Setting {
            size: pixels(size),
            leading: size * 108 / 100,
            cut: Cut::Heading,
        };
        let set = lines(face, title, width, setting, 0);
        let tall = i32::try_from(set.len()).unwrap_or(i32::MAX);
        let fits = set.len() <= most && tall.saturating_mul(setting.leading) <= room * 2 / 5;
        last = Some((set, setting));
        if fits {
            break;
        }
    }
    last.unwrap_or((
        Vec::new(),
        Setting {
            size: 8,
            leading: 8,
            cut: Cut::Heading,
        },
    ))
}

/// How tall the photograph is printed: its own shape within reason, or down
/// to the foot when what is left under it is too little for text.
fn photo_height(picture: &Picture, measures: &Measures, room: i32) -> i32 {
    let across = i64::from(picture.width().max(1));
    let natural = i64::from(measures.column) * i64::from(picture.height()) / across;
    let natural = i32::try_from(natural).unwrap_or(measures.column);
    let natural = natural
        .clamp(measures.column * 55 / 100, measures.column * 110 / 100)
        .min(room);
    let left_over = room - natural;
    if left_over < measures.body.leading * 5 && room <= measures.column * 135 / 100 {
        room
    } else {
        natural
    }
}

fn print_second(
    face: &mut Type,
    sheet: &mut Sheet,
    entry: &Entry<'_>,
    x: i32,
    (top, foot): (i32, i32),
    measures: &Measures,
) {
    let width = measures.column;
    let mut y = print_kicker(face, sheet, &entry.kicker, (x, top), width, measures.kicker);
    let set = lines(face, entry.title, width, measures.second, 0);
    for line in first_lines(face, set, 4, width, measures.second) {
        if y + measures.second.leading > foot {
            break;
        }
        sheet.write(face, &line.text, x, y, measures.second);
        y += measures.second.leading;
    }
    y += measures.gap / 2;
    let body = measures.body;
    let most = usize::try_from((foot - y).max(0) / body.leading.max(1)).unwrap_or(0);
    if most > 0 {
        let indent = i32::try_from(body.size).unwrap_or(0);
        let set = lines(face, entry.opening, width, body, indent);
        for line in first_lines(face, set, most, width, body) {
            sheet.write(face, &line.text, x + line.indent, y, body);
            y += body.leading;
        }
    }
    sheet.place(
        entry.target,
        x - measures.gutter / 2,
        top,
        width + measures.gutter,
        foot - top,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paper::tests::paper;
    use kobo_sdk::{TextScale, CLARA_BW_METRICS};

    fn face() -> Type {
        Type::new().expect("the compiled-in book face")
    }

    fn body() -> Setting {
        Setting {
            size: 32,
            leading: 42,
            cut: Cut::Text,
        }
    }

    #[test]
    fn no_line_of_a_column_is_wider_than_the_column() {
        let mut face = face();
        let paper = paper();
        for width in [180, 320, 470] {
            let text = format!(
                "{}\nhttps://example.org/{}",
                paper.stories[0].opening,
                "x".repeat(90)
            );
            for line in lines(&mut face, &text, width, body(), 30) {
                let across = face.width(&line.text, 32, Cut::Text) + line.indent;
                assert!(across <= width, "{across} in {width}: {}", line.text);
            }
        }
    }

    #[test]
    fn breaking_a_paragraph_loses_no_words() {
        let mut face = face();
        let text = &paper().stories[1].opening;
        let set = lines(&mut face, text, 400, body(), 0);
        let joined = set
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(&joined, text);
        assert!(lines(&mut face, "", 400, body(), 0).is_empty());
    }

    #[test]
    fn text_that_does_not_fit_ends_with_a_mark_that_does() {
        let mut face = face();
        let set = lines(&mut face, &paper().stories[1].opening, 400, body(), 0);
        let cut = first_lines(&mut face, set.clone(), 2, 400, body());
        assert_eq!(cut.len(), 2);
        assert!(cut[1].text.ends_with('\u{2026}'));
        assert!(face.width(&cut[1].text, 32, Cut::Text) <= 400);
        assert_eq!(first_lines(&mut face, set.clone(), 500, 400, body()), set);
    }

    #[test]
    fn every_panel_gets_a_whole_page_with_places_that_can_be_tapped() {
        let mut face = face();
        let paper = paper();
        let photo = Picture::from_grey(300, 200, vec![90; 60_000]).expect("a picture");
        for (width, height, scale) in [
            (1072, 1448, TextScale::Default),
            (1072, 1448, TextScale::Largest),
            (1264, 1680, TextScale::Default),
            (758, 1024, TextScale::Smallest),
            (1448, 1072, TextScale::Default),
        ] {
            let metrics = DisplayMetrics {
                width,
                height,
                text_scale: scale,
                ..CLARA_BW_METRICS
            };
            for photo in [None, Some(&photo)] {
                let front = compose(&mut face, &paper, photo, &metrics);
                assert_eq!(
                    front.grey.len() as u64,
                    u64::from(front.width) * u64::from(front.height)
                );
                assert!(front
                    .places
                    .iter()
                    .any(|place| place.target == Target::Story(0)));
                assert!(front
                    .places
                    .iter()
                    .any(|place| place.target == Target::Contents));
                let least = u32::try_from(metrics.touch_target_minimum()).unwrap();
                for (at, place) in front.places.iter().enumerate() {
                    assert!(place.width >= least && place.height >= least, "{place:?}");
                    assert!(place.x + place.width <= front.width);
                    assert!(place.y + place.height <= front.height);
                    for other in &front.places[at + 1..] {
                        let apart = place.x + place.width <= other.x
                            || other.x + other.width <= place.x
                            || place.y + place.height <= other.y
                            || other.y + other.height <= place.y;
                        assert!(apart, "{place:?} and {other:?} overlap");
                    }
                }
                // The margins are paper: nothing is drawn off the edge.
                let foot = front.grey.len() - front.width as usize;
                assert!(front.grey[foot..].iter().all(|&grey| grey == 255));
            }
        }
    }

    #[test]
    fn a_morning_of_short_items_or_one_story_still_has_a_front_page() {
        let mut face = face();
        let mut one = paper();
        one.stories.truncate(1);
        one.shorts.clear();
        let front = compose(&mut face, &one, None, &CLARA_BW_METRICS);
        assert_eq!(
            front.places.len(),
            3,
            "the section, the contents and the lead"
        );
        let mut brief = paper();
        brief.stories.clear();
        let front = compose(&mut face, &brief, None, &CLARA_BW_METRICS);
        assert!(front
            .places
            .iter()
            .any(|place| place.target == Target::Story(0)));
    }

    #[test]
    fn a_script_the_face_does_not_have_is_known_before_the_page_is_set() {
        let face = face();
        assert!(face.can_set("Swing bridge \u{201c}open\u{201d} at \u{e9}t\u{e9}"));
        assert!(!face.can_set("\u{4eca}\u{65e5}"));
        assert!(face.can_set("Less CO\u{2082} from the kilns"));
        assert!(face.can_set("A headline with one star \u{1f31f} in it"));
    }
}
