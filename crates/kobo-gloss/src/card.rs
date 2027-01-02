//! The entry of a word, set as a small piece of a dictionary page.

use crate::face::{as_f32, round};
use crate::{Faces, Sheet};
use kobo_ui::DisplayMetrics;

/// The three voices of an entry: the word itself, its meaning, and the kind
/// of word it is.
pub struct CardFaces<'a> {
    pub head: &'a mut Faces,
    pub text: &'a mut Faces,
    pub kind: &'a mut Faces,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Sense<'a> {
    pub kind: &'a str,
    pub meaning: &'a str,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Card<'a> {
    pub head: &'a str,
    /// The word in kana, or whatever stands beside the headword.
    pub reading: &'a str,
    pub senses: &'a [Sense<'a>],
    /// Whether the card stands above the text it covers, which puts its rule
    /// at the bottom instead of the top.
    pub above: bool,
}

struct Sizes {
    head: i32,
    text: i32,
    kind: i32,
    line: i32,
}

impl Sizes {
    fn new(metrics: &DisplayMetrics) -> Self {
        let text = metrics.scaled_type_tenth_mm(34);
        Self {
            head: metrics.scaled_type_tenth_mm(56),
            text,
            kind: metrics.scaled_type_tenth_mm(29),
            line: text * 136 / 100,
        }
    }
}

/// Draws an entry `width` by `height`, and returns how many meanings had no
/// room and how much of the height was used. At least one is always begun,
/// whatever the size of the type.
pub fn card(
    entry: &Card<'_>,
    metrics: &DisplayMetrics,
    width: i32,
    height: i32,
    faces: &mut CardFaces<'_>,
) -> (Sheet, usize, i32) {
    let sizes = Sizes::new(metrics);
    let mut sheet = Sheet::new(width, height);
    let rule = metrics.tenth_mm(2).max(2);
    sheet.fill(
        0,
        if entry.above { height - rule } else { 0 },
        width,
        rule,
        0,
    );
    let pad = metrics.tenth_mm(12);
    let baseline = pad + sizes.head * 92 / 100;
    let space = as_f32(sizes.head) / 2.0;
    // A long word and its reading give way to each other and to the note at
    // the end of the line, rather than run over the edge.
    let mut room = as_f32(width);
    if entry.senses.len() > 1 {
        room -= faces.kind.width("9 more", sizes.kind) + space;
    }
    let share = if entry.reading.is_empty() { 1.0 } else { 0.6 };
    let size = faces.head.fitting(entry.head, sizes.head, room * share);
    let head = faces.head.text(&mut sheet, entry.head, 0.0, baseline, size);
    let small = faces
        .head
        .fitting(entry.reading, sizes.head * 60 / 100, room - head - space);
    faces
        .head
        .text(&mut sheet, entry.reading, head + space, baseline, small);
    let mut y = baseline + sizes.head * 30 / 100;
    let foot = height - if entry.above { rule + pad / 2 } else { 0 };
    let mut shown = 0;
    for (at, sense) in entry.senses.iter().enumerate() {
        let number = (entry.senses.len() > 1).then_some(at + 1);
        let used = set_sense(sense, number, y, foot, &sizes, &mut sheet, faces);
        if used == 0 {
            break;
        }
        y += used;
        shown = at + 1;
    }
    let left = entry.senses.len() - shown;
    if left > 0 {
        let note = format!("{left} more");
        let across = faces.kind.width(&note, sizes.kind);
        faces.kind.text(
            &mut sheet,
            &note,
            as_f32(width) - across,
            baseline,
            sizes.kind,
        );
    }
    (sheet, left, (y + sizes.line / 2).min(height))
}

/// Sets one meaning, or nothing if it does not fit whole. The first is set
/// as far as it goes.
fn set_sense(
    sense: &Sense<'_>,
    number: Option<usize>,
    top: i32,
    foot: i32,
    sizes: &Sizes,
    sheet: &mut Sheet,
    faces: &mut CardFaces<'_>,
) -> i32 {
    let margin = if number.is_some() {
        as_f32(sizes.text) * 1.1
    } else {
        0.0
    };
    let kind = if sense.kind.is_empty() {
        0.0
    } else {
        faces.kind.width(sense.kind, sizes.kind) + as_f32(sizes.text) / 2.0
    };
    let room = as_f32(sheet.width) - margin;
    // A long kind of word takes a line of its own, so that the meaning is not
    // squeezed into what is left beside it.
    let beside = if kind > room * 0.6 { 0.0 } else { kind };
    let mut lines = faces.text.wrapped(sense.meaning, sizes.text, beside, room);
    let above = i32::from(kind > 0.0 && beside == 0.0);
    let fit = (foot - top) / sizes.line;
    let wanted = i32::try_from(lines.len()).unwrap_or(1) + above;
    if wanted > fit {
        if number.unwrap_or(1) > 1 {
            return 0;
        }
        lines.truncate(usize::try_from(fit - above).unwrap_or(0));
    }
    let baseline = top + sizes.line * 78 / 100;
    if let Some(number) = number {
        faces
            .text
            .text(sheet, &number.to_string(), 0.0, baseline, sizes.text);
    }
    faces
        .kind
        .text(sheet, sense.kind, margin, baseline, sizes.kind);
    for (at, line) in lines.iter().enumerate() {
        let row = i32::try_from(at).unwrap_or(0) + above;
        let x = margin + if row == 0 { beside } else { 0.0 };
        faces
            .text
            .text(sheet, line, x, baseline + row * sizes.line, sizes.text);
    }
    wanted.min(fit.max(1)) * sizes.line + sizes.line / 6
}

/// Draws the parts of a word that has no entry of its own, one to a line, and
/// says where each line is.
pub fn card_of_parts(
    parts: &[(&str, &str, &str)],
    above: bool,
    metrics: &DisplayMetrics,
    width: i32,
    height: i32,
    faces: &mut CardFaces<'_>,
) -> (Sheet, Vec<(i32, i32)>) {
    let mut sheet = Sheet::new(width, height);
    let rule = metrics.tenth_mm(2).max(2);
    let mut y = if above { 0 } else { rule };
    sheet.fill(0, if above { height - rule } else { 0 }, width, rule, 0);
    let mut areas = Vec::new();
    for (head, reading, meaning) in parts {
        let line = entry_line(head, reading, meaning, metrics, width, faces);
        if y + line.height > height - if above { rule } else { 0 } {
            break;
        }
        sheet.paste(&line, 0, y);
        areas.push((y, line.height));
        y += line.height;
    }
    (sheet, areas)
}

/// Draws a word and its meaning on one line, for a list of words. The meaning
/// is cut at a word with an ellipsis where the line ends.
pub fn entry_line(
    head: &str,
    reading: &str,
    meaning: &str,
    metrics: &DisplayMetrics,
    width: i32,
    faces: &mut CardFaces<'_>,
) -> Sheet {
    let sizes = Sizes::new(metrics);
    let size = sizes.head * 78 / 100;
    let height = metrics.touch_target_default().max(size * 150 / 100);
    let mut sheet = Sheet::new(width, height);
    let baseline = height / 2 + size * 38 / 100;
    let space = as_f32(size) / 2.0;
    let fitted = faces.head.fitting(head, size, as_f32(width) * 0.5);
    let mut pen = faces.head.text(&mut sheet, head, 0.0, baseline, fitted);
    if !reading.is_empty() {
        let small = faces
            .head
            .fitting(reading, sizes.kind, as_f32(width) * 0.9 - pen - space);
        pen = faces
            .head
            .text(&mut sheet, reading, pen + space, baseline, small);
    }
    // The meanings of a list start in one column where the words are short
    // enough for it.
    let column = as_f32(width) * 0.36;
    let x = if pen + space > column {
        pen + space * 2.0
    } else {
        column
    };
    let said = clipped(meaning, sizes.text, as_f32(width) - x, faces.text);
    faces.text.text(&mut sheet, &said, x, baseline, sizes.text);
    sheet.fill(0, height - 1, width, 1, 200);
    sheet
}

/// As much of a line as fits, ending on a whole word.
fn clipped(text: &str, size: i32, width: f32, faces: &mut Faces) -> String {
    if faces.width(text, size) <= width {
        return text.to_owned();
    }
    let mark = faces.advance('\u{2026}', size);
    let first = faces.wrapped(text, size, mark, width);
    let kept = first
        .first()
        .map_or("", |line| line.trim_end_matches([';', ',', '(', ' ']));
    if faces.width(kept, size) + mark > width {
        return String::new();
    }
    format!("{kept}\u{2026}")
}

/// The room a card needs for its headword and one line of meaning.
#[must_use]
pub fn least(metrics: &DisplayMetrics) -> i32 {
    let sizes = Sizes::new(metrics);
    metrics.tenth_mm(12) + round(as_f32(sizes.head) * 1.22) + sizes.line
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_ui::CLARA_BW_METRICS;

    struct Three(Faces, Faces, Faces);

    impl Three {
        fn new() -> Self {
            let open = |files: &[&'static [u8]]| Faces::new(files).expect("bundled faces");
            Self(
                open(&[kobo_text::HAN_FONT]),
                open(&[kobo_text::SERIF_FONT]),
                open(&[kobo_text::SERIF_ITALIC_FONT]),
            )
        }

        fn faces(&mut self) -> CardFaces<'_> {
            CardFaces {
                head: &mut self.0,
                text: &mut self.1,
                kind: &mut self.2,
            }
        }
    }

    const SENSES: [Sense<'static>; 4] = [
        Sense {
            kind: "ichidan verb, intransitive",
            meaning: "to leave; to exit; to go out; to come out; to get out",
        },
        Sense {
            kind: "ichidan verb, intransitive",
            meaning: "to leave (on a journey); to depart; to start out; to set out",
        },
        Sense {
            kind: "ichidan verb",
            meaning: "to move forward",
        },
        Sense {
            kind: "ichidan verb",
            meaning: "to come to; to get to; to lead to; to reach",
        },
    ];

    #[test]
    fn a_card_says_how_many_meanings_it_had_no_room_for() {
        let mut faces = Three::new();
        let entry = Card {
            head: "出る",
            reading: "でる",
            senses: &SENSES,
            above: false,
        };
        let draw = |height: i32, faces: &mut Three| {
            card(&entry, &CLARA_BW_METRICS, 980, height, &mut faces.faces())
        };
        let (tall, none, _) = draw(900, &mut faces);
        assert_eq!(none, 0);
        let (short, some, _) = draw(340, &mut faces);
        assert!(some > 0 && some < 4, "{some}");
        assert!(tall.bare() > 85 && short.bare() > 85);
    }

    #[test]
    fn the_rule_of_a_card_is_on_the_side_of_the_text() {
        let mut faces = Three::new();
        let mut rule_at = |above: bool| {
            let entry = Card {
                head: "狐",
                senses: &SENSES[..1],
                above,
                ..Card::default()
            };
            let (sheet, _, _) = card(&entry, &CLARA_BW_METRICS, 200, 340, &mut faces.faces());
            (sheet.grey[0] == 0, sheet.grey[sheet.grey.len() - 1] == 0)
        };
        assert_eq!(rule_at(false), (true, false));
        assert_eq!(rule_at(true), (false, true));
    }

    #[test]
    fn the_first_meaning_is_begun_however_little_room_there_is() {
        let mut faces = Three::new();
        let entry = Card {
            head: "出る",
            senses: &SENSES,
            ..Card::default()
        };
        let height = least(&CLARA_BW_METRICS) + 8;
        let (_, left, _) = card(&entry, &CLARA_BW_METRICS, 700, height, &mut faces.faces());
        assert_eq!(left, 3);
    }

    #[test]
    fn the_parts_of_a_word_stand_under_each_other_and_can_be_told_apart() {
        let mut faces = Three::new();
        let parts = [
            ("或る", "ある", "a certain; some"),
            ("朝", "あさ", "morning"),
        ];
        for above in [false, true] {
            let (_, areas) = card_of_parts(
                &parts,
                above,
                &CLARA_BW_METRICS,
                980,
                400,
                &mut faces.faces(),
            );
            assert_eq!(areas.len(), 2);
            assert!(areas[0].0 + areas[0].1 <= areas[1].0);
            assert!(areas[0].1 >= CLARA_BW_METRICS.touch_target_minimum());
        }
    }

    #[test]
    fn a_line_of_a_list_ends_with_a_whole_word() {
        let mut faces = Three::new();
        let text = SENSES[0].meaning;
        let short = clipped(text, 40, 420.0, &mut faces.1);
        assert!(short.ends_with('\u{2026}'));
        assert!(text.starts_with(short.trim_end_matches('\u{2026}')));
        assert!(faces.1.width(&short, 40) <= 420.0);
        assert_eq!(clipped("fox", 40, 420.0, &mut faces.1), "fox");
    }
}
