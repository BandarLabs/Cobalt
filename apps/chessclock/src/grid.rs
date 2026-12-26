//! The clocks to choose from, each a plate with its numbers on it.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::similar_names,
    reason = "places on a panel a few thousand pixels wide, across and down"
)]

use crate::face::{Area, Tools};
use crate::ink::{rounded, Canvas, Frame, INK, PAPER};
use crate::letters::{Anchor, Style};
use crate::numerals::{width, Setting};

/// What is written on one plate. No numbers make it the plate for a new
/// clock.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Plate {
    pub numbers: String,
    pub name: String,
}

/// The tallest a plate may be for its width.
const SHAPE: f32 = 0.86;

/// The plates' places in a picture of this size, `columns` to a row.
pub fn places(count: usize, columns: usize, (w, h): (i32, i32), unit: f32) -> Vec<Area> {
    let gap = (2.4 * unit) as i32;
    let rows = count.div_ceil(columns).max(1) as i32;
    let columns = columns as i32;
    let wide = (w - gap * (columns - 1)) / columns;
    let tall = ((h - gap * (rows - 1)) / rows).min((wide as f32 * SHAPE) as i32);
    (0..count as i32)
        .map(|at| Area {
            x: at % columns * (wide + gap),
            y: at / columns * (tall + gap),
            width: wide,
            height: tall,
        })
        .collect()
}

/// How tall the picture has to be to hold them.
pub fn tall(places: &[Area]) -> i32 {
    places.last().map_or(1, |last| last.y + last.height)
}

/// Draws the plates `wanted` answers for, over whatever stood in their places.
pub fn draw(
    tools: &Tools,
    canvas: &mut Canvas,
    plates: &[Plate],
    places: &[Area],
    chosen: Option<usize>,
    unit: f32,
    wanted: impl Fn(usize) -> bool,
) {
    for (at, (plate, area)) in plates.iter().zip(places).enumerate() {
        if !wanted(at) {
            continue;
        }
        let frame = Frame::upright(area.x, area.y, area.width, area.height);
        let (w, h) = (area.width as f32, area.height as f32);
        canvas.rect(&frame, (0.0, 0.0), (w, h), PAPER);
        let is_chosen = chosen == Some(at);
        let (ground, ink) = if is_chosen {
            (INK, PAPER)
        } else {
            (PAPER, INK)
        };
        let corner = 2.2 * unit;
        canvas.fill(&frame, &[rounded((0.0, 0.0), (w, h), corner)], INK);
        let edge = 0.32 * unit;
        canvas.fill(
            &frame,
            &[rounded(
                (edge, edge),
                (w - edge * 2.0, h - edge * 2.0),
                corner - edge,
            )],
            ground,
        );
        let words = (h * 0.17).clamp(3.3 * unit, 4.6 * unit);
        let foot = h - words * 0.72;
        let room = foot - words * 0.95;
        let wide = w - 5.0 * unit;
        let numbers = if plate.numbers.is_empty() {
            "+"
        } else {
            &plate.numbers
        };
        let size = (wide / width(numbers, Setting::Close))
            .min(room * 0.68)
            .min(15.0 * unit);
        tools.numerals.draw(
            canvas,
            &frame,
            numbers,
            Setting::Close,
            (w / 2.0, (room - size) / 2.0 + words * 0.12),
            size,
            ink,
        );
        tools.letters.set(
            canvas,
            &frame,
            &plate.name,
            (words, Style::Slanted),
            Anchor::Middle,
            (w / 2.0, foot),
            wide,
            ink,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::face::Tools;

    #[test]
    fn choosing_another_plate_leaves_the_picture_a_fresh_drawing_would_be() {
        let tools = Tools::open().expect("the faces open");
        let plates: Vec<Plate> = ["1+0", "10+5", "40/90+30", "5+3\u{d7}20"]
            .iter()
            .map(|numbers| Plate {
                numbers: (*numbers).to_owned(),
                name: "Rapid".to_owned(),
            })
            .collect();
        let unit = 11.8;
        let spots = places(plates.len(), 3, (978, 800), unit);
        let size = (978, tall(&spots));
        let fresh = |chosen| {
            let mut canvas = Canvas::new(size.0, size.1, true);
            draw(&tools, &mut canvas, &plates, &spots, chosen, unit, |_| true);
            canvas
        };
        let mut canvas = fresh(Some(1));
        draw(&tools, &mut canvas, &plates, &spots, Some(2), unit, |at| {
            at == 1 || at == 2
        });
        assert!(canvas.pixels() == fresh(Some(2)).pixels());
    }
}
