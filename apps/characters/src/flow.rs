//! What is on a printed page, in order, and where one page ends and the next
//! begins.
//!
//! A page is a run of pieces, each with a height. Nothing is drawn until it is
//! known which pieces are on the page, so the first page of a list and the
//! last one are set the same way.

use crate::sheet::{
    broken, first_lines, opening_height, Cut, Entry, Line, Measures, Setting, Sheet, Type,
};
use std::ops::Range;

/// A name with a few words about it, two to a line of the page.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Card {
    pub action: String,
    pub name: String,
    pub said: String,
}

/// How often somebody is named, chapter by chapter, as far as has been read.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Strip {
    pub counts: Vec<u16>,
    /// The chapters that begin a part of the book, counted from nought.
    pub parts: Vec<usize>,
    pub first: String,
    pub last: String,
}

struct Cell {
    action: String,
    name: Vec<Line>,
    said: Vec<Line>,
}

enum Ink {
    Nothing,
    Heading(String, String),
    Rule(i32),
    Text {
        line: Line,
        setting: Setting,
        centred: bool,
    },
    Opening(String, Setting),
    Cards(Vec<Cell>, Setting),
    Index(Vec<Entry>),
    Strip(Strip),
}

struct Piece {
    height: i32,
    /// A heading does not stand at the foot of a page without what it heads.
    holds: bool,
    action: Option<String>,
    ink: Ink,
}

/// The pieces of a page, or of as many as they take.
pub struct Flow<'a> {
    face: &'a mut Type,
    measures: &'a Measures,
    pieces: Vec<Piece>,
    /// The tallest thing that a page has room for.
    tallest: i32,
}

impl<'a> Flow<'a> {
    pub fn new(face: &'a mut Type, measures: &'a Measures) -> Self {
        Self {
            face,
            measures,
            pieces: Vec::new(),
            tallest: i32::MAX,
        }
    }

    pub const fn no_taller_than(mut self, tallest: i32) -> Self {
        self.tallest = tallest;
        self
    }

    pub fn measures(&self) -> &Measures {
        self.measures
    }

    pub fn face(&mut self) -> &mut Type {
        self.face
    }

    fn put(&mut self, height: i32, holds: bool, ink: Ink) {
        self.pieces.push(Piece {
            height,
            holds,
            action: None,
            ink,
        });
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.pieces.len()
    }

    pub fn gap(&mut self, tenths: i32) {
        self.put(self.measures.mm(tenths), false, Ink::Nothing);
    }

    /// The name of what follows, in italics over a thin rule.
    pub fn heading(&mut self, words: &str) {
        self.heading_with(words, "");
    }

    /// The same with something small at the far end.
    pub fn heading_with(&mut self, words: &str, end: &str) {
        let ink = Ink::Heading(words.to_owned(), end.to_owned());
        self.put(self.measures.kicker.leading, true, ink);
        self.put(self.measures.mm(6), true, Ink::Nothing);
        self.put(self.measures.light, true, Ink::Rule(self.measures.light));
        self.put(self.measures.mm(14), true, Ink::Nothing);
    }

    /// Lines set one under another, all of them answering one tap.
    pub fn lines(&mut self, set: Vec<Line>, setting: Setting, centred: bool, action: Option<&str>) {
        let last = set.len();
        for (number, line) in set.into_iter().enumerate() {
            self.pieces.push(Piece {
                height: setting.leading,
                // The first line of a paragraph takes the second with it.
                holds: number == 0 && last > 1,
                action: action.map(str::to_owned),
                ink: Ink::Text {
                    line,
                    setting,
                    centred,
                },
            });
        }
    }

    /// The last thing put down stays on the page with the next.
    pub fn hold(&mut self) {
        if let Some(piece) = self.pieces.last_mut() {
            piece.holds = true;
        }
    }

    pub fn text(&mut self, words: &str, setting: Setting) {
        let set = broken(self.face, words, self.measures.line, setting);
        self.lines(set, setting, false, None);
    }

    /// The first `most` lines of something.
    pub fn some_text(&mut self, words: &str, setting: Setting, most: usize, action: &str) {
        let width = self.measures.line;
        let set = broken(self.face, words, width, setting);
        let set = first_lines(self.face, set, most, width, setting);
        self.lines(set, setting, false, Some(action));
    }

    /// A passage that opens with a large letter, or without it when it has to
    /// be cut over two pages.
    pub fn opening(&mut self, words: &str, setting: Setting) {
        let height = opening_height(self.face, words, setting, self.measures);
        if height > self.tallest {
            self.text(words, setting);
        } else {
            self.put(height, false, Ink::Opening(words.to_owned(), setting));
        }
    }

    pub fn strip(&mut self, strip: Strip) {
        let height = self.measures.mm(150) + self.measures.small.leading;
        self.put(height, false, Ink::Strip(strip));
    }

    /// Cards two to a row, as tall as the taller of the two. `lines` is the
    /// most a name and the words under it may take.
    pub fn cards(&mut self, cards: Vec<Card>, (names, words): (usize, usize)) {
        let (name, said) = (self.measures.entry, self.measures.entry_note);
        let width = self.measures.column;
        let mut cards = cards.into_iter().peekable();
        while cards.peek().is_some() {
            let mut cells = Vec::with_capacity(2);
            let mut tall = 0;
            for card in cards.by_ref().take(2) {
                let mut cut = |text: &str, most: usize, setting: Setting| {
                    let set = broken(self.face, text, width, setting);
                    first_lines(self.face, set, most, width, setting)
                };
                let cell = Cell {
                    name: cut(&card.name, names, name),
                    said: cut(&card.said, words, said),
                    action: card.action,
                };
                let count = |set: &[Line]| i32::try_from(set.len()).unwrap_or(0);
                tall =
                    tall.max(count(&cell.name) * name.leading + count(&cell.said) * said.leading);
                cells.push(cell);
            }
            let height = tall + self.measures.mm(26);
            self.put(height, false, Ink::Cards(cells, said));
        }
    }

    /// Short lines in two columns, read down one and then down the other.
    pub fn index(&mut self, entries: Vec<Entry>) {
        let height = self.row();
        let mut entries = entries.into_iter().peekable();
        while entries.peek().is_some() {
            let two = entries.by_ref().take(2).collect();
            self.put(height, false, Ink::Index(two));
        }
    }

    /// How tall a line of an index is, which is tapped.
    fn row(&self) -> i32 {
        self.measures
            .mm(66)
            .max(self.measures.entry.leading + self.measures.mm(20))
    }

    /// Shares the pieces out over pages, `first` pixels on the first and
    /// `rest` on the others. Gaps do not begin a page.
    pub fn pages(&self, first: i32, rest: i32) -> Vec<Range<usize>> {
        let mut pages = Vec::new();
        let (mut from, mut used, mut room) = (0, 0, first);
        let mut at = 0;
        while at < self.pieces.len() {
            let piece = &self.pieces[at];
            if at == from && matches!(piece.ink, Ink::Nothing) && !pages.is_empty() {
                from += 1;
                at += 1;
                continue;
            }
            let over = match piece.ink {
                // What is empty can hang over the edge.
                Ink::Nothing => false,
                _ => used + piece.height > room,
            };
            let only_a_heading = at > from && self.pieces[from..at].iter().all(|piece| piece.holds);
            if over && pages.is_empty() && first < rest && (at == from || only_a_heading) {
                // A tall head has left no room, and the next page has more.
                pages.push(0..0);
                (from, at, used, room) = (0, 0, 0, rest);
                continue;
            }
            if over && at > from {
                let mut end = at;
                while end > from + 1 && self.pieces[end - 1].holds {
                    end -= 1;
                }
                // A run that holds together and is a page by itself is cut.
                if end == from + 1 && self.pieces[from].holds {
                    end = at;
                }
                pages.push(from..end);
                (from, at, used, room) = (end, end, 0, rest);
                continue;
            }
            used += piece.height;
            at += 1;
        }
        if from < self.pieces.len() || pages.is_empty() {
            pages.push(from..self.pieces.len());
        }
        pages
    }

    /// Draws a run of pieces from `y` down. Returns where they end.
    pub fn draw(&mut self, sheet: &mut Sheet, range: Range<usize>, y: i32) -> i32 {
        let mut y = y;
        let mut at = range.start;
        // Lines that answer one tap are one place to tap.
        let mut tapped: Option<(String, i32)> = None;
        let (margin, line) = (self.measures.margin, self.measures.line);
        while at < range.end {
            let action = self.pieces[at].action.clone();
            if tapped.as_ref().map(|(action, _)| action) != action.as_ref() {
                if let Some((action, top)) = tapped.take() {
                    sheet.place(action, margin, top, line, y - top);
                }
                tapped = action.map(|action| (action, y));
            }
            if matches!(self.pieces[at].ink, Ink::Index(_)) {
                let run = self.pieces[at..range.end]
                    .iter()
                    .take_while(|piece| matches!(piece.ink, Ink::Index(_)))
                    .count();
                y = self.draw_index(sheet, at..at + run, y);
                at += run;
                continue;
            }
            self.draw_piece(sheet, at, y);
            y += self.pieces[at].height;
            at += 1;
        }
        if let Some((action, top)) = tapped {
            sheet.place(action, margin, top, line, y - top);
        }
        y
    }

    fn draw_piece(&mut self, sheet: &mut Sheet, at: usize, y: i32) {
        let measures = self.measures;
        let margin = measures.margin;
        match &self.pieces[at].ink {
            Ink::Nothing | Ink::Index(_) => {}
            Ink::Heading(words, end) => {
                let (kicker, small) = (measures.kicker, measures.small);
                sheet.write(self.face, words, margin, y, kicker);
                let across = self.face.width(end, small);
                let room = measures.line - self.face.width(words, kicker) - measures.gutter;
                if across > 0 && across <= room {
                    let down = (kicker.leading - small.leading) / 2;
                    let x = margin + measures.line - across;
                    sheet.write(self.face, end, x, y + down, small);
                }
            }
            Ink::Rule(weight) => sheet.rule(margin, y, measures.line, *weight),
            Ink::Text {
                line,
                setting,
                centred,
            } => {
                if *centred {
                    sheet.centred(self.face, &line.text, y, *setting);
                } else {
                    let set = std::slice::from_ref(line);
                    // Only prose is stretched to the edge.
                    let mut line = set.to_vec();
                    line[0].ends |= setting.cut != Cut::Text;
                    sheet.set_lines(self.face, &line, (margin, y), measures.line, *setting);
                }
            }
            Ink::Opening(words, setting) => {
                sheet.opening(self.face, words, y, *setting, measures);
            }
            Ink::Cards(cells, said) => {
                for (number, cell) in cells.iter().enumerate() {
                    let across = i32::from(number > 0) * (measures.column + measures.gutter);
                    let x = margin + across;
                    let foot = sheet.set_ragged(self.face, &cell.name, (x, y), measures.entry);
                    sheet.set_ragged(self.face, &cell.said, (x, foot), *said);
                    let reach = measures.gutter / 2;
                    let height = self.pieces[at].height;
                    let width = measures.column + 2 * reach;
                    let top = y - measures.mm(10);
                    sheet.place(cell.action.clone(), x - reach, top, width, height);
                }
            }
            Ink::Strip(strip) => draw_strip(sheet, self.face, strip, y, measures),
        }
    }

    fn draw_index(&mut self, sheet: &mut Sheet, range: Range<usize>, y: i32) -> i32 {
        let height = self.row();
        let entries: Vec<Entry> = self.pieces[range]
            .iter()
            .flat_map(|piece| match &piece.ink {
                Ink::Index(two) => two.clone(),
                _ => Vec::new(),
            })
            .collect();
        let rows = entries.len().div_ceil(2);
        for (number, entry) in entries.iter().enumerate() {
            let column = i32::from(number >= rows);
            let row = i32::try_from(number % rows.max(1)).unwrap_or(0);
            let x = self.measures.margin + column * (self.measures.column + self.measures.gutter);
            let top = y + row * height;
            if row > 0 {
                sheet.rule(x, top, self.measures.column, self.measures.light);
            }
            let size = (self.measures.column, height);
            sheet.index_line(self.face, entry, (x, top), size, self.measures);
        }
        y + i32::try_from(rows).unwrap_or(0) * height
    }
}

/// A bar for each chapter, over a line with the first and the last of them
/// under it. The strip ends where the owner is, so its length says nothing
/// about what is left.
fn draw_strip(sheet: &mut Sheet, face: &mut Type, strip: &Strip, y: i32, measures: &Measures) {
    let count = i32::try_from(strip.counts.len()).unwrap_or(1).max(1);
    let most = i32::from(strip.counts.iter().copied().max().unwrap_or(1).max(1));
    let tall = measures.mm(112);
    let base = y + tall;
    // A few chapters are not spread over the whole page, or each would be a
    // block instead of a bar.
    let pitch = (measures.line * 16 / count).min(measures.mm(70) * 16);
    let left = |chapter: i32| measures.margin + pitch * chapter / 16;
    let gap = (pitch / 16 / 4).clamp(i32::from(pitch >= 48), measures.mm(16));
    for (chapter, &named) in (0..).zip(&strip.counts) {
        if named == 0 {
            continue;
        }
        let height = (i32::from(named) * tall / most).max(measures.mm(8));
        let (from, to) = (left(chapter), left(chapter + 1));
        let width = (to - from - gap).max(1);
        sheet.rule(from, base - height, width, height);
    }
    let end = left(count);
    sheet.rule(
        measures.margin,
        base,
        end - measures.margin,
        measures.light.max(2),
    );
    for &part in &strip.parts {
        let x = left(i32::try_from(part).unwrap_or(0));
        sheet.rule(x, base, measures.light.max(2), measures.mm(16));
    }
    let words = base + measures.mm(18);
    sheet.write(face, &strip.first, measures.margin, words, measures.small);
    let across = face.width(&strip.last, measures.small);
    let first = measures.margin + face.width(&strip.first, measures.small) + measures.gap;
    if count > 1 && (end - across) > first {
        sheet.write(face, &strip.last, end - across, words, measures.small);
    } else if count > 1 {
        // Too few bars for both labels to stand under them.
        let x = first.max(end + measures.gap);
        sheet.write(face, &strip.last, x, words, measures.small);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::CLARA_BW_METRICS;

    fn entries(count: usize) -> Vec<Entry> {
        (0..count)
            .map(|number| Entry::new(format!("a-{number}"), format!("Name {number}"), ""))
            .collect()
    }

    #[test]
    fn every_piece_is_on_one_page_and_a_heading_is_never_the_last_on_its_page() {
        let mut face = Type::new().expect("fonts");
        let measures = Measures::of(&CLARA_BW_METRICS);
        let mut flow = Flow::new(&mut face, &measures);
        for group in 0..6 {
            flow.gap(40);
            flow.heading(&format!("Group {group}"));
            flow.index(entries(17));
        }
        for room in [400, 700, 1300] {
            let pages = flow.pages(room, room);
            let mut next = 0;
            for page in &pages {
                assert!(flow.pieces[next..page.start]
                    .iter()
                    .all(|piece| matches!(piece.ink, Ink::Nothing)));
                assert!(!flow.pieces[page.end - 1].holds, "{room}: {page:?}");
                next = page.end;
            }
            assert_eq!(next, flow.len());
        }
    }

    #[test]
    fn a_page_smaller_than_anything_on_it_still_ends() {
        let mut face = Type::new().expect("fonts");
        let measures = Measures::of(&CLARA_BW_METRICS);
        let mut flow = Flow::new(&mut face, &measures);
        flow.heading("A heading");
        flow.index(entries(9));
        let pages = flow.pages(1, 1);
        assert_eq!(pages.last().map(|page| page.end), Some(flow.len()));
    }

    #[test]
    fn an_index_is_read_down_one_column_and_then_down_the_other() {
        let mut face = Type::new().expect("fonts");
        let measures = Measures::of(&CLARA_BW_METRICS);
        let mut sheet = Sheet::new((CLARA_BW_METRICS.width, CLARA_BW_METRICS.height));
        let mut flow = Flow::new(&mut face, &measures);
        flow.index(entries(5));
        let all = 0..flow.len();
        flow.draw(&mut sheet, all, 0);
        let printed = sheet.finish();
        let place = |action: &str| {
            let place = printed.places.iter().find(|place| place.action == action);
            place.map(|place| (place.x, place.y)).expect("a place")
        };
        assert_eq!(place("a-0").0, place("a-2").0);
        assert!(place("a-3").0 > place("a-2").0);
        assert_eq!(place("a-3").1, place("a-0").1);
    }
}
