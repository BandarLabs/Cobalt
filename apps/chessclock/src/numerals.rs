//! The figures on the clock, drawn for this app.
//!
//! They are narrow and tall, so that a time fills its half of the panel, with
//! heavy upright strokes and thin joins like the figures on an old enamel
//! dial. Every figure has the same width, so a time does not step sideways as
//! it runs. The shapes are described on a grid a thousand high.

#![allow(
    clippy::cast_precision_loss,
    clippy::many_single_char_names,
    clippy::too_many_lines,
    reason = "outlines are points, and a figure is a list of them"
)]

use crate::ink::{bezier, curve, Canvas, Frame, Outline, Point};
use std::f32::consts::PI;

/// The width of every figure, and of the marks between them.
const FIGURE: f32 = 540.0;
const COLON: f32 = 230.0;
const SPACE: f32 = 170.0;
const SLIM: f32 = 420.0;

/// The heavy strokes and the thin ones.
const HEAVY: f32 = 138.0;
const THIN: f32 = 40.0;

type Segment = [Point; 4];

/// An oval with sides a little straighter than a true one has.
fn oval((cx, cy): Point, (rx, ry): Point) -> Outline {
    let (kx, ky) = (0.56, 0.64);
    let corners: [Segment; 4] = [
        [(0.0, -1.0), (kx, -1.0), (1.0, -ky), (1.0, 0.0)],
        [(1.0, 0.0), (1.0, ky), (kx, 1.0), (0.0, 1.0)],
        [(0.0, 1.0), (-kx, 1.0), (-1.0, ky), (-1.0, 0.0)],
        [(-1.0, 0.0), (-1.0, -ky), (-kx, -1.0), (0.0, -1.0)],
    ];
    corners
        .into_iter()
        .flat_map(|[from, a, b, to]| curve(from, a, b, to, 16))
        .map(|(x, y)| (cx + x * rx, cy + y * ry))
        .collect()
}

fn hole(mut outline: Outline) -> Outline {
    outline.reverse();
    outline
}

fn ball(x: f32, y: f32, radius: f32) -> Outline {
    (0..40_u8)
        .map(|step| {
            let angle = f32::from(step) / 20.0 * PI;
            (x + angle.sin() * radius, y - angle.cos() * radius)
        })
        .collect()
}

/// A stroke along a line of curves that swells and thins between the widths
/// given at their ends.
fn stroke(line: &[Segment], widths: &[f32]) -> Outline {
    const STEPS: u8 = 20;
    let (mut one, mut two) = (Vec::new(), Vec::new());
    for (segment, ends) in line.iter().zip(widths.windows(2)) {
        for step in 0..=STEPS {
            let t = f32::from(step) / f32::from(STEPS);
            let [p, a, b, q] = *segment;
            let (x, y) = bezier(p, a, b, q, t);
            let along = |p: f32, a: f32, b: f32, q: f32| {
                let s = 1.0 - t;
                s * s * (a - p) + 2.0 * s * t * (b - a) + t * t * (q - b)
            };
            let (dx, dy) = (along(p.0, a.0, b.0, q.0), along(p.1, a.1, b.1, q.1));
            let length = dx.hypot(dy).max(0.001);
            let swell = (1.0 - (PI * t).cos()) / 2.0;
            let half = (ends[0] + (ends[1] - ends[0]) * swell) / 2.0;
            let (nx, ny) = (-dy / length * half, dx / length * half);
            one.push((x + nx, y + ny));
            two.push((x - nx, y - ny));
        }
    }
    two.reverse();
    one.extend(two);
    one
}

/// Straight lines and curves, as `(end)` or `(control, control, end)`.
enum Move {
    To(f32, f32),
    Bend(Point, Point, Point),
}

fn path(from: Point, moves: &[Move]) -> Outline {
    let mut outline = vec![from];
    let mut here = from;
    for step in moves {
        match *step {
            Move::To(x, y) => {
                here = (x, y);
                outline.push(here);
            }
            Move::Bend(a, b, to) => {
                outline.extend(curve(here, a, b, to, 16));
                here = to;
            }
        }
    }
    outline
}

/// Turned round to go clockwise, so that shapes laid over each other add up.
fn solid(outline: Outline) -> Outline {
    let area: f32 = outline
        .iter()
        .zip(outline.iter().cycle().skip(1))
        .map(|(a, b)| a.0 * b.1 - b.0 * a.1)
        .sum();
    if area < 0.0 {
        hole(outline)
    } else {
        outline
    }
}

fn six() -> Vec<Outline> {
    vec![
        oval((244.0, 678.0), (230.0, 332.0)),
        hole(oval((244.0, 678.0), (230.0 - HEAVY, 332.0 - THIN))),
        solid(stroke(
            &[
                [(83.0, 690.0), (83.0, 250.0), (150.0, 10.0), (278.0, 10.0)],
                [(278.0, 10.0), (350.0, 10.0), (396.0, 90.0), (394.0, 200.0)],
            ],
            &[HEAVY, THIN, 34.0],
        )),
        ball(341.0, 204.0, 70.0),
    ]
}

fn figure(digit: u8) -> Vec<Outline> {
    use Move::{Bend, To};
    match digit {
        0 => vec![
            oval((240.0, 500.0), (232.0, 510.0)),
            hole(oval((240.0, 500.0), (232.0 - HEAVY, 510.0 - THIN))),
        ],
        1 => vec![solid(path(
            (178.0, 174.0),
            &[
                To(178.0, 940.0),
                Bend((178.0, 955.0), (160.0, 962.0), (120.0, 962.0)),
                To(82.0, 962.0),
                To(82.0, 1000.0),
                To(410.0, 1000.0),
                To(410.0, 962.0),
                To(372.0, 962.0),
                Bend((332.0, 962.0), (314.0, 955.0), (314.0, 940.0)),
                To(314.0, 0.0),
                To(286.0, 0.0),
                Bend((270.0, 70.0), (200.0, 128.0), (76.0, 134.0)),
                To(76.0, 174.0),
            ],
        ))],
        2 => vec![
            solid(stroke(
                &[
                    [(92.0, 268.0), (76.0, 120.0), (130.0, 10.0), (240.0, 10.0)],
                    [(240.0, 10.0), (345.0, 10.0), (392.0, 130.0), (392.0, 268.0)],
                    [
                        (392.0, 268.0),
                        (392.0, 470.0),
                        (150.0, 640.0),
                        (44.0, 960.0),
                    ],
                ],
                &[34.0, THIN, HEAVY + 4.0, THIN],
            )),
            ball(147.0, 264.0, 72.0),
            solid(path(
                (22.0, 1000.0),
                &[
                    To(22.0, 960.0),
                    Bend((90.0, 850.0), (150.0, 838.0), (215.0, 858.0)),
                    Bend((300.0, 884.0), (380.0, 900.0), (414.0, 770.0)),
                    To(452.0, 770.0),
                    Bend((452.0, 900.0), (430.0, 1000.0), (340.0, 1000.0)),
                ],
            )),
        ],
        3 => vec![
            solid(stroke(
                &[
                    [(92.0, 226.0), (80.0, 96.0), (140.0, 10.0), (232.0, 10.0)],
                    [(232.0, 10.0), (330.0, 10.0), (366.0, 120.0), (366.0, 240.0)],
                    [
                        (366.0, 240.0),
                        (366.0, 370.0),
                        (300.0, 470.0),
                        (170.0, 474.0),
                    ],
                ],
                &[34.0, THIN, HEAVY - 8.0, 36.0],
            )),
            ball(145.0, 226.0, 70.0),
            solid(stroke(
                &[
                    [
                        (170.0, 474.0),
                        (320.0, 474.0),
                        (394.0, 600.0),
                        (394.0, 730.0),
                    ],
                    [
                        (394.0, 730.0),
                        (394.0, 880.0),
                        (330.0, 990.0),
                        (222.0, 990.0),
                    ],
                    [(222.0, 990.0), (120.0, 990.0), (66.0, 900.0), (80.0, 772.0)],
                ],
                &[36.0, HEAVY + 6.0, THIN, 34.0],
            )),
            ball(137.0, 772.0, 74.0),
        ],
        4 => vec![
            solid(path(
                (258.0, 0.0),
                &[
                    To(390.0, 0.0),
                    To(390.0, 940.0),
                    Bend((390.0, 955.0), (404.0, 962.0), (430.0, 962.0)),
                    To(452.0, 962.0),
                    To(452.0, 1000.0),
                    To(190.0, 1000.0),
                    To(190.0, 962.0),
                    To(214.0, 962.0),
                    Bend((244.0, 962.0), (258.0, 955.0), (258.0, 940.0)),
                ],
            )),
            solid(path(
                (258.0, 0.0),
                &[
                    To(312.0, 0.0),
                    To(56.0, 690.0),
                    To(474.0, 690.0),
                    To(474.0, 734.0),
                    To(10.0, 734.0),
                    To(10.0, 694.0),
                ],
            )),
        ],
        5 => vec![
            solid(path(
                (92.0, 8.0),
                &[To(130.0, 8.0), To(118.0, 480.0), To(80.0, 480.0)],
            )),
            solid(path(
                (92.0, 0.0),
                &[
                    To(412.0, 0.0),
                    Bend((412.0, 90.0), (372.0, 140.0), (280.0, 140.0)),
                    To(92.0, 140.0),
                ],
            )),
            solid(stroke(
                &[
                    [
                        (99.0, 470.0),
                        (130.0, 400.0),
                        (180.0, 372.0),
                        (240.0, 372.0),
                    ],
                    [
                        (240.0, 372.0),
                        (350.0, 372.0),
                        (396.0, 520.0),
                        (396.0, 676.0),
                    ],
                    [
                        (396.0, 676.0),
                        (396.0, 860.0),
                        (330.0, 990.0),
                        (218.0, 990.0),
                    ],
                    [(218.0, 990.0), (118.0, 990.0), (66.0, 900.0), (80.0, 772.0)],
                ],
                &[36.0, 42.0, HEAVY + 6.0, THIN, 34.0],
            )),
            ball(137.0, 772.0, 74.0),
        ],
        6 => six(),
        7 => vec![
            solid(path(
                (26.0, 0.0),
                &[
                    To(448.0, 0.0),
                    To(448.0, 40.0),
                    To(380.0, 140.0),
                    To(170.0, 140.0),
                    Bend((90.0, 140.0), (64.0, 170.0), (64.0, 250.0)),
                    To(26.0, 250.0),
                ],
            )),
            solid(path(
                (392.0, 40.0),
                &[
                    To(448.0, 40.0),
                    Bend((400.0, 260.0), (330.0, 420.0), (320.0, 640.0)),
                    Bend((314.0, 780.0), (318.0, 880.0), (330.0, 1000.0)),
                    To(176.0, 1000.0),
                    Bend((160.0, 640.0), (250.0, 330.0), (392.0, 40.0)),
                ],
            )),
        ],
        8 => vec![
            oval((240.0, 250.0), (196.0, 260.0)),
            hole(oval((240.0, 250.0), (78.0, 260.0 - THIN))),
            oval((240.0, 730.0), (232.0, 280.0)),
            hole(oval((240.0, 730.0), (232.0 - HEAVY, 280.0 - THIN))),
        ],
        // A nine is a six stood on its head, holes and all.
        _ => six()
            .into_iter()
            .map(|outline| {
                outline
                    .into_iter()
                    .map(|(x, y)| (480.0 - x, 1000.0 - y))
                    .collect()
            })
            .collect(),
    }
}

/// A mark between figures, already in its place across.
fn mark(letter: char) -> Vec<Outline> {
    use Move::To;
    match letter {
        ':' => vec![ball(85.0, 330.0, 74.0), ball(85.0, 760.0, 74.0)],
        '.' => vec![ball(85.0, 926.0, 74.0)],
        '+' => vec![
            solid(path(
                (10.0, 480.0),
                &[To(410.0, 480.0), To(410.0, 544.0), To(10.0, 544.0)],
            )),
            solid(path(
                (178.0, 312.0),
                &[To(242.0, 312.0), To(242.0, 712.0), To(178.0, 712.0)],
            )),
        ],
        '/' => vec![solid(path(
            (258.0, 0.0),
            &[To(316.0, 0.0), To(58.0, 1000.0), To(0.0, 1000.0)],
        ))],
        '\u{d7}' => vec![
            solid(path(
                (30.0, 430.0),
                &[To(76.0, 384.0), To(364.0, 672.0), To(318.0, 718.0)],
            )),
            solid(path(
                (318.0, 384.0),
                &[To(364.0, 430.0), To(76.0, 718.0), To(30.0, 672.0)],
            )),
        ],
        // A delay is written with the letter d.
        'd' => vec![
            oval((190.0, 690.0), (178.0, 320.0)),
            hole(oval((190.0, 690.0), (178.0 - 118.0, 320.0 - THIN))),
            solid(path(
                (250.0, 0.0),
                &[To(380.0, 0.0), To(380.0, 1000.0), To(250.0, 1000.0)],
            )),
        ],
        _ => Vec::new(),
    }
}

/// How a line of figures is spaced.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Setting {
    /// Every figure as wide as every other, for a time that runs.
    #[default]
    Even,
    /// Narrow figures closed up, for a number that stands still.
    Close,
}

/// Every shape, worked out once.
pub struct Numerals {
    digits: [Vec<Outline>; 10],
}

impl Default for Numerals {
    fn default() -> Self {
        Self {
            digits: std::array::from_fn(|digit| figure(u8::try_from(digit).unwrap_or(0))),
        }
    }
}

fn advance(letter: char, setting: Setting) -> f32 {
    match letter {
        '1' if setting == Setting::Close => SLIM,
        '0'..='9' => FIGURE,
        ':' | '.' => COLON,
        '+' => 490.0,
        '/' => 400.0,
        '\u{d7}' | 'd' => 470.0,
        _ => SPACE,
    }
}

/// How much wider than it is tall a line of figures is.
pub fn width(text: &str, setting: Setting) -> f32 {
    text.chars()
        .map(|letter| advance(letter, setting))
        .sum::<f32>()
        / 1000.0
}

impl Numerals {
    /// Draws figures `tall` pixels high with their middle at `centre` and
    /// their tops at `top`.
    #[allow(clippy::too_many_arguments, reason = "a place, a size and a tone")]
    pub fn draw(
        &self,
        canvas: &mut Canvas,
        frame: &Frame,
        text: &str,
        setting: Setting,
        (centre, top): Point,
        tall: f32,
        tone: u8,
    ) {
        let scale = tall / 1000.0;
        let mut x = centre / scale - width(text, setting) * 500.0;
        for letter in text.chars() {
            let slim = letter == '1' && setting == Setting::Close;
            let inset = if slim { -34.0 } else { 30.0 };
            let marks;
            let shapes: &[Outline] = if let Some(digit) = letter.to_digit(10) {
                &self.digits[digit as usize]
            } else {
                marks = mark(letter);
                &marks
            };
            let placed: Vec<Outline> = shapes
                .iter()
                .map(|outline| {
                    outline
                        .iter()
                        .map(|(u, v)| ((x + inset + u) * scale, top + v * scale))
                        .collect()
                })
                .collect();
            canvas.fill(frame, &placed, tone);
            x += advance(letter, setting);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ink::{INK, PAPER};

    fn drawn(text: &str) -> Canvas {
        let mut canvas = Canvas::new(120, 220, false);
        let whole = Frame::upright(0, 0, 120, 220);
        Numerals::default().draw(
            &mut canvas,
            &whole,
            text,
            Setting::Even,
            (60.0, 10.0),
            200.0,
            INK,
        );
        canvas
    }

    #[test]
    fn every_figure_is_drawn_differently_and_stays_in_its_width() {
        let mut seen: Vec<Vec<u8>> = Vec::new();
        for digit in 0..10 {
            let canvas = drawn(&digit.to_string());
            let inked = |x: i32| (0..220).any(|y| canvas.at(x, y) == INK);
            let first = (0..120).find(|x| inked(*x)).expect("ink");
            let last = (0..120).rev().find(|x| inked(*x)).expect("ink");
            assert!(first >= 6 && last <= 113, "{digit}: {first} to {last}");
            let pixels = canvas.pixels().to_vec();
            assert!(!seen.contains(&pixels), "{digit}");
            seen.push(pixels);
        }
    }

    #[test]
    fn the_holes_in_the_round_figures_are_open() {
        let middle = |digit: &str, y: i32| drawn(digit).at(58, y);
        assert_eq!(middle("0", 110), PAPER);
        assert_eq!(middle("8", 60), PAPER);
        assert_eq!(middle("8", 156), PAPER);
        assert_eq!(middle("6", 146), PAPER);
        assert_eq!(middle("9", 74), PAPER);
    }

    #[test]
    fn a_running_time_keeps_its_width() {
        assert!((width("1:11", Setting::Even) - width("8:08", Setting::Even)).abs() < 0.001);
        assert!(width("11", Setting::Close) < width("88", Setting::Close));
    }
}
