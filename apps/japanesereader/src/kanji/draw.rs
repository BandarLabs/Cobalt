//! The pictures: a kanji as it is written, its strokes one after another,
//! and tables of kanji and parts.

use super::data::{Kanji, Point};
use crate::faces::Type;
use kobo_gloss::{Faces, Sheet};
use kobo_sdk::{action_id, ActionId, DisplayMetrics, PictureLink};

/// The side of the square the strokes are given on.
const SQUARE: f32 = 1_090.0;

/// How dark the strokes already written are in a step, out of 255.
const WRITTEN: f32 = 95.0;

#[allow(clippy::cast_precision_loss)]
const fn real(value: i32) -> f32 {
    value as f32
}

#[allow(clippy::cast_possible_truncation)]
fn whole(value: f32) -> i32 {
    value.round() as i32
}

fn pixels(value: i32) -> u32 {
    u32::try_from(value).unwrap_or(0)
}

/// A stroke as short straight lines. Eight to a curve is finer than a pixel
/// at the largest size a kanji is drawn here.
fn flat(stroke: &[Point]) -> Vec<Point> {
    const STEPS: i32 = 8;
    let Some(start) = stroke.first() else {
        return Vec::new();
    };
    let mut out = vec![*start];
    let mut from = *start;
    for curve in stroke[1..].chunks_exact(3) {
        for step in 1..=STEPS {
            let t = real(step) / real(STEPS);
            let s = 1.0 - t;
            let at = |a: f32, b: f32, c: f32, d: f32| {
                s * s * s * a + 3.0 * s * s * t * b + 3.0 * s * t * t * c + t * t * t * d
            };
            out.push((
                at(from.0, curve[0].0, curve[1].0, curve[2].0),
                at(from.1, curve[0].1, curve[1].1, curve[2].1),
            ));
        }
        from = curve[2];
    }
    out
}

/// Where and how large a kanji is drawn.
#[derive(Clone, Copy)]
struct Place {
    x: i32,
    y: i32,
    side: i32,
}

impl Place {
    fn on(self, point: Point) -> Point {
        let scale = real(self.side) / SQUARE;
        (
            real(self.x) + point.0 * scale,
            real(self.y) + point.1 * scale,
        )
    }
}

/// Draws a line with round ends, `dark` out of 255.
fn line(sheet: &mut Sheet, from: Point, to: Point, radius: f32, dark: f32) {
    let edge = radius + 1.0;
    let (left, right) = (from.0.min(to.0) - edge, from.0.max(to.0) + edge);
    let (top, bottom) = (from.1.min(to.1) - edge, from.1.max(to.1) + edge);
    let along = (to.0 - from.0, to.1 - from.1);
    let length = along.0 * along.0 + along.1 * along.1;
    for y in whole(top)..=whole(bottom) {
        for x in whole(left)..=whole(right) {
            let point = (real(x) - from.0, real(y) - from.1);
            let t = if length > 0.0 {
                ((point.0 * along.0 + point.1 * along.1) / length).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let away = (point.0 - along.0 * t).hypot(point.1 - along.1 * t);
            let cover = (radius + 0.5 - away).clamp(0.0, 1.0) * dark;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            sheet.ink(x, y, cover as u8);
        }
    }
}

fn stroke(sheet: &mut Sheet, points: &[Point], place: Place, dark: f32) {
    // As thick as a soft pencil on a square of this size.
    let radius = (real(place.side) * 0.021).max(1.2);
    for pair in points.windows(2) {
        line(sheet, place.on(pair[0]), place.on(pair[1]), radius, dark);
    }
}

/// A kanji as it is written by hand, on a square of its own.
pub fn written(kanji: &Kanji, side: i32) -> Sheet {
    let mut sheet = Sheet::new(side, side);
    let place = Place { x: 0, y: 0, side };
    for points in kanji.strokes() {
        stroke(&mut sheet, &flat(&points), place, 255.0);
    }
    sheet
}

/// How the steps of a kanji are laid out: columns and rows.
pub const fn step_shape(strokes: usize) -> (usize, usize) {
    let columns = if strokes <= 12 { 6 } else { 8 };
    (columns, strokes.div_ceil(columns))
}

/// The strokes as numbered steps: in each square one more stroke is black,
/// those before it are grey, and a dot shows the end it begins at.
pub fn steps(kanji: &Kanji, width: i32, faces: &mut Type, metrics: &DisplayMetrics) -> Sheet {
    let strokes: Vec<Vec<Point>> = kanji.strokes().iter().map(|points| flat(points)).collect();
    let (columns, rows) = step_shape(strokes.len());
    let (columns, rows) = (
        i32::try_from(columns).unwrap_or(1),
        i32::try_from(rows).unwrap_or(1),
    );
    let cell = width / columns;
    let label = metrics.tenth_mm(26);
    // The number stands over its square and not in it, where a long first
    // stroke would run through it.
    let tall = (cell + label * 3 / 4).min(metrics.height / 3 / rows);
    let side = (tall - label * 3 / 4).min(cell * 94 / 100);
    let mut sheet = Sheet::new(width, tall * rows);
    for (at, points) in strokes.iter().enumerate() {
        let at_i = i32::try_from(at).unwrap_or(0);
        let (left, top) = (at_i % columns * cell, at_i / columns * tall);
        let number = (at + 1).to_string();
        faces
            .roman
            .text(&mut sheet, &number, real(left), top + label, label);
        let place = Place {
            x: left + (cell - side) / 2,
            y: top + tall - side,
            side,
        };
        for before in &strokes[..at] {
            stroke(&mut sheet, before, place, WRITTEN);
        }
        stroke(&mut sheet, points, place, 255.0);
        if let Some(start) = points.first() {
            let start = place.on(*start);
            line(&mut sheet, start, start, real(side) * 0.042, 255.0);
        }
    }
    sheet
}

/// Words with a mark between them, over as many lines as they need.
fn lined(faces: &mut Faces, text: &str, mark: &str, size: i32, room: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text
        .split(mark)
        .map(str::trim)
        .filter(|word| !word.is_empty())
    {
        if let Some(last) = lines.last_mut() {
            let longer = format!("{last}{mark}{word}");
            if faces.width(&longer, size) <= room {
                *last = longer;
                continue;
            }
            last.push_str(mark.trim_end());
        }
        lines.push(word.to_owned());
    }
    lines
}

/// The head of a kanji's page: the kanji by hand at the left, and beside it
/// what it means and how it is read.
pub fn head(kanji: &Kanji, metrics: &DisplayMetrics, faces: &mut Type) -> Sheet {
    let width = metrics.content_width();
    let side = (width * 38 / 100).min(metrics.height * 30 / 100);
    let left = side + metrics.tenth_mm(40);
    let room = real(width - left);
    let large = metrics.scaled_type_tenth_mm(46);
    let kana = metrics.scaled_type_tenth_mm(40);
    let small = metrics.scaled_type_tenth_mm(30);
    let label = metrics.scaled_type_tenth_mm(78);
    let meanings = lined(&mut faces.roman, kanji.meanings, "; ", large, room);
    let readings = [("On", kanji.on), ("Kun", kanji.kun)].map(|(name, text)| {
        let lines = lined(&mut faces.japanese, text, "、", kana, room - real(label));
        (name, lines)
    });
    let count = |lines: &[String]| i32::try_from(lines.len()).unwrap_or(1);
    let tall = count(&meanings) * large * 125 / 100
        + readings
            .iter()
            .filter(|(_, lines)| !lines.is_empty())
            .map(|(_, lines)| count(lines) * kana * 140 / 100 + kana / 2)
            .sum::<i32>()
        + large / 2;
    let height = side.max(tall);
    let mut sheet = Sheet::new(width, height);
    sheet.paste(&written(kanji, side), 0, 0);
    let mut y = ((height - tall) / 2).max(0) + large * 95 / 100;
    for text in &meanings {
        let fitted = faces.roman.fitting(text, large, room);
        faces.roman.text(&mut sheet, text, real(left), y, fitted);
        y += large * 125 / 100;
    }
    for (name, lines) in &readings {
        if lines.is_empty() {
            continue;
        }
        y += kana / 2;
        faces.italic.text(&mut sheet, name, real(left), y, small);
        for text in lines {
            let fitted = faces.japanese.fitting(text, kana, room - real(label));
            faces
                .japanese
                .text(&mut sheet, text, real(left + label), y, fitted);
            y += kana * 140 / 100;
        }
    }
    sheet
}

/// How many kanji stand in a row of a table.
pub const COLUMNS: usize = 8;

/// The white between two rows of a table. It is what the runtime puts between
/// two pictures, so that the rows of a page are evenly spaced.
fn between(metrics: &DisplayMetrics) -> i32 {
    metrics.space(kobo_ui::Space::Tight)
}

/// The height of a row of a table of kanji.
pub fn row_height(metrics: &DisplayMetrics) -> i32 {
    (metrics.content_width() / 8 - between(metrics)).max(metrics.touch_target_minimum())
}

/// Rows of kanji to choose from. Those already learned have a line under
/// them, and the action of each is `kanji-` and its place.
pub fn table(
    cells: &[(usize, char, bool)],
    metrics: &DisplayMetrics,
    faces: &mut Type,
) -> (Sheet, Vec<PictureLink>) {
    let width = metrics.content_width();
    let cell = width / 8;
    let (height, gap) = (row_height(metrics), between(metrics));
    let size = metrics.tenth_mm(68).min(cell * 78 / 100);
    let rows = cells.len().div_ceil(COLUMNS).max(1);
    let rows = i32::try_from(rows).unwrap_or(1);
    let mut sheet = Sheet::new(width, (height + gap) * rows - gap);
    let mut links = Vec::new();
    for (at, (place, letter, learned)) in cells.iter().enumerate() {
        let at = i32::try_from(at).unwrap_or(0);
        let (x, y) = (at % 8 * cell, at / 8 * (height + gap));
        let left = x + (cell - size) / 2;
        let baseline = y + (height - size) / 2 + size * 88 / 100;
        faces
            .japanese
            .letter(&mut sheet, *letter, left, baseline, size);
        if *learned {
            let thick = metrics.tenth_mm(3).max(2);
            sheet.fill(left, baseline + size * 16 / 100, size, thick, 0);
        }
        links.push(PictureLink {
            action: action_id(&format!("kanji-{place}")),
            x: pixels(x),
            y: pixels(y),
            width: pixels(cell),
            height: pixels(height),
        });
    }
    (sheet, links)
}

/// The height of a row of parts with their meanings.
pub fn part_height(metrics: &DisplayMetrics) -> i32 {
    metrics.tenth_mm(96) + metrics.scaled_type_tenth_mm(50) - between(metrics)
}

/// A kanji or a part with a word or two under it.
#[derive(Clone, Copy, Debug)]
pub struct Cell<'a> {
    pub letter: char,
    pub label: &'a str,
    /// What a tap on it does, where it leads anywhere.
    pub action: Option<ActionId>,
}

/// Kanji or parts with what they mean under them.
pub fn parts(
    cells: &[Cell<'_>],
    columns: i32,
    metrics: &DisplayMetrics,
    faces: &mut Type,
) -> (Sheet, Vec<PictureLink>) {
    let width = metrics.content_width();
    let cell = width / columns;
    let (height, gap) = (part_height(metrics), between(metrics));
    let size = metrics.tenth_mm(76);
    let small = metrics.scaled_type_tenth_mm(32);
    let count = i32::try_from(cells.len()).unwrap_or(1).max(1);
    let rows = (count + columns - 1) / columns;
    let mut sheet = Sheet::new(width, (height + gap) * rows - gap);
    let mut links = Vec::new();
    for (at, cell_of) in cells.iter().enumerate() {
        let at = i32::try_from(at).unwrap_or(0);
        let (x, y) = (at % columns * cell, at / columns * (height + gap));
        let baseline = y + size;
        faces.japanese.letter(
            &mut sheet,
            cell_of.letter,
            x + (cell - size) / 2,
            baseline,
            size,
        );
        let meaning = cell_of.label;
        let room = real(cell) * 0.94;
        let fitted = faces.roman.fitting(meaning, small, room);
        let across = faces.roman.width(meaning, fitted);
        faces.roman.text(
            &mut sheet,
            meaning,
            real(x) + ((real(cell) - across) / 2.0).max(0.0),
            baseline + size * 20 / 100 + small,
            fitted,
        );
        links.extend(cell_of.action.map(|action| PictureLink {
            action,
            x: pixels(x),
            y: pixels(y),
            width: pixels(cell),
            height: pixels(height),
        }));
    }
    (sheet, links)
}

pub fn part_action(shape: char) -> ActionId {
    action_id(&format!("part-{}", u32::from(shape)))
}

/// A story a kanji is in: the first word there that has it, the name of the
/// story, and how often. The name is set smaller rather than cut, because it
/// is what the line is tapped for.
pub fn met_line(
    word: &str,
    story: &str,
    often: &str,
    metrics: &DisplayMetrics,
    faces: &mut Type,
) -> Sheet {
    let width = metrics.content_width();
    // The sizes of the words above it on the page.
    let large = metrics.scaled_type_tenth_mm(44);
    let text = metrics.scaled_type_tenth_mm(34);
    let small = metrics.scaled_type_tenth_mm(29);
    let height = metrics.touch_target_default().max(large * 150 / 100);
    let baseline = height / 2 + large * 38 / 100;
    let mut sheet = Sheet::new(width, height);
    let column = real(width) * 0.28;
    let space = real(small) / 2.0;
    let size = faces.japanese.fitting(word, large, column - space);
    faces.japanese.text(&mut sheet, word, 0.0, baseline, size);
    let right = real(width) - faces.italic.width(often, small);
    let size = faces.roman.fitting(story, text, right - space - column);
    faces.roman.text(&mut sheet, story, column, baseline, size);
    faces.italic.text(&mut sheet, often, right, baseline, small);
    sheet.fill(0, height - 1, width, 1, 200);
    sheet
}

/// One part, large, for the head of its own page.
pub fn part_head(shape: char, metrics: &DisplayMetrics, faces: &mut Type) -> Sheet {
    let size = metrics.tenth_mm(240);
    let mut sheet = Sheet::new(metrics.content_width(), size * 110 / 100);
    faces
        .japanese
        .letter(&mut sheet, shape, 0, size * 92 / 100, size);
    sheet
}

/// The other way round: what a kanji means and how it is read, in the middle
/// of the page, for somebody to write it from.
pub fn meaning(kanji: &Kanji, metrics: &DisplayMetrics, faces: &mut Type) -> Sheet {
    let width = metrics.content_width();
    let size = metrics.scaled_type_tenth_mm(56);
    let meanings = lined(&mut faces.roman, kanji.meanings, "; ", size, real(width));
    let kana: Vec<String> = [kanji.on, kanji.kun]
        .iter()
        .flat_map(|text| lined(&mut faces.japanese, text, "、", size, real(width)))
        .collect();
    let count = |lines: &[String]| i32::try_from(lines.len()).unwrap_or(1);
    let (tight, open) = (size * 135 / 100, size * 160 / 100);
    let tall = count(&meanings) * tight + size / 2 + count(&kana) * open;
    let mut sheet = Sheet::new(width, tall);
    let mut y = size;
    for (lines, pitch, face) in [
        (&meanings, tight, &mut faces.roman),
        (&kana, open, &mut faces.japanese),
    ] {
        for text in lines {
            let fitted = face.fitting(text, size, real(width));
            let left = (real(width) - face.width(text, fitted)) / 2.0;
            face.text(&mut sheet, text, left.max(0.0), y, fitted);
            y += pitch;
        }
        y += size / 2;
    }
    sheet
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kanji::data::Book;
    use kobo_sdk::CLARA_BW_METRICS;

    #[test]
    fn a_curve_begins_and_ends_where_it_says() {
        let points = flat(&[(0.0, 0.0), (0.0, 100.0), (100.0, 100.0), (100.0, 0.0)]);
        assert_eq!(points.len(), 9);
        assert_eq!(points[0], (0.0, 0.0));
        assert_eq!(points[8], (100.0, 0.0));
        assert!((points[4].0 - 50.0).abs() < 0.01 && (points[4].1 - 75.0).abs() < 0.01);
    }

    #[test]
    fn a_kanji_by_hand_fills_its_square_and_stays_inside_it() {
        let book = Book::default();
        for letter in ['国', '語', '一', '曜'] {
            let Some(at) = book.place(letter) else {
                continue;
            };
            let sheet = written(&book.kanji[at], 300);
            assert!(sheet.grey.contains(&0), "{letter}");
            let edge = (0..300).any(|at| sheet.grey[at] < 128 || sheet.grey[299 * 300 + at] < 128);
            assert!(!edge, "{letter} runs over the edge");
        }
    }

    #[test]
    fn the_steps_of_every_kanji_are_short_enough_to_reverse_on_a_dark_page() {
        let book = Book::default();
        let mut faces = Type::new().expect("the faces");
        for kanji in book.kanji.iter().step_by(37) {
            let sheet = steps(kanji, 978, &mut faces, &CLARA_BW_METRICS);
            assert!(sheet.height <= CLARA_BW_METRICS.height / 3);
            assert!(sheet.bare() >= 85, "{} {}", kanji.letter, sheet.bare());
        }
        assert_eq!(step_shape(1), (6, 1));
        assert_eq!(step_shape(12), (6, 2));
        assert_eq!(step_shape(21), (8, 3));
    }

    #[test]
    fn every_letter_the_app_draws_is_in_its_typeface() {
        let faces = Type::new().expect("the faces");
        let book = Book::default();
        let has = |text: &str| text.chars().all(|letter| faces.japanese.holds(letter));
        for (at, kanji) in book.kanji.iter().enumerate() {
            assert!(faces.japanese.holds(kanji.letter));
            assert!(has(kanji.on) && has(kanji.kun) && has(kanji.parts));
            for word in book.words(at) {
                assert!(has(word.written) && has(word.read), "{}", word.written);
                assert!(
                    word.meaning.chars().all(|letter| faces.roman.holds(letter)),
                    "{}",
                    word.meaning
                );
            }
        }
    }

    #[test]
    fn a_table_has_a_place_to_tap_for_every_kanji_in_it() {
        let mut faces = Type::new().expect("the faces");
        let cells: Vec<(usize, char, bool)> = (0..20).map(|at| (at, '日', at % 2 == 0)).collect();
        let (sheet, links) = table(&cells, &CLARA_BW_METRICS, &mut faces);
        assert_eq!(links.len(), 20);
        for link in &links {
            assert!(link.fits(sheet.size()));
        }
        let tree = |action| Cell {
            letter: '木',
            label: "tree",
            action,
        };
        let (sheet, links) = parts(
            &[
                tree(Some(part_action('木'))),
                tree(None),
                tree(Some(part_action('木'))),
            ],
            4,
            &CLARA_BW_METRICS,
            &mut faces,
        );
        assert_eq!(links.len(), 2, "what leads nowhere has no link");
        assert!(links.iter().all(|link| link.fits(sheet.size())));
    }
}
