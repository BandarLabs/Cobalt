//! The time each move took, drawn as one bar for a move: White's above the
//! line and Black's below it.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::similar_names,
    reason = "places on a page, across and down, and a few hundred moves"
)]

use crate::face::Tools;
use crate::ink::{Canvas, Frame, INK, PAPER};
use crate::letters::{Anchor, Style};
use crate::presets::length;
use crate::timing::Player;

/// A line across the chart is one of these lengths of time, the first that
/// is at least half of the longest move.
const STEPS: [u64; 14] = [
    1, 2, 5, 10, 20, 30, 60, 120, 300, 600, 900, 1_800, 3_600, 7_200,
];

fn step(longest: u64) -> u64 {
    STEPS
        .into_iter()
        .map(|seconds| seconds * 1_000)
        .find(|step| step * 2 >= longest)
        .unwrap_or(4 * 3_600_000)
}

/// Draws the turns of a game in a picture of this size.
pub fn draw(
    tools: &Tools,
    turns: &[(Player, u64)],
    names: [&str; 2],
    (width, height): (i32, i32),
    unit: f32,
) -> Canvas {
    let mut canvas = Canvas::new(width, height, true);
    let whole = Frame::upright(0, 0, width, height);
    let (w, h) = (width as f32, height as f32);
    let words = 3.7 * unit;
    let small = 3.1 * unit;
    let line = (0.16 * unit).max(1.0);
    let head = words * 1.45;
    let foot = h - words * 1.55;
    let middle = (head + foot) / 2.0;
    let tall = (foot - head) / 2.0;
    let of = |player: Player| {
        turns
            .iter()
            .filter(move |turn| turn.0 == player)
            .map(|turn| turn.1)
    };
    let longest = turns.iter().map(|turn| turn.1).max().unwrap_or(0).max(500);
    let moves = of(Player::White)
        .count()
        .max(of(Player::Black).count())
        .max(1);

    for (player, y) in [
        (Player::White, words * 0.8),
        (Player::Black, h - words * 0.25),
    ] {
        tools.letters.set(
            &mut canvas,
            &whole,
            names[player.index()],
            (words, Style::Heavy),
            Anchor::Left,
            (0.0, y),
            w * 0.6,
            INK,
        );
    }

    // One line on each side, with the time it stands for written over it.
    let step = step(longest);
    let reach = tall * step as f32 / longest as f32;
    let label = length(step);
    let clear = tools.letters.width(&label, small, Style::Slanted) + 2.0 * unit;
    let room = w - clear;
    if step <= longest {
        for side in [-1.0, 1.0] {
            let y = middle + side * reach;
            let mut x = 0.0;
            while x < room {
                canvas.rect(&whole, (x, y - line / 2.0), (line * 2.0, line), INK);
                x += line * 6.0;
            }
            tools.letters.set(
                &mut canvas,
                &whole,
                &label,
                (small, Style::Slanted),
                Anchor::Right,
                (w, y + small * 0.3),
                clear,
                INK,
            );
        }
    }

    let slot = (room / moves as f32).min(5.0 * unit);
    let thick = if slot > 4.0 {
        (slot * 0.68).max(2.0)
    } else {
        slot
    };
    let edge = (0.22 * unit).max(1.0);
    for player in Player::BOTH {
        for (at, spent) in of(player).enumerate() {
            let x = (at as f32 * slot + (slot - thick) / 2.0).round();
            let tall = (tall * spent as f32 / longest as f32).max(line * 2.0);
            let top = if player == Player::White {
                middle - tall
            } else {
                middle
            };
            canvas.rect(&whole, (x, top), (thick, tall), INK);
            // White's bars are hollow where there is room to see that.
            if player == Player::White && thick > edge * 3.0 && tall > edge * 2.0 {
                canvas.rect(
                    &whole,
                    (x + edge, top + edge),
                    (thick - edge * 2.0, tall - edge),
                    PAPER,
                );
            }
        }
    }
    canvas.rect(&whole, (0.0, middle - line), (room, line * 2.0), INK);
    canvas
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_across_is_a_round_time_no_longer_than_twice_too_short() {
        assert_eq!(step(500), 1_000);
        assert_eq!(step(45_000), 30_000);
        assert_eq!(step(61_000), 60_000);
        for longest in (1_000..9_000_000).step_by(7_919) {
            assert!(step(longest) * 2 >= longest);
        }
    }

    #[test]
    fn a_long_game_and_an_empty_one_stay_on_the_page() {
        let tools = Tools::open().expect("the fonts every reader has");
        let long: Vec<_> = (0..700)
            .map(|at| {
                let player = Player::BOTH[at as usize % 2];
                (player, 1_000 + at * 7_001 % 90_000)
            })
            .collect();
        for turns in [&long[..], &long[..3], &[]] {
            let chart = draw(&tools, turns, ["White", "Black"], (900, 500), 11.8);
            assert_eq!(chart.pixels().len(), 900 * 500);
        }
    }
}
