//! The pages an app of ordinary controls cannot set: the code under its
//! rules, the count of the code letters, the finished quotation, and the list
//! the cryptograms are chosen from.

// Distances are worked out in small positive numbers, a panel's pixels at
// most.
#![allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]

use crate::game::Progress;
use crate::ink::{Canvas, Place, Style, Type, HAIR, INK, PAPER, QUIET};
use crate::quotes::{capital, Part, Quote, PARTS};
use kobo_sdk::DisplayMetrics;

/// The rule under a letter, and the bars of the count.
const RULE: u8 = 96;
/// Behind every other place the current code letter appears.
const SAME: u8 = 212;

/// A letter's place is ten units wide, and marks and spaces take less.
const LETTER: i32 = 10;
const MARK: i32 = 5;
const SPACE: i32 = 7;
/// The widest a place is set, in tenths of a millimetre.
const PLACE_MOST: i32 = 75;
/// The narrowest worth trying, which is about sixteen letters to the inch.
const PLACE_LEAST: i32 = 30;
/// The narrowest that is easy to hit.
const PLACE_EASY: i32 = 38;
/// From line to line, in tenths of the width of a place.
const LEADING: i32 = 23;
const CLOSE_LEADING: i32 = 21;

const fn units(mark: char) -> i32 {
    if mark.is_ascii_alphabetic() {
        LETTER
    } else if mark == ' ' {
        SPACE
    } else {
        MARK
    }
}

/// Breaks a quotation between words into lines of at most `room` units. A
/// word wider than that keeps a line to itself, and the caller sets the
/// letters narrower until it fits.
fn broken(text: &str, room: i32) -> Vec<&str> {
    let mut lines = Vec::new();
    let (mut start, mut end, mut used) = (0, 0, 0);
    let mut place = 0;
    for word in text.split(' ') {
        let width: i32 = word.chars().map(units).sum();
        if used > 0 && used + SPACE + width > room {
            lines.push(&text[start..end]);
            start = place;
            used = 0;
        }
        used += width + if used > 0 { SPACE } else { 0 };
        end = place + word.len();
        place = end + 1;
    }
    lines.push(&text[start..end]);
    lines
}

/// Where the letters and marks of a quotation stand.
#[derive(Clone, Debug)]
pub struct Plan {
    pub width: i32,
    pub height: i32,
    /// The places of the letters, in reading order.
    pub places: Vec<Place>,
    marks: Vec<(char, Place)>,
    capital: i32,
}

impl Plan {
    /// Sets the letters as wide as the room under them lets them be, and
    /// spreads the lines over what is left. Only a quotation that would come
    /// out too small for a finger that way has its lines set closer.
    pub fn new(metrics: &DisplayMetrics, width: i32, room: i32, text: &str) -> Self {
        let open = Self::fitted(metrics, (width, room), text, LEADING);
        if open.places[0].width >= metrics.tenth_mm(PLACE_EASY) {
            return open;
        }
        let close = Self::fitted(metrics, (width, room), text, CLOSE_LEADING);
        if close.places[0].width > open.places[0].width {
            close
        } else {
            open
        }
    }

    fn fitted(
        metrics: &DisplayMetrics,
        (width, room): (i32, i32),
        text: &str,
        leading: i32,
    ) -> Self {
        // The least from the top of one line of letters to the top of the
        // next, in proportion to the width: the letter, its rule, the code
        // letter, and clear paper.
        let least_line = |letter: i32| letter * leading / 10;
        let most = metrics.tenth_mm(PLACE_MOST);
        let least = metrics.tenth_mm(PLACE_LEAST).max(8);
        let step = metrics.tenth_mm(1).max(1);
        let mut letter = most;
        loop {
            let across = width * LETTER / letter;
            let lines = broken(text, across);
            let count = lines.len() as i32;
            let fits = count * least_line(letter) <= room
                && lines
                    .iter()
                    .all(|line| line.chars().map(units).sum::<i32>() <= across);
            if fits || letter - step < least {
                let line = (room / count).clamp(least_line(letter), letter * 27 / 10);
                return Self::set(width, letter, line, &lines);
            }
            letter -= step;
        }
    }

    fn set(width: i32, letter: i32, line: i32, lines: &[&str]) -> Self {
        let (mut places, mut marks) = (Vec::new(), Vec::new());
        for (row, text) in lines.iter().enumerate() {
            let mut at = 0;
            for mark in text.chars() {
                let next = at + units(mark);
                let left = at * letter / LETTER;
                let place = Place {
                    left,
                    top: row as i32 * line,
                    width: next * letter / LETTER - left,
                    height: line,
                };
                if mark.is_ascii_alphabetic() {
                    places.push(place);
                } else if mark != ' ' {
                    marks.push((mark, place));
                }
                at = next;
            }
        }
        Self {
            width,
            height: lines.len() as i32 * line,
            places,
            marks,
            capital: letter * 64 / 100,
        }
    }
}

/// What the page has to show over and under the rules.
pub struct Page<'a> {
    pub quote: &'a Quote,
    pub guesses: &'a [Option<usize>; 26],
    pub at: usize,
    /// Code letters whose guess has been marked wrong.
    pub struck: &'a [bool; 26],
}

pub fn draw(plan: &Plan, page: &Page<'_>) -> Canvas {
    let mut canvas = Canvas::new(plan.width, plan.height);
    let tall = plan.capital;
    let mut guess_type = Type::new(Style::BookHeavy, tall);
    let mut code_type = Type::new(Style::Plain, tall * 7 / 10);
    let pen = (tall / 14).max(2);
    let coded = page.quote.coded();
    let current = coded.get(page.at).copied();
    // From the top of a line to its letter, its rule and its code letter. The
    // letter stands close over the rule, as handwriting would.
    let above = tall * 28 / 100;
    let line = above + tall * 122 / 100;
    let below = line + tall * 38 / 100;
    let foot = below + code_type.capital + above;
    for (index, (place, code)) in plan.places.iter().zip(&coded).enumerate() {
        let chosen = index == page.at;
        let left = place.left;
        if chosen {
            canvas.bar(Place::new(left, place.top, place.width, line + pen), INK);
        } else if current == Some(*code) {
            canvas.bar(Place::new(left, place.top, place.width, foot), SAME);
        }
        let inset = (place.width / 12).max(1);
        let rule = Place::new(left + inset, place.top + line, place.width - inset * 2, pen);
        canvas.bar(rule, if chosen { INK } else { RULE });
        let ink = if chosen { PAPER } else { INK };
        if let Some(guess) = page.guesses[*code] {
            let cell = Place::new(left, place.top + above, place.width, tall);
            guess_type.centred(&mut canvas, capital(guess), cell, ink);
            if page.struck[*code] {
                let top = cell.top + (tall - pen) / 2;
                canvas.bar(Place::new(left, top, place.width, pen + 2), ink);
            }
        }
        let cell = Place::new(left, place.top + below, place.width, code_type.capital);
        code_type.centred(&mut canvas, capital(*code), cell, INK);
    }
    for (mark, place) in &plan.marks {
        let (mark, top) = match mark {
            '\'' => ('\u{2019}', above),
            // Stops and commas stand on the rule. At the foot of the letters,
            // with no letter there yet, they would hang in the air.
            '.' | ',' | ';' | ':' => (*mark, line + pen - tall),
            _ => (*mark, above),
        };
        let cell = Place::new(place.left, place.top + top, place.width, tall);
        guess_type.centred(&mut canvas, mark, cell, INK);
    }
    canvas
}

/// The alphabet in rows of nine, so that a key is as wide as a finger.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Keys {
    pub width: i32,
    pub height: i32,
    key: (i32, i32),
    gap: i32,
}

const KEY_COLUMNS: i32 = 9;

impl Keys {
    pub fn new(metrics: &DisplayMetrics, width: i32) -> Self {
        let gap = metrics.tenth_mm(9);
        let wide = (width - gap * (KEY_COLUMNS - 1)) / KEY_COLUMNS;
        let tall = wide.min(metrics.tenth_mm(88));
        Self {
            width,
            // Clear paper over the bar at the foot.
            height: tall * 3 + gap * 4,
            key: (wide, tall),
            gap,
        }
    }

    pub fn place(&self, letter: usize) -> Place {
        let letter = letter as i32;
        let (wide, tall) = self.key;
        // What the division left over is shared out, so that the last key
        // ends where the page does.
        let step = (self.width - wide) * (letter % KEY_COLUMNS) / (KEY_COLUMNS - 1);
        Place::new(step, letter / KEY_COLUMNS * (tall + self.gap), wide, tall)
    }

    /// A letter already used goes faint, and can still be tapped. The one in
    /// the chosen place is black.
    pub fn draw(&self, guesses: &[Option<usize>; 26], chosen: Option<usize>) -> Canvas {
        let mut canvas = Canvas::new(self.width, self.height);
        let (_, tall) = self.key;
        let mut heavy = Type::new(Style::BookHeavy, tall * 42 / 100);
        let mut light = Type::new(Style::Book, tall * 42 / 100);
        for letter in 0..26 {
            let place = self.place(letter);
            let radius = tall / 12;
            if chosen == Some(letter) {
                canvas.block(place, radius, 3, INK, INK);
                heavy.centred(&mut canvas, capital(letter), place, PAPER);
            } else if guesses.contains(&Some(letter)) {
                canvas.block(place, radius, 1, HAIR, PAPER);
                light.centred(&mut canvas, capital(letter), place, HAIR);
            } else {
                canvas.block(place, radius, 3, INK, PAPER);
                heavy.centred(&mut canvas, capital(letter), place, INK);
            }
        }
        canvas
    }
}

/// The code letters of a quotation, commonest first, in two columns: the
/// letter, a bar as long as its count, the count, and what it is taken for.
pub struct Counts {
    pub width: i32,
    pub height: i32,
    /// The code letters and their places, in the order they are listed.
    pub lines: Vec<(usize, Place)>,
}

impl Counts {
    pub fn new(metrics: &DisplayMetrics, width: i32, room: i32, quote: &Quote) -> Self {
        let counts = quote.counts();
        let mut codes: Vec<usize> = (0..26).filter(|code| counts[*code] > 0).collect();
        codes.sort_by_key(|code| (std::cmp::Reverse(counts[*code]), *code));
        let rows = (codes.len() as i32 + 1) / 2;
        let line = (room / rows.max(1)).min(metrics.tenth_mm(105));
        let gap = metrics.tenth_mm(50);
        let column = (width - gap) / 2;
        let lines = codes
            .into_iter()
            .zip(0..)
            .map(|(code, index)| {
                let place = Place {
                    left: index / rows * (column + gap),
                    top: index % rows * line,
                    width: column,
                    height: line,
                };
                (code, place)
            })
            .collect();
        Self {
            width,
            height: rows * line,
            lines,
        }
    }

    pub fn draw(&self, quote: &Quote, guesses: &[Option<usize>; 26]) -> Canvas {
        let mut canvas = Canvas::new(self.width, self.height);
        let counts = quote.counts();
        let most = counts.iter().copied().max().unwrap_or(1).max(1) as i32;
        let Some((_, first)) = self.lines.first() else {
            return canvas;
        };
        let tall = (first.height * 38 / 100).min(first.width / 14);
        let mut plain = Type::new(Style::Plain, tall);
        let mut number = Type::new(Style::Book, tall * 9 / 10);
        let mut heavy = Type::new(Style::BookHeavy, tall * 11 / 10);
        for (code, place) in &self.lines {
            let count = counts[*code];
            let part = |hundredths: i32| place.width * hundredths / 100;
            let cell = |left: i32, width: i32| {
                Place::new(
                    place.left + part(left),
                    place.top,
                    part(width),
                    place.height,
                )
            };
            plain.centred(&mut canvas, capital(*code), cell(0, 9), INK);
            let thick = tall * 6 / 10;
            canvas.bar(
                Place::new(
                    place.left + part(13),
                    place.top + (place.height - thick) / 2,
                    (part(50) * count as i32 / most).max(2),
                    thick,
                ),
                RULE,
            );
            number.write_to(
                &mut canvas,
                &count.to_string(),
                place.left + part(78),
                place.top + (place.height - number_height(tall)) / 2,
                INK,
            );
            // The rule the letter goes on, as in the code.
            let line = Place::new(
                place.left + part(85),
                place.top + (place.height + tall * 14 / 10) / 2,
                part(15),
                2,
            );
            canvas.bar(line, HAIR);
            if let Some(guess) = guesses[*code] {
                heavy.centred(&mut canvas, capital(guess), cell(85, 15), INK);
            }
        }
        canvas
    }
}

const fn number_height(tall: i32) -> i32 {
    tall * 9 / 10
}

/// The finished quotation set as a page of its own: a heavy rule and a light
/// one, the words in the largest reading type there is room for, and under
/// them who wrote them and where.
pub fn finished(metrics: &DisplayMetrics, (width, height): (i32, i32), quote: &Quote) -> Canvas {
    let mm = |tenths: i32| metrics.tenth_mm(tenths);
    let mut canvas = Canvas::new(width, height);
    canvas.bar(Place::new(0, mm(20), width, 5), INK);
    canvas.bar(Place::new(0, mm(20) + 9, width, 1), INK);

    let small = |tenths: i32| mm(tenths * metrics.text_scale.percent().min(130) / 100);
    let author = Type::fitted(Style::BookHeavy, small(25), &quote.author, width);
    let mut work = Type::new(Style::BookItalic, small(22));
    // A translator is named on a line of his own.
    let translated = quote
        .date
        .starts_with(|first: char| first.is_ascii_alphabetic());
    let title = quote.work.replace('\'', "\u{2019}");
    let source = if translated {
        format!("{title}\n{}", quote.date)
    } else {
        format!("{title}, {}", quote.date)
    };
    let source: Vec<String> = source
        .split('\n')
        .flat_map(|line| work.wrapped(line, width))
        .collect();
    let leading = work.capital * 9 / 4;
    let credit = author.capital + mm(16) + source.len() as i32 * leading;

    // A capital of four millimetres is display type. Under one and a half it
    // is smaller than the reader's own, and there is no use going on.
    let text = format!("\u{201c}{}\u{201d}", quote.text.replace('\'', "\u{2019}"));
    let head = mm(20) + mm(34);
    let gap = mm(84);
    let room = height - head - gap - credit;
    let mut tenths = 43;
    let (mut letters, lines) = loop {
        let letters = Type::new(Style::Book, mm(tenths));
        // The opening mark hangs in the margin, so the letters stand straight
        // under one another.
        let hang = letters.width("\u{201c}");
        let lines = letters.wrapped(&text, width - hang);
        let widest = lines.iter().map(|line| letters.width(line)).max();
        let fits = lines.len() as i32 * letters.capital * 9 / 4 <= room
            && widest.is_some_and(|widest| widest <= width);
        if fits || tenths <= 15 {
            break (letters, lines);
        }
        tenths -= 1;
    };
    let line = letters.capital * 9 / 4;
    let hang = letters.width("\u{201c}");
    // What is left over goes above and below, more of it below.
    let spare = (room - lines.len() as i32 * line).max(0);
    let mut top = head + spare * 38 / 100;
    for (row, words) in lines.iter().enumerate() {
        let left = if row == 0 { 0 } else { hang };
        letters.write(&mut canvas, words, left, top, INK);
        top += line;
    }
    top += gap - (line - letters.capital);
    canvas.bar(Place::new(hang, top - mm(30), mm(120), 2), INK);
    let mut author = author;
    author.write(&mut canvas, &quote.author, hang, top, INK);
    top += author.capital + mm(16);
    for words in &source {
        work.write(&mut canvas, words, hang, top, INK);
        top += leading;
    }
    canvas
}

/// The list of cryptograms, a part of it at a time: what each is from, and
/// how far it has got. A solved one gives its title.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Contents {
    pub width: i32,
    pub height: i32,
    head: i32,
    line: i32,
    rows: i32,
    capital: i32,
}

const COLUMNS: i32 = 2;

impl Contents {
    pub fn new(metrics: &DisplayMetrics, width: i32, room: i32) -> Self {
        let mm = |tenths: i32| metrics.tenth_mm(tenths);
        let scale = metrics.text_scale.percent().min(125);
        // The widest clue there is has to go beside its number.
        let column = width / COLUMNS - mm(80) * scale / 100;
        let widest = "A detective story, 1892";
        let capital = Type::fitted(Style::Book, mm(20 * scale / 100), widest, column).capital;
        let head = mm(105);
        let rows = ((room - head) / (capital * 43 / 10)).max(1);
        Self {
            width,
            height: room,
            head,
            line: (room - head) / rows,
            rows,
            capital,
        }
    }

    /// How many cryptograms are on a page.
    pub fn count(&self) -> usize {
        usize::try_from(self.rows * COLUMNS).unwrap_or(1)
    }

    /// The heading a part of the list is opened by.
    pub fn tab(&self, part: usize) -> Place {
        let wide = self.width / PARTS.len() as i32;
        Place::new(part as i32 * wide, 0, wide, self.head * 8 / 10)
    }

    pub fn place(&self, slot: usize) -> Place {
        let slot = slot as i32;
        let gap = self.capital * 2;
        let column = (self.width - gap) / COLUMNS;
        Place::new(
            slot / self.rows * (column + gap),
            self.head + slot % self.rows * self.line,
            column,
            self.line,
        )
    }

    pub fn draw(&self, quotes: &[Quote], games: &[Progress], part: &Part, first: usize) -> Canvas {
        let mut canvas = Canvas::new(self.width, self.height);
        let small = self.capital * 8 / 10;
        let mut number = Type::new(Style::BookHeavy, small);
        let mut quiet = Type::new(Style::Book, small);
        let mut book = Type::new(Style::Book, self.capital);
        let mut italic = Type::new(Style::BookItalic, self.capital);

        let mut heavy = Type::new(Style::BookHeavy, self.capital * 12 / 10);
        let mut light = Type::new(Style::Book, self.capital * 12 / 10);
        let foot = self.tab(0).foot();
        canvas.bar(Place::new(0, foot, self.width, 1), INK);
        for (index, name) in PARTS.iter().enumerate() {
            let place = self.tab(index);
            let across = (place.left, place.width);
            let top = place.top + (place.height - heavy.capital) / 2;
            if index == part.index {
                heavy.write_mid(&mut canvas, name, across, top, INK);
                canvas.bar(Place::new(place.left, foot - 5, place.width, 6), INK);
            } else {
                light.write_mid(&mut canvas, name, across, top, QUIET);
            }
        }

        let indent = number.width("000") + self.capital * 6 / 10;
        for (slot, index) in (first..part.end.min(first + self.count())).enumerate() {
            let place = self.place(slot);
            let (quote, game) = (&quotes[index], &games[index]);
            let left = place.left + indent;
            let wide = place.width - indent;
            let top = place.top + self.capital * 11 / 10;
            let digits = (index + 1).to_string();
            // Both sit on one baseline, though one is smaller.
            let lower = top + self.capital - small;
            number.write(&mut canvas, &digits, place.left, lower, INK);
            let below = top + self.capital * 17 / 10;
            if game.solved_once {
                let title = italic.clipped(&quote.work.replace('\'', "\u{2019}"), wide);
                italic.write(&mut canvas, &title, left, top, INK);
                let author = quiet.clipped(&quote.author, wide);
                quiet.write(&mut canvas, &author, left, below, QUIET);
            } else {
                book.write(
                    &mut canvas,
                    &quote.clue().replace('\'', "\u{2019}"),
                    left,
                    top,
                    INK,
                );
                let letters = format!("{} letters", quote.letters().count());
                quiet.write(&mut canvas, &letters, left, below, QUIET);
            }
            let line = place.foot() - 3;
            canvas.bar(Place::new(place.left, line, place.width, 1), HAIR);
            let codes = quote.counts().iter().filter(|count| **count > 0).count() as i32;
            let filled = if game.solved_once {
                codes
            } else {
                game.guesses.iter().flatten().count() as i32
            };
            let done = place.width * filled / codes.max(1);
            canvas.bar(Place::new(place.left, line - 2, done, 5), INK);
        }
        canvas
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quotes::all;
    use kobo_sdk::CLARA_BW_METRICS;

    #[test]
    fn lines_break_between_words_and_lose_nothing() {
        for quote in all() {
            for room in [170, 200, 240] {
                let lines = broken(&quote.text, room);
                assert_eq!(lines.join(" "), quote.text);
                for line in lines {
                    let width: i32 = line.chars().map(units).sum();
                    assert!(width <= room || !line.contains(' '), "{line}");
                }
            }
        }
    }

    #[test]
    fn every_letter_has_a_place_inside_the_picture_and_no_two_share_one() {
        let metrics = CLARA_BW_METRICS;
        for quote in all() {
            let plan = Plan::new(
                &metrics,
                metrics.content_width(),
                metrics.tenth_mm(560),
                &quote.text,
            );
            assert_eq!(plan.places.len(), quote.letters().count());
            for place in &plan.places {
                assert!(place.left >= 0 && place.left + place.width <= plan.width);
                assert!(place.top + place.height <= plan.height);
            }
            for pair in plan.places.windows(2) {
                assert!(
                    pair[1].top > pair[0].top || pair[1].left >= pair[0].left + pair[0].width,
                    "{}",
                    quote.text
                );
            }
        }
    }

    #[test]
    fn the_longest_quotation_still_fits_over_the_letters() {
        let metrics = CLARA_BW_METRICS;
        for quote in all() {
            let room = metrics.tenth_mm(560);
            let plan = Plan::new(&metrics, metrics.content_width(), room, &quote.text);
            assert!(plan.height <= room, "{}", quote.text);
            assert!(
                plan.places[0].width >= metrics.tenth_mm(38),
                "{}: {}",
                quote.text,
                plan.places[0].width
            );
        }
    }

    #[test]
    fn the_counts_list_every_code_letter_once_with_the_commonest_first() {
        let metrics = CLARA_BW_METRICS;
        let quote = &all()[0];
        let counts = Counts::new(&metrics, 978, 1000, quote);
        let numbers = quote.counts();
        assert_eq!(
            counts.lines.len(),
            numbers.iter().filter(|count| **count > 0).count()
        );
        for pair in counts.lines.windows(2) {
            assert!(numbers[pair[0].0] >= numbers[pair[1].0]);
        }
        assert!(counts.height <= 1000);
    }

    #[test]
    fn the_finished_quotation_leaves_the_foot_of_its_page_bare() {
        let metrics = CLARA_BW_METRICS;
        for quote in all() {
            let height = metrics.tenth_mm(900);
            let canvas = finished(&metrics, (978, height), quote);
            let last = canvas.pixels.iter().rposition(|grey| *grey != PAPER);
            let last = last.unwrap() / canvas.width;
            assert!(last as i32 + 10 < height, "{}", quote.text);
            let letters = Type::new(Style::Book, metrics.tenth_mm(15));
            for word in quote.text.split(' ') {
                assert!(letters.width(word) <= 978, "{word}");
            }
        }
    }
}
