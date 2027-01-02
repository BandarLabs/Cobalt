//! The two pages that are drawn whole: the first one, and the graph of who was
//! ahead.
//!
//! A front page made of rows says what an app is called four times. This one
//! shows the game that is waiting, the next problem, a lesson and an old game
//! as the boards they are. Each part of the picture is a button.

use crate::draw::{self, Kit, Window, GROUND};
use crate::letters::{Canvas, Cut, From};
use crate::rules::{Board, Stone};

const PAPER: u8 = 0xff;
const INK: u8 = 0x00;
const GREY: u8 = 0x55;

/// A board to show small.
#[derive(Clone, Debug)]
pub struct Small {
    pub window: Window,
    pub board: Board,
    pub last: Option<usize>,
}

/// What stands beside the board at the top of the page.
#[derive(Clone, Debug)]
pub struct Lead {
    pub action: &'static str,
    pub small: Small,
    pub title: String,
    pub facts: Vec<String>,
    /// Who has the next move, or nobody.
    pub turn: Option<Stone>,
    pub button: &'static str,
}

#[derive(Clone, Debug)]
pub struct Card {
    pub action: &'static str,
    pub small: Small,
    pub title: &'static str,
    pub fact: String,
}

/// A part of the picture that answers a tap.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Part {
    pub action: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// The first page, `width` by `height`, with type `scale` parts of a hundred
/// larger than usual.
#[allow(
    clippy::too_many_lines,
    reason = "one page set out from the top to the foot"
)]
pub fn home(
    kit: &mut Kit,
    (width, height): (i32, i32),
    scale: i32,
    lead: &Lead,
    cards: &[Card],
) -> (Vec<u8>, Vec<Part>) {
    let mut canvas = Canvas::new(width, height, PAPER);
    let edge = width * 48 / 1000;
    let gap = width * 36 / 1000;
    // Everything is measured by the shorter of what the page has room for.
    let unit = (width * 100 / 1072).min(height * 100 / 1180).max(20);
    let points =
        |points: i32| u32::try_from((points * unit * scale / 10_000).max(12)).unwrap_or(12);
    let tall = |points: u32| i32::try_from(points).unwrap_or(0);

    let rule = (unit * 5 / 100).max(2);
    let title = points(40);
    let small = points(31);
    let count = i32::try_from(cards.len().max(1)).unwrap_or(1);
    let card = (width - 2 * edge - (count - 1) * gap) / count;
    let under = tall(title) * 14 / 10 + tall(small) * 14 / 10 + gap / 3;
    let section = gap * 9 / 10;

    // The cards take their squares; the board above has what is left.
    let card_board = card.min((height * 38 / 100 - under).max(60));
    let foot = card_board + under;
    let room = height - foot - section * 3;
    let side = room.min((width - 2 * edge) * 60 / 100);
    let top = section + (room - side) / 2;

    let mut parts = Vec::new();
    small_board(kit, &mut canvas, (edge, top, side), &lead.small);
    let left = edge + side + gap;
    let across = width - edge - left;
    let mut y = top + tall(points(58));
    for line in kit
        .letters
        .lines(&lead.title, across, points(58), Cut::Strong)
    {
        kit.letters.write(
            &mut canvas,
            &line,
            (left, y),
            From::Left,
            points(58),
            Cut::Strong,
            INK,
        );
        y += tall(points(58)) * 112 / 100;
    }
    y += gap / 3;
    for fact in &lead.facts {
        for line in kit.letters.lines(fact, across, points(33), Cut::Text) {
            kit.letters.write(
                &mut canvas,
                &line,
                (left, y),
                From::Left,
                points(33),
                Cut::Text,
                GREY,
            );
            y += tall(points(33)) * 135 / 100;
        }
    }
    // The button stands on the foot of the board beside it.
    let words = points(36);
    let bar = tall(words) * 23 / 10;
    let at = top + side - bar;
    if at > y - tall(words) / 2 {
        canvas.fill(left, at, across, bar, INK);
        let middle = left + across / 2;
        let mut x = middle;
        if let Some(stone) = lead.turn {
            let stone_size = tall(words) * 11 / 10;
            let whole = kit.letters.width(lead.button, words, Cut::Strong) + stone_size * 14 / 10;
            // A white stone on black stands out by itself, and a black one
            // needs the ring of paper round it.
            let place = (middle - whole / 2 + stone_size / 2, at + bar / 2);
            canvas.disc(place.0 * 10, place.1 * 10, stone_size * 6, PAPER);
            kit.stone(&mut canvas, place, stone_size, stone);
            x += stone_size * 7 / 10;
        }
        kit.letters.centre(
            &mut canvas,
            lead.button,
            (x, at + bar / 2),
            words,
            Cut::Strong,
            PAPER,
        );
    }
    parts.push(Part {
        action: lead.action.to_owned(),
        x: 0,
        y: 0,
        width,
        height: top + side + section / 2,
    });

    let line = height - foot - section;
    canvas.fill(edge, line, width - 2 * edge, (rule / 2).max(1), INK);
    let top = line + section;
    for (card_number, shown) in (0..).zip(cards) {
        let x = edge + card_number * (card + gap);
        small_board(kit, &mut canvas, (x, top, card_board), &shown.small);
        let mut y = top + card_board + tall(title) * 12 / 10;
        kit.letters.write(
            &mut canvas,
            shown.title,
            (x, y),
            From::Left,
            title,
            Cut::Strong,
            INK,
        );
        y += tall(small) * 135 / 100;
        let fact = kit.letters.lines(&shown.fact, card, small, Cut::Text);
        if let Some(line) = fact.first() {
            kit.letters.write(
                &mut canvas,
                line,
                (x, y),
                From::Left,
                small,
                Cut::Text,
                GREY,
            );
        }
        parts.push(Part {
            action: shown.action.to_owned(),
            x: x - gap / 2,
            y: line,
            width: card + gap,
            height: height - line,
        });
    }
    for part in &mut parts {
        part.x = part.x.max(0);
        part.width = part.width.min(width - part.x);
    }
    (canvas.grey, parts)
}

fn small_board(kit: &mut Kit, canvas: &mut Canvas, (x, y, side): (i32, i32, i32), small: &Small) {
    canvas.fill(x, y, side, side, GROUND);
    draw::miniature(
        kit,
        canvas,
        (x, y, side),
        small.window,
        &small.board,
        small.last,
    );
}

/// One board of a page of them.
#[derive(Clone, Debug)]
pub struct Shelved {
    pub action: String,
    pub small: Small,
    pub title: String,
    pub fact: String,
}

/// A page of small boards with a few words under each, and where each of them
/// is.
pub fn shelf(
    kit: &mut Kit,
    (width, height): (i32, i32),
    scale: i32,
    (across, down): (usize, usize),
    boards: &[Shelved],
) -> (Vec<u8>, Vec<Part>) {
    let mut canvas = Canvas::new(width, height, PAPER);
    let unit = (width * 100 / 1072).min(height * 100 / 1160).max(20);
    let points =
        |points: i32| u32::try_from((points * unit * scale / 10_000).max(12)).unwrap_or(12);
    let (across, down) = (i32_of(across), i32_of(down));
    let edge = width * 48 / 1000;
    let gap = width * 36 / 1000;
    let card = (width - 2 * edge - (across - 1) * gap) / across;
    let cell = height / down;
    let (title, text) = (points(31), points(27));
    let lines =
        |points: u32, hundredths: i32| i32::try_from(points).unwrap_or(0) * hundredths / 100;
    let words = lines(title, 125) * 2 + lines(text, 130) + gap / 2;
    // Two boards to a row leave room for the words beside each of them, where
    // the boards can stay large.
    let beside = across == 2;
    let side = if beside {
        (card * 56 / 100).min(cell - gap)
    } else {
        card.min(cell - words)
    }
    .max(40);
    let (indent, column) = if beside {
        (side + gap * 2 / 3, card - side - gap * 2 / 3)
    } else {
        (0, card)
    };
    let mut places = Vec::new();
    for (index, shown) in (0..).zip(boards) {
        let x = edge + index % across * (card + gap);
        let row = index / across * cell + gap / 2;
        let y = if beside {
            row + (cell - gap - side) / 2
        } else {
            row
        };
        small_board(kit, &mut canvas, (x, y, side), &shown.small);
        let mut foot = if beside {
            y + lines(title, 100)
        } else {
            y + side + lines(title, 115)
        };
        let titles = kit.letters.lines(&shown.title, column, title, Cut::Strong);
        let most = if beside { 5 } else { 2 };
        for line in titles.iter().take(most) {
            kit.letters.write(
                &mut canvas,
                line,
                (x + indent, foot),
                From::Left,
                title,
                Cut::Strong,
                INK,
            );
            foot += lines(title, 118);
        }
        let facts = kit.letters.lines(&shown.fact, column, text, Cut::Text);
        for line in facts.iter().take(most / 2) {
            kit.letters.write(
                &mut canvas,
                line,
                (x + indent, foot),
                From::Left,
                text,
                Cut::Text,
                GREY,
            );
            foot += lines(text, 125);
        }
        places.push(Part {
            action: shown.action.clone(),
            x: x - gap / 2,
            y: row - gap / 2,
            width: card + gap,
            height: cell,
        });
    }
    (canvas.grey, places)
}

fn i32_of(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(1)
}

/// Where the graph stands on its page, as parts of a thousand of the width.
const GRAPH_LEFT: i32 = 95;
const GRAPH_RIGHT: i32 = 960;

/// What the graph page is drawn from.
#[derive(Clone, Debug)]
pub struct Graph<'a> {
    pub stops: &'a [usize],
    pub leads: &'a [f32],
    /// Which of the stops is the move being looked at.
    pub here: usize,
    pub small: Small,
    pub title: String,
    pub facts: Vec<String>,
}

/// The graph over the board it is about, `width` by `height`.
#[allow(
    clippy::too_many_lines,
    reason = "one page set out from the top to the foot"
)]
pub fn graph(kit: &mut Kit, (width, height): (i32, i32), scale: i32, shown: &Graph<'_>) -> Vec<u8> {
    let mut canvas = Canvas::new(width, height, PAPER);
    let unit = (width * 100 / 1072).min(height * 100 / 1180).max(20);
    let points =
        |points: i32| u32::try_from((points * unit * scale / 10_000).max(12)).unwrap_or(12);
    let (left, right) = (width * GRAPH_LEFT / 1000, width * GRAPH_RIGHT / 1000);
    let top = height * 3 / 100;
    let tall = height * 36 / 100;
    let middle = top + tall / 2;
    canvas.fill(left, top, right - left, tall, 0xee);

    // The scale is the largest lead, rounded up to ten, and never so small
    // that a point or two looks like a landslide.
    let most = shown
        .leads
        .iter()
        .fold(10.0_f32, |most, lead| most.max(lead.abs()));
    let most = (most / 10.0).ceil() * 10.0;
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "pixels"
    )]
    let up = |lead: f32| middle - (lead / most * (tall / 2) as f32) as i32;
    let last = i32::try_from(shown.stops.len().max(2) - 1).unwrap_or(1);
    let across = |index: usize| left + (right - left) * i32::try_from(index).unwrap_or(0) / last;

    let line = (unit * 4 / 100).max(2);
    for (index, pair) in shown.leads.windows(2).enumerate() {
        let (from, to) = (across(index), across(index + 1));
        for x in from..to {
            #[allow(clippy::cast_precision_loss, reason = "pixels")]
            let along = (x - from) as f32 / (to - from).max(1) as f32;
            let y = up(pair[0] + (pair[1] - pair[0]) * along);
            // Black's lead is filled with ink and White's with paper, each on
            // its own side of the middle.
            if y < middle {
                canvas.fill(x, y, 1, middle - y, 0x44);
            } else {
                canvas.fill(x, middle, 1, y - middle, PAPER);
            }
            canvas.fill(x, y - line / 2, 1, line, INK);
        }
    }
    canvas.fill(left, middle - 1, right - left, 2, INK);
    canvas.fill(left, top, line, tall, INK);
    let label = points(28);
    let ends = [(top, Stone::Black), (top + tall, Stone::White)];
    let stone = i32::try_from(label).unwrap_or(12) * 3 / 2;
    for (y, colour) in ends {
        let y = if y == top {
            y + stone / 2
        } else {
            y - stone / 2
        };
        kit.stone(&mut canvas, (left / 2, y), stone, colour);
    }
    for (y, text) in [(up(most), most), (up(-most), most)] {
        #[allow(clippy::cast_possible_truncation, reason = "a whole number already")]
        let text = format!("{}", text as i32);
        let y = if y < middle {
            y + stone * 14 / 10
        } else {
            y - stone * 14 / 10
        };
        kit.letters
            .centre(&mut canvas, &text, (left / 2, y), label, Cut::Text, GREY);
    }
    kit.letters
        .centre(&mut canvas, "0", (left / 2, middle), label, Cut::Text, GREY);
    let feet = top + tall + i32::try_from(label).unwrap_or(12) * 13 / 10;
    let end = shown.stops.last().copied().unwrap_or(0);
    kit.letters.write(
        &mut canvas,
        "Start",
        (left, feet),
        From::Left,
        label,
        Cut::Text,
        GREY,
    );
    let words = format!("Move {end}");
    kit.letters.write(
        &mut canvas,
        &words,
        (right, feet),
        From::Right,
        label,
        Cut::Text,
        GREY,
    );

    // A line down from the graph to the move the board under it shows.
    let x = across(shown.here);
    canvas.fill(x - line / 2, top, line, tall, INK);
    let spot = unit * 11 / 10;
    if let Some(&lead) = shown.leads.get(shown.here) {
        canvas.disc(x * 10, up(lead) * 10, spot, INK);
        canvas.disc(x * 10, up(lead) * 10, spot * 6 / 10, PAPER);
    }

    let gap = width * 36 / 1000;
    let board_top = feet + gap;
    let side = (height - board_top - gap / 2).min(width * 60 / 100).max(40);
    let edge = width * 48 / 1000;
    small_board(kit, &mut canvas, (edge, board_top, side), &shown.small);
    let x = edge + side + gap;
    let room = width - edge - x;
    let title = points(50);
    let step = |points: u32, hundredths: i32| i32::try_from(points).unwrap_or(0) * hundredths / 100;
    let mut y = board_top + step(title, 90);
    for words in kit.letters.lines(&shown.title, room, title, Cut::Strong) {
        kit.letters.write(
            &mut canvas,
            &words,
            (x, y),
            From::Left,
            title,
            Cut::Strong,
            INK,
        );
        y += step(title, 112);
    }
    let text = points(33);
    y += step(text, 30);
    for fact in &shown.facts {
        for words in kit.letters.lines(fact, room, text, Cut::Text) {
            if y < board_top + side {
                kit.letters.write(
                    &mut canvas,
                    &words,
                    (x, y),
                    From::Left,
                    text,
                    Cut::Text,
                    GREY,
                );
            }
            y += step(text, 135);
        }
        y += step(text, 40);
    }
    canvas.grey
}

/// Which of `count` places along the graph a tap at `x` is nearest to.
pub fn along_graph(x: u32, width: u32, count: usize) -> usize {
    let left = width * GRAPH_LEFT.unsigned_abs() / 1000;
    let long = width * (GRAPH_RIGHT - GRAPH_LEFT).unsigned_abs() / 1000;
    let last = u32::try_from(count.max(1) - 1).unwrap_or(0);
    let place = (x.saturating_sub(left).min(long) * last + long / 2) / long.max(1);
    usize::try_from(place).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tap_on_either_end_of_the_graph_finds_the_first_and_the_last_move() {
        assert_eq!(along_graph(0, 1072, 49), 0);
        assert_eq!(along_graph(1071, 1072, 49), 48);
        assert_eq!(along_graph(300, 1072, 1), 0);
        let middle = along_graph(565, 1072, 49);
        assert!((23..=25).contains(&middle), "{middle}");
    }
}
