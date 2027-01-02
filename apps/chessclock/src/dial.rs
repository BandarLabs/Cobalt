//! A clock face with hands and a flag.
//!
//! The hands are set as they are on a club clock, so that both reach twelve
//! at the moment the time is gone. The flag hangs beside the twelve. In the
//! last three minutes the long hand lifts it, and it falls when the hand
//! gets there.

#![allow(
    clippy::cast_precision_loss,
    reason = "a time of a few hours in a drawing a few hundred pixels wide"
)]

use crate::ink::{Canvas, Frame, Outline, Point, INK, PAPER};
use crate::numerals::{Numerals, Setting};
use std::f32::consts::PI;

const HOUR: u64 = 3_600_000;
/// How long before the end the long hand reaches the flag.
const LIFTS: u64 = 180_000;

/// A point at `far` from `centre`, `angle` clockwise from twelve.
fn polar((x, y): Point, angle: f32, far: f32) -> Point {
    (x + angle.sin() * far, y - angle.cos() * far)
}

/// Corners given along a line from `centre` and across it.
fn along(centre: Point, angle: f32, corners: &[Point]) -> Outline {
    corners
        .iter()
        .map(|&(far, across)| {
            let (x, y) = polar(centre, angle, far);
            (x + angle.cos() * across, y + angle.sin() * across)
        })
        .collect()
}

/// A hand with a ring near its point, `reach` long.
fn hand(
    canvas: &mut Canvas,
    frame: &Frame,
    centre: Point,
    angle: f32,
    (reach, thick, ring_at, ring): (f32, f32, f32, f32),
) {
    let tail = -reach * 0.2;
    canvas.fill(
        frame,
        &[along(
            centre,
            angle,
            &[
                (tail, -thick * 0.8),
                (ring_at, -thick * 0.5),
                (ring_at, thick * 0.5),
                (tail, thick * 0.8),
            ],
        )],
        INK,
    );
    canvas.fill(
        frame,
        &[along(
            centre,
            angle,
            &[
                (ring_at + ring * 0.72, -ring * 0.6),
                (reach, 0.0),
                (ring_at + ring * 0.72, ring * 0.6),
            ],
        )],
        INK,
    );
    canvas.disc(frame, polar(centre, angle, ring_at), ring, INK);
    canvas.disc(frame, polar(centre, angle, ring_at), ring * 0.54, PAPER);
}

/// The angle of the long hand and of the short one with `left` to go.
fn hands(left: u64) -> (f32, f32) {
    let turn = |of: u64| -((left % of) as f32 / of as f32) * 2.0 * PI;
    (turn(HOUR), turn(12 * HOUR))
}

/// How far the flag is lifted, from 0 hanging to 1 level.
fn lift(left: u64) -> f32 {
    if left == 0 || left >= LIFTS {
        0.0
    } else {
        1.0 - left as f32 / LIFTS as f32
    }
}

/// Draws the whole dial. It is white in every state of the clock, so when
/// the turn passes only what is round it changes.
pub fn draw(
    canvas: &mut Canvas,
    frame: &Frame,
    numerals: &Numerals,
    centre: Point,
    radius: f32,
    left: u64,
) {
    let r = radius;
    canvas.disc(frame, centre, r, PAPER);
    canvas.ring(frame, centre, r * 0.985, r * 0.045, INK);
    let line = (r * 0.011).max(2.0);
    canvas.ring(frame, centre, r * 0.918, line, INK);
    canvas.ring(frame, centre, r * 0.868, line, INK);
    for minute in 0..60_u8 {
        let half = r * if minute % 5 == 0 { 0.022 } else { 0.0075 };
        canvas.fill(
            frame,
            &[along(
                centre,
                f32::from(minute) / 30.0 * PI,
                &[
                    (r * 0.862, -half),
                    (r * 0.914, -half),
                    (r * 0.914, half),
                    (r * 0.862, half),
                ],
            )],
            INK,
        );
    }
    let tall = r * 0.22;
    for hour in 1..=12_u8 {
        let (x, y) = polar(centre, f32::from(hour) / 6.0 * PI, r * 0.71);
        numerals.draw(
            canvas,
            frame,
            &hour.to_string(),
            Setting::Close,
            (x, y - tall / 2.0),
            tall,
            INK,
        );
    }
    flag(canvas, frame, centre, r, lift(left));
    let (long, short) = hands(left);
    hand(
        canvas,
        frame,
        centre,
        short,
        (r * 0.56, r * 0.052, r * 0.36, r * 0.072),
    );
    hand(
        canvas,
        frame,
        centre,
        long,
        (r * 0.85, r * 0.044, r * 0.6, r * 0.06),
    );
    canvas.disc(frame, centre, r * 0.055, INK);
    canvas.disc(frame, centre, r * 0.018, PAPER);
}

/// A pennant on a pin between the eleven and the twelve.
fn flag(canvas: &mut Canvas, frame: &Frame, centre: Point, r: f32, lifted: f32) {
    let pin = polar(centre, -0.262, r * 0.79);
    // Hanging, it points down. The hand comes from the left and pushes it up
    // to the right.
    let angle = PI - lifted * PI * 0.5;
    let long = r * 0.21;
    let half = r * 0.055;
    let edge = r * 0.016;
    let pennant = |grow: f32| {
        along(
            pin,
            angle,
            &[
                (-grow, -half - grow),
                (long + grow * 3.0, 0.0),
                (-grow, half + grow),
            ],
        )
    };
    canvas.fill(frame, &[pennant(edge)], PAPER);
    canvas.fill(frame, &[pennant(0.0)], INK);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_hands_reach_twelve_as_the_time_runs_out() {
        for left in [2 * HOUR, 90 * 60_000, 60_000, 1_000] {
            let (long, short) = hands(left);
            assert!(long <= 0.0 && short <= 0.0);
        }
        assert_eq!(hands(0), (0.0, 0.0));
        let (long, _) = hands(15 * 60_000);
        assert!((long + PI / 2.0).abs() < 0.001, "a quarter to twelve");
    }

    #[test]
    fn the_flag_rises_in_the_last_three_minutes_and_falls_at_the_end() {
        assert!(lift(LIFTS) <= f32::EPSILON);
        assert!(lift(60_000) > lift(120_000));
        assert!(lift(1) > 0.99);
        assert!(lift(0) <= f32::EPSILON);
    }
}
