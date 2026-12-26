//! The page a line is learned on.
//!
//! What is said before it is printed light at the top, the cue dark, and then
//! the owner's own name and the line with its words covered. Every word has
//! its own blank, as wide as the word, so that uncovering one or all of them
//! moves nothing and the shape of the line is learned with its words.

use crate::ink::{Cut, Face, Measures, Setting, Sheet};
use crate::learn::{Before, Cue};
use crate::press::Room;
use kobo_sdk::DisplayMetrics;
use std::collections::BTreeSet;

/// How much of the line can be seen.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Shown {
    #[default]
    Covered,
    /// The first letter of each word.
    Letters,
    All,
}

pub struct Rehearsal<'a> {
    /// The act and the scene.
    pub place: String,
    /// Which line this is, from one, and of how many.
    pub number: usize,
    pub count: usize,
    pub name: &'a str,
    pub line: &'a str,
    pub cue: Cue,
    pub before: Vec<Before>,
    pub shown: Shown,
    /// The words uncovered one by one.
    pub uncovered: &'a BTreeSet<usize>,
    pub is_marked: bool,
}

/// A word with its place on the page.
struct Word {
    text: String,
    setting: Setting,
    /// A direction inside the line is not to be learned and is never covered.
    is_direction: bool,
    x: i32,
    y: i32,
    width: i32,
}

/// Lays words out in lines no wider than `width`. The lines of verse stay
/// lines, and what does not fit on one goes on under it, set in.
fn laid(face: &mut Face, text: &str, setting: Setting, width: i32) -> (Vec<Word>, i32) {
    let mut words = Vec::new();
    let space = face.width(" ", setting);
    let indent = i32::try_from(setting.size).unwrap_or(0) * 3 / 2;
    let is_verse = text.contains('\n');
    let (mut y, mut depth, mut leaning) = (0, 0_i32, false);
    for line in text.split('\n').filter(|line| !line.trim().is_empty()) {
        let mut x = 0;
        for word in line.split_whitespace() {
            depth += i32::try_from(word.matches('[').count()).unwrap_or(0);
            let is_direction = depth > 0;
            let leans = leaning || word.starts_with('_') || is_direction;
            leaning ^= word.matches('_').count() % 2 == 1;
            depth -= i32::try_from(word.matches(']').count()).unwrap_or(0);
            let cut = if leans { Cut::Italic } else { setting.cut };
            let setting = setting.cut(cut);
            let word = word.replace('_', "");
            let across = face.width(&word, setting);
            if x > 0 && x + across > width {
                x = if is_verse { indent } else { 0 };
                y += setting.leading;
            }
            words.push(Word {
                text: word,
                setting,
                is_direction,
                x,
                y,
                width: across,
            });
            x += across + space;
        }
        y += setting.leading;
    }
    (words, y)
}

/// Draws the page, with the type as large as `metrics` asks for or, for a line
/// too long for that, the largest that leaves room for its cue.
pub fn draw(
    face: &mut Face,
    metrics: DisplayMetrics,
    room: Room,
    rehearsal: &Rehearsal<'_>,
) -> Sheet {
    let mut metrics = metrics;
    loop {
        let m = Measures::of(metrics);
        let across = room.width - 2 * m.margin;
        let setting = speech(&m);
        let (words, tall) = laid(face, rehearsal.line, setting, across);
        let smaller = metrics.text_scale.smaller();
        match smaller {
            Some(smaller) if tall > room.height * 56 / 100 => metrics.text_scale = smaller,
            _ => return page(face, &m, room, rehearsal, &words, tall),
        }
    }
}

fn speech(m: &Measures) -> Setting {
    let size = i32::try_from(m.body.size).unwrap_or(0) * 122 / 100;
    Setting::new(size, 142, Cut::Text)
}

fn page(
    face: &mut Face,
    m: &Measures,
    room: Room,
    rehearsal: &Rehearsal<'_>,
    words: &[Word],
    tall: i32,
) -> Sheet {
    let mut sheet = Sheet::new(room.width, room.height);
    let (left, right) = (m.margin, room.width - m.margin);
    let across = right - left;
    // How far through the scene this line is, as a rule that grows.
    let mut y = m.mm(8);
    let of = format!("{} of {}", rehearsal.number, rehearsal.count);
    let from = sheet.ending(face, &of, right, y, m.small);
    let place = face.clipped(&rehearsal.place, m.kicker, (from - left) * 8 / 10);
    sheet.spaced(face, &place, left, y + m.mm(2), m.kicker);
    y += m.small.leading.max(m.kicker.leading) + m.mm(6);
    sheet.rule(left, y + m.heavy / 2, across, m.light);
    let whole = |value: usize| i32::try_from(value).unwrap_or(i32::MAX / 4096);
    let done = across * whole(rehearsal.number.min(4096)) / whole(rehearsal.count.clamp(1, 4096));
    sheet.rule(left, y, done, m.heavy);
    let top = y + m.heavy + m.gap;

    // The line stands on the foot of the page with the name over it.
    let name = Setting::new(m.mm(62), 116, Cut::Bold);
    let mark = if rehearsal.is_marked {
        m.small.leading
    } else {
        0
    };
    let line = room.height - tall - m.mm(16) - mark;
    let head = line - name.leading - m.mm(6);
    let title = face.clipped(&rehearsal.name.to_uppercase(), name, across);
    sheet.write(face, &title, left, head, name);
    lead_up(face, m, &mut sheet, rehearsal, (top, head - m.mm(24)));
    if rehearsal.is_marked {
        let y = room.height - mark - m.mm(6);
        let italic = m.small.cut(Cut::Italic);
        sheet.write(face, "Marked to go over again", left, y, italic);
    }

    for (number, word) in words.iter().enumerate() {
        let (x, y) = (left + word.x, line + word.y);
        let is_open = word.is_direction
            || rehearsal.shown == Shown::All
            || rehearsal.uncovered.contains(&number);
        if is_open {
            sheet.write(face, &word.text, x, y, word.setting);
            continue;
        }
        covered(face, m, &mut sheet, word, (x, y), rehearsal.shown);
        let pad = m.mm(6);
        let action = format!("word-{number}");
        sheet.link(
            &action,
            x - pad,
            y,
            word.width + 2 * pad,
            word.setting.leading,
        );
    }
    sheet
}

/// A word that is not shown: its stops and quotation marks as printed, and a
/// rule where its letters are.
fn covered(
    face: &mut Face,
    m: &Measures,
    sheet: &mut Sheet,
    word: &Word,
    (x, y): (i32, i32),
    shown: Shown,
) {
    let text = &word.text;
    let first = text.find(char::is_alphanumeric).unwrap_or(text.len());
    let last = text
        .char_indices()
        .rev()
        .find(|(_, letter)| letter.is_alphanumeric())
        .map_or(first, |(at, letter)| at + letter.len_utf8());
    let (before, core, after) = (&text[..first], &text[first..last], &text[last..]);
    let mut pen = x;
    if !before.is_empty() {
        sheet.write(face, before, pen, y, word.setting);
        pen += face.width(before, word.setting);
    }
    let mut left = face.width(core, word.setting);
    let end = pen + left;
    if shown == Shown::Letters {
        let letter: String = core.chars().take(1).collect();
        sheet.write(face, &letter, pen, y, word.setting);
        let width = face.width(&letter, word.setting);
        pen += width;
        left -= width;
    }
    if left > m.mm(4) {
        let line = y + word.setting.leading * 77 / 100;
        sheet.rule(pen + m.mm(1), line, left - m.mm(2), m.light);
    }
    if !after.is_empty() {
        sheet.write(face, after, end, y, word.setting);
    }
}

/// What is said before the line, from the cue up for as far as there is room.
fn lead_up(
    face: &mut Face,
    m: &Measures,
    sheet: &mut Sheet,
    rehearsal: &Rehearsal<'_>,
    (top, foot): (i32, i32),
) {
    let cue = &rehearsal.cue;
    let across = sheet.width - 2 * m.margin;
    let mut y = foot;
    let mut blocks: Vec<(String, String, Setting, bool)> = Vec::new();
    if cue.words.is_empty() && cue.direction.is_empty() {
        let words = "The scene opens with this line.".to_owned();
        blocks.push((String::new(), words, m.body.cut(Cut::Italic), false));
    }
    if !cue.direction.is_empty() {
        let words = cue.direction.clone();
        blocks.push((String::new(), words, m.body.cut(Cut::Italic), false));
    }
    if !cue.words.is_empty() {
        blocks.push((cue.name.clone(), cue.words.clone(), m.body, cue.cut));
    }
    let dark = blocks.len();
    for before in &rehearsal.before {
        let face_cut = if before.name.is_empty() && !before.words.contains('\n') {
            Cut::Italic
        } else {
            Cut::Text
        };
        let setting = m.body.cut(face_cut).light();
        blocks.push((before.name.clone(), before.words.clone(), setting, false));
    }
    for (number, (name, words, setting, is_cut)) in blocks.into_iter().enumerate() {
        let small = m.kicker.leading;
        let head = if name.is_empty() { 0 } else { small };
        let (words, tall) = laid(face, &words, setting, across);
        // Of a long speech the end is what one comes in on.
        let space = y - top - head;
        let rows = tall / setting.leading;
        let fits = (space / setting.leading).min(if number < dark { 7 } else { 5 });
        if fits < 1 || fits < 2 && rows > 1 && number >= dark {
            break;
        }
        let skip = (rows - fits).max(0);
        let height = (rows - skip) * setting.leading;
        let from = y - height;
        for (at, word) in words.iter().enumerate() {
            let row = word.y / setting.leading;
            if row < skip {
                continue;
            }
            let opens = words
                .get(at.wrapping_sub(1))
                .is_none_or(|before| before.y < word.y);
            let ellipsis = row == skip && opens && (skip > 0 || is_cut && at == 0);
            let (x, line) = (m.margin + word.x, from + word.y - skip * setting.leading);
            if ellipsis {
                // In the margin, so that no word is moved by it.
                let dots = "\u{2026}";
                let width = face.width(dots, setting);
                sheet.write(face, dots, x - width - m.mm(2), line, setting);
            }
            sheet.write(face, &word.text, x, line, word.setting);
        }
        y = from;
        if !name.is_empty() {
            y -= small;
            let kicker = Setting {
                ink: setting.ink,
                ..m.kicker
            };
            sheet.spaced(face, &name, m.margin, y, kicker);
        }
        y -= m.mm(12);
        if number + 1 == dark && !rehearsal.before.is_empty() && y - top > m.body.leading {
            // A little more air between the cue and what led up to it.
            y -= m.mm(8);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_keeps_its_place_whatever_is_uncovered() {
        let mut face = Face::new().unwrap();
        let setting = Setting::new(40, 140, Cut::Text);
        let (words, tall) = laid(
            &mut face,
            "To be, or not to be, [Aside.] that is the question:\nWhether _’tis_ nobler",
            setting,
            400,
        );
        assert!(words.iter().all(|word| word.x + word.width <= 400));
        assert_eq!(words.iter().filter(|word| word.is_direction).count(), 1);
        assert!(words.iter().any(|word| word.text == "’tis"));
        assert_eq!(tall % setting.leading, 0);
    }
}
