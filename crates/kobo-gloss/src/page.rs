//! Draws a page and says where each word on it is.

use crate::face::{as_f32, round};
use crate::lines::{pieces, Piece};
use crate::{Faces, Kind, Line, Paragraph, Setting, Sheet, Way, UPRIGHT};

/// How a word is marked.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Mark {
    #[default]
    Plain,
    /// Dots under a word that has not been met before.
    Dotted,
    /// A thin line under a word that is being learned.
    Lined,
    /// A thick line under the word whose entry is open.
    Chosen,
}

/// The part of a word that stands on one line, in pixels of its picture.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Spot {
    pub paragraph: usize,
    pub word: usize,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Spot {
    #[must_use]
    pub const fn holds(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

/// One picture of a page and the words on it.
#[derive(Clone, Debug)]
pub struct Strip {
    pub sheet: Sheet,
    pub spots: Vec<Spot>,
}

/// Which lines a picture holds and how tall it is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StripShape {
    pub first: usize,
    pub rows: usize,
    pub height: i32,
}

/// What a word is marked with, by its paragraph and its place among the words
/// of it.
pub type Marks<'a> = &'a dyn Fn(usize, usize) -> Mark;

impl Setting {
    /// How a page is cut into pictures. The cuts are the same on every page,
    /// so a screen that changes one picture leaves the others where they are.
    #[must_use]
    pub fn strips(&self) -> Vec<StripShape> {
        if self.way == Way::Down {
            return vec![StripShape {
                first: 0,
                rows: self.rows(),
                height: self.height,
            }];
        }
        let rows = self.rows();
        let most = usize::try_from((self.tallest + self.gap) / self.pitch)
            .unwrap_or(1)
            .max(1);
        let count = rows.div_ceil(most);
        let mut first = 0;
        (0..count)
            .map(|at| {
                let here = rows / count + usize::from(at < rows % count);
                let shape = StripShape {
                    first,
                    rows: here,
                    height: i32::try_from(here).unwrap_or(1) * self.pitch - self.gap,
                };
                first += here;
                shape
            })
            .collect()
    }

    /// Draws one picture of a page.
    pub fn draw(
        &self,
        paragraphs: &[Paragraph],
        page: &[Line],
        shape: StripShape,
        faces: &mut Faces,
        marks: Marks<'_>,
    ) -> Strip {
        let mut strip = Strip {
            sheet: Sheet::new(self.width, shape.height),
            spots: Vec::new(),
        };
        let mut held: Option<(usize, Vec<Piece>)> = None;
        for (row, line) in page.iter().skip(shape.first).take(shape.rows).enumerate() {
            let Some(paragraph) = paragraphs.get(line.paragraph) else {
                continue;
            };
            if paragraph.kind == Kind::Blank || line.start == line.end {
                continue;
            }
            // Lines of one paragraph follow each other, so its widths are
            // worked out once.
            if held.as_ref().map(|(at, _)| *at) != Some(line.paragraph) {
                held = Some((line.paragraph, pieces(paragraph, self, faces)));
            }
            let Some((_, pieces)) = &held else { continue };
            let row = i32::try_from(row).unwrap_or(0);
            self.draw_line(paragraph, line, pieces, row, faces, marks, &mut strip);
        }
        strip
    }

    /// The left edge of the squares, so that a page of whole squares stands in
    /// the middle of the room it has. Half a square of that room is where full
    /// stops hang, and is left out of the sum.
    pub(crate) fn inset(&self) -> i32 {
        if self.way == Way::Spaced {
            return 0;
        }
        let room = if self.way == Way::Down {
            self.height
        } else {
            self.width
        };
        ((room - self.measure()) / 2).min((room - self.measure() - self.size / 2).max(0))
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_line(
        &self,
        paragraph: &Paragraph,
        line: &Line,
        pieces: &[Piece],
        row: i32,
        faces: &mut Faces,
        marks: Marks<'_>,
        strip: &mut Strip,
    ) {
        let set: Vec<Piece> = pieces
            .iter()
            .filter(|piece| piece.start >= line.start && piece.end <= line.end)
            .copied()
            .collect();
        // The white is shared between the pieces, except before a mark that
        // hangs past the end.
        let gaps = i32::try_from(set.len()).unwrap_or(1) - 1;
        let each = if gaps > 0 {
            as_f32(line.spare) / as_f32(gaps)
        } else {
            0.0
        };
        let mut pen = as_f32(self.inset() + line.indent);
        let mut placed = Vec::with_capacity(set.len());
        for piece in &set {
            placed.push((*piece, pen));
            pen += piece.width + each;
        }
        for (piece, along) in &placed {
            self.draw_piece(paragraph, piece, *along, row, faces, &mut strip.sheet);
        }
        self.mark_words(paragraph, line, &placed, row, faces, marks, strip);
    }

    /// The line letters stand on, from the top of a line across the page; the
    /// same from the left of a column, whose letters stand on nothing but are
    /// drawn from the foot of their square.
    fn baseline(&self) -> i32 {
        let above = if self.ruby { self.small() } else { 0 };
        match self.way {
            Way::Spaced => self.size * 92 / 100,
            _ => above + self.size * 88 / 100,
        }
    }

    /// The left edge of a column of letters.
    fn column(&self, row: i32) -> i32 {
        let above = if self.ruby { self.small() } else { 0 };
        self.width - row * self.pitch - self.size - above
    }

    fn draw_piece(
        &self,
        paragraph: &Paragraph,
        piece: &Piece,
        along: f32,
        row: i32,
        faces: &mut Faces,
        sheet: &mut Sheet,
    ) {
        let text = &paragraph.text[piece.start..piece.end];
        let reading = paragraph.ruby_at(piece.start).filter(|_| self.ruby);
        let base: f32 = text
            .chars()
            .map(|character| faces.advance(character, self.size))
            .sum();
        let mut pen = along
            + if reading.is_some() {
                (piece.width - base) / 2.0
            } else {
                0.0
            };
        for character in text.chars() {
            self.draw_letter(character, pen, row, self.size, faces, sheet);
            pen += faces.advance(character, self.size);
        }
        let Some(reading) = reading else { return };
        // Spread over the letters with half a share at each end, which puts a
        // dot of emphasis over the middle of its letter and a short reading
        // evenly over a long word.
        let small = self.small();
        let over = faces.width(&reading.reading, small);
        let count = i32::try_from(reading.reading.chars().count()).unwrap_or(1);
        let share = ((piece.width - over) / as_f32(count.max(1))).max(0.0);
        // A longer reading stands out on both sides, but not off the paper.
        let out = ((over - piece.width) / 2.0).max(0.0);
        let mut pen = (along + share / 2.0 - out).max(0.0);
        for character in reading.reading.chars() {
            self.draw_letter(character, pen, row, small, faces, sheet);
            pen += faces.advance(character, small) + share;
        }
    }

    /// One letter, `along` its line. The small size is the reading above it.
    fn draw_letter(
        &self,
        character: char,
        along: f32,
        row: i32,
        size: i32,
        faces: &mut Faces,
        sheet: &mut Sheet,
    ) {
        let small = size != self.size;
        if self.way != Way::Down {
            let top = row * self.pitch;
            let baseline = top
                + if small {
                    size * 88 / 100
                } else {
                    self.baseline()
                };
            faces.letter(sheet, character, round(along), baseline, size);
            return;
        }
        let left = self.column(row) + if small { self.size } else { 0 };
        if character <= '\u{24f}' {
            // The middle of a turned letter's height goes to the middle of the
            // column.
            let baseline = left + size * 14 / 100;
            faces.letter_turned(sheet, character, baseline, round(along), size);
            return;
        }
        let upright = upright(character, faces);
        faces.letter(sheet, upright, left, round(along) + size * 88 / 100, size);
    }

    #[allow(clippy::too_many_arguments)]
    fn mark_words(
        &self,
        paragraph: &Paragraph,
        line: &Line,
        placed: &[(Piece, f32)],
        row: i32,
        faces: &mut Faces,
        marks: Marks<'_>,
        strip: &mut Strip,
    ) {
        let first = paragraph
            .words
            .partition_point(|word| word.end <= line.start);
        for (at, word) in paragraph.words.iter().enumerate().skip(first) {
            if word.start >= line.end {
                break;
            }
            let mut from = f32::MAX;
            let mut to: f32 = 0.0;
            for (piece, along) in placed {
                if piece.end <= word.start || piece.start >= word.end || piece.space {
                    continue;
                }
                // A word may be part of a piece, as homme is of l'homme.
                let cut = paragraph.ruby_at(piece.start).is_none();
                let before = if cut && word.start > piece.start {
                    faces.width(&paragraph.text[piece.start..word.start], self.size)
                } else {
                    0.0
                };
                let after = if cut && word.end < piece.end {
                    faces.width(&paragraph.text[word.end..piece.end], self.size)
                } else {
                    0.0
                };
                from = from.min(along + before);
                to = to.max(along + piece.width - after);
            }
            if to <= from {
                continue;
            }
            let (from, to) = (round(from), round(to));
            let spot = Spot {
                paragraph: line.paragraph,
                word: at,
                ..self.spot(from, to, row, strip.sheet.height)
            };
            self.underline(marks(line.paragraph, at), from, to, row, &mut strip.sheet);
            strip.spots.push(spot);
        }
    }

    /// Where a finger finds a word: its length along the line, and the whole
    /// depth of the line with half of the white on either side of it.
    fn spot(&self, from: i32, to: i32, row: i32, height: i32) -> Spot {
        if self.way == Way::Down {
            let left =
                (self.column(row) - (self.pitch - self.size - self.small()).max(0) / 2).max(0);
            return Spot {
                paragraph: 0,
                word: 0,
                x: left,
                y: from,
                width: self.pitch.min(self.width - left),
                height: (to - from).min(self.height - from),
            };
        }
        let top = row * self.pitch;
        Spot {
            paragraph: 0,
            word: 0,
            x: from.max(0),
            y: top,
            width: (to - from).min(self.width - from.max(0)),
            height: self.pitch.min(height - top),
        }
    }

    fn underline(&self, mark: Mark, from: i32, to: i32, row: i32, sheet: &mut Sheet) {
        let thin = (self.size / 20).max(2);
        let thick = match mark {
            Mark::Plain => return,
            Mark::Dotted | Mark::Lined => thin,
            Mark::Chosen => thin * 2,
        };
        let beside = if self.way == Way::Down {
            self.column(row) - thick - 1
        } else {
            let under = if self.way == Way::Spaced { 20 } else { 13 };
            row * self.pitch + self.baseline() + self.size * under / 100
        };
        let mut line = |start: i32, length: i32| {
            if self.way == Way::Down {
                sheet.fill(beside, start, thick, length, 0);
            } else {
                sheet.fill(start, beside, length, thick, 0);
            }
        };
        if mark == Mark::Dotted {
            let step = thin * 3;
            let mut at = from;
            while at + thin <= to {
                line(at, thin);
                at += step;
            }
        } else {
            line(from, to - from);
        }
    }
}

/// The form a mark takes in a column: the typeface's own, where it has one.
fn upright(character: char, faces: &Faces) -> char {
    UPRIGHT
        .chars()
        .position(|mark| mark == character)
        .and_then(|place| u32::try_from(place).ok())
        .and_then(|place| char::from_u32(0xe000 + place))
        .filter(|form| faces.holds(*form))
        .unwrap_or(character)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Book;

    fn faces() -> Faces {
        Faces::new(&[kobo_text::HAN_FONT, kobo_text::SERIF_FONT]).expect("bundled faces")
    }

    fn setting(way: Way) -> Setting {
        Setting::new(&kobo_ui::CLARA_BW_METRICS, way, true, 100, 1200)
    }

    fn story() -> Vec<Paragraph> {
        (0..12)
            .filter_map(|_| {
                Paragraph::read("0　 [北方|ほっぽう]/6 から/7 、 [狐|きつね]/8 の/9 [親子|おやこ]/10 の/9 [棲|す]んで/11 いる/12 森/13 へ/14 も/15 やって/16 来ました/17 。")
            })
            .collect()
    }

    #[test]
    fn the_pictures_of_a_page_hold_every_line_and_stay_short_enough_to_reverse() {
        for percent in [80, 100, 130, 160] {
            for way in [Way::Across, Way::Spaced] {
                let setting = Setting::new(&kobo_ui::CLARA_BW_METRICS, way, true, percent, 1200);
                let strips = setting.strips();
                let rows: usize = strips.iter().map(|strip| strip.rows).sum();
                assert_eq!(rows, setting.rows());
                let mut next = 0;
                let mut height = 0;
                for strip in &strips {
                    assert_eq!(strip.first, next);
                    assert!(strip.height <= setting.tallest);
                    next += strip.rows;
                    height += strip.height + setting.gap;
                }
                assert!(height - setting.gap <= setting.height);
            }
        }
    }

    #[test]
    fn a_picture_of_a_page_is_mostly_paper_so_a_dark_screen_reverses_it() {
        let mut faces = faces();
        let setting = setting(Way::Across);
        let story = story();
        let book = Book::set(&story, &setting, &mut faces);
        for shape in setting.strips() {
            let strip = setting.draw(&story, book.page(0), shape, &mut faces, &|_, _| Mark::Plain);
            assert!(strip.sheet.bare() >= 85, "{} is bare", strip.sheet.bare());
        }
    }

    #[test]
    fn every_word_on_a_page_can_be_touched_and_no_two_overlap() {
        let mut faces = faces();
        for way in [Way::Across, Way::Down] {
            let setting = setting(way);
            let story = story();
            let book = Book::set(&story, &setting, &mut faces);
            let mut words = std::collections::BTreeSet::new();
            for page in 0..book.pages() {
                for shape in setting.strips() {
                    let strip =
                        setting.draw(&story, book.page(page), shape, &mut faces, &|_, _| {
                            Mark::Plain
                        });
                    for (at, spot) in strip.spots.iter().enumerate() {
                        assert!(spot.width >= setting.size / 2 && spot.height >= setting.size / 2);
                        assert!(spot.x >= 0 && spot.x + spot.width <= strip.sheet.width);
                        assert!(spot.y >= 0 && spot.y + spot.height <= strip.sheet.height);
                        let (x, y) = (spot.x + spot.width / 2, spot.y + spot.height / 2);
                        assert!(strip
                            .spots
                            .iter()
                            .enumerate()
                            .all(|(other, spot)| other == at || !spot.holds(x, y)));
                        words.insert((spot.paragraph, spot.word));
                    }
                }
            }
            let all: usize = story.iter().map(|paragraph| paragraph.words.len()).sum();
            assert_eq!(words.len(), all);
        }
    }

    #[test]
    fn marking_a_word_changes_only_the_picture_it_is_in() {
        let mut faces = faces();
        let setting = setting(Way::Across);
        let story = story();
        let book = Book::set(&story, &setting, &mut faces);
        let shapes = setting.strips();
        let chosen = |paragraph: usize, word: usize| {
            if (paragraph, word) == (0, 2) {
                Mark::Chosen
            } else {
                Mark::Plain
            }
        };
        let changed: Vec<bool> = shapes
            .iter()
            .map(|shape| {
                let plain = setting.draw(&story, book.page(0), *shape, &mut faces, &|_, _| {
                    Mark::Plain
                });
                let marked = setting.draw(&story, book.page(0), *shape, &mut faces, &chosen);
                plain.sheet != marked.sheet
            })
            .collect();
        assert!(changed[0]);
        assert!(!changed[1..].contains(&true));
    }

    #[test]
    fn a_short_word_inside_a_longer_run_has_a_place_of_its_own() {
        let mut faces = faces();
        let setting = setting(Way::Spaced);
        let paragraphs = [Paragraph::plain("L'homme marche.".to_owned(), Kind::Body)];
        let book = Book::set(&paragraphs, &setting, &mut faces);
        let strip = setting.draw(
            &paragraphs,
            book.page(0),
            setting.strips()[0],
            &mut faces,
            &|_, _| Mark::Dotted,
        );
        assert_eq!(strip.spots.len(), 3);
        assert!(strip.spots[0].x + strip.spots[0].width <= strip.spots[1].x + 1);
        assert!(strip.spots[1].x + strip.spots[1].width < strip.spots[2].x);
    }
}
