//! The figures, drawn from the coordinates `tools/build.py` works out.
//!
//! A figure is data: points built by carrying out the construction, the lines
//! and circles between them, and what the proposition claims of them, which
//! the tests measure again. Nothing is a picture until a step is shown, so
//! the same figure can bring forward whatever that step speaks of.

use crate::ink::{Canvas, Paint};
use std::collections::HashMap;

const FIGURES: &str = include_str!("../assets/figures.txt");
const LETTERS: &str = include_str!("../assets/letters.txt");

/// Paper kept clear at the edge of the figure, for letters that stand outside
/// its outermost points, in millimetres.
const EDGE: f32 = 5.0;
/// The height of the letters, chosen to match the text beneath the figure at
/// its usual size, and of the words under a figure that has parts.
const LETTER: f32 = 4.2;
const WORD: f32 = 3.6;
const LINE: f32 = 0.25;
const DASHED: f32 = 0.2;
const MARKED_LINE: f32 = 0.6;
const MARKED_ARC: f32 = 0.55;
const DASH: f32 = 1.5;
const DASH_PERIOD: f32 = 2.5;
const DOT: f32 = 0.42;
const MARKED_DOT: f32 = 0.75;
/// How far the paper shows round a letter that stands on a line.
const HALO: f32 = 0.35;
/// The largest radius of an angle's mark.
const WEDGE: f32 = 6.0;
const SURFACE_GREY: u8 = 218;
/// Two surfaces that overlap are darker where they do, but never so dark
/// that a dashed line across them is lost.
const DARKEST_SURFACE: u8 = 190;
const WEDGE_GREY: u8 = 172;

type Place = (f32, f32);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Style {
    Solid,
    Dashed,
    /// Not part of the figure, but there for a step to mark.
    Unseen,
}

impl Style {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "s" => Some(Self::Solid),
            "d" => Some(Self::Dashed),
            "n" => Some(Self::Unseen),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub at: (f64, f64),
    /// Where its letter stands from it in millimetres, or nothing for a
    /// corner the edition does not name.
    letter: Option<Place>,
}

#[derive(Clone, Debug)]
struct Line {
    from: &'static str,
    to: &'static str,
    style: Style,
}

/// A circle, or part of one, turning anticlockwise from `start` in degrees.
#[derive(Clone, Debug)]
pub struct Arc {
    pub names: Vec<&'static str>,
    pub centre: (f64, f64),
    pub radius: f64,
    start: f64,
    sweep: f64,
    style: Style,
}

/// Something the proposition says is so, for the tests to measure.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(not(test), allow(dead_code))]
pub struct Claim {
    pub kind: &'static str,
    pub one: &'static str,
    pub two: &'static str,
}

#[derive(Clone, Debug, Default)]
pub struct Figure {
    pub points: Vec<(&'static str, Point)>,
    lines: Vec<Line>,
    pub arcs: Vec<Arc>,
    words: Vec<((f64, f64), &'static str)>,
    pub claims: Vec<Claim>,
}

/// One thing a step names.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Mark<'a> {
    Line(&'a str, &'a str),
    Angle(&'a str, &'a str, &'a str),
    Surface(Vec<&'a str>),
    Arc(&'a str),
    Point(&'a str),
}

/// Cuts "A2BC" into "A2", "B", "C": a capital and any digits after it.
pub fn corners(name: &str) -> Vec<&str> {
    let mut starts = name
        .char_indices()
        .filter(|(_, c)| c.is_ascii_uppercase())
        .map(|(at, _)| at)
        .collect::<Vec<_>>();
    starts.push(name.len());
    starts
        .windows(2)
        .map(|pair| &name[pair[0]..pair[1]])
        .collect()
}

fn marks(text: &str) -> Vec<Mark<'_>> {
    text.split_ascii_whitespace()
        .filter_map(|one| {
            let (kind, name) = one.split_once(':')?;
            if kind == "O" {
                return Some(Mark::Arc(name));
            }
            match (kind, corners(name).as_slice()) {
                ("L", &[a, b]) => Some(Mark::Line(a, b)),
                ("A", &[a, v, b]) => Some(Mark::Angle(a, v, b)),
                ("p", &[a]) => Some(Mark::Point(a)),
                ("P", names) if names.len() > 2 => Some(Mark::Surface(names.to_vec())),
                _ => None,
            }
        })
        .collect()
}

pub fn read() -> HashMap<&'static str, Figure> {
    parse(FIGURES)
}

fn parse(text: &'static str) -> HashMap<&'static str, Figure> {
    let mut all = HashMap::new();
    let mut open: Option<(&'static str, Figure)> = None;
    for line in text.lines() {
        let Some((kind, rest)) = line.split_once(' ') else {
            continue;
        };
        if kind == "=" && !rest.contains(' ') {
            if let Some((key, figure)) = open.replace((rest, Figure::default())) {
                all.insert(key, figure);
            }
            continue;
        }
        if let Some((_, figure)) = open.as_mut() {
            // A line that does not read leaves out one stroke of one figure.
            let _ = figure.take(kind, rest);
        }
    }
    if let Some((key, figure)) = open {
        all.insert(key, figure);
    }
    all
}

impl Figure {
    fn take(&mut self, kind: &'static str, rest: &'static str) -> Option<()> {
        let fields = rest.split(' ').collect::<Vec<_>>();
        match (kind, fields.as_slice()) {
            ("P", &[name, x, y, dx, dy]) => {
                let letter = dx.parse().ok().zip(dy.parse().ok());
                let at = (x.parse().ok()?, y.parse().ok()?);
                self.points.push((name, Point { at, letter }));
            }
            ("L", &[from, to, style]) => self.lines.push(Line {
                from,
                to,
                style: Style::parse(style)?,
            }),
            ("O", &[names, x, y, radius, start, sweep, style]) => self.arcs.push(Arc {
                names: names.split(',').collect(),
                centre: (x.parse().ok()?, y.parse().ok()?),
                radius: radius.parse().ok()?,
                start: start.parse().ok()?,
                sweep: sweep.parse().ok()?,
                style: Style::parse(style)?,
            }),
            ("W", _) => {
                let mut fields = rest.splitn(3, ' ');
                let at = (fields.next()?.parse().ok()?, fields.next()?.parse().ok()?);
                self.words.push((at, fields.next()?));
            }
            ("=" | ">" | "|" | "o", &[one, two]) => self.claims.push(Claim { kind, one, two }),
            _ => return None,
        }
        Some(())
    }

    pub fn point(&self, name: &str) -> Option<(f64, f64)> {
        self.points
            .iter()
            .find(|(known, _)| *known == name)
            .map(|(_, point)| point.at)
    }

    /// Every place the drawing has to leave room for, before letters.
    fn outline(&self) -> Vec<(f64, f64)> {
        let mut all = self
            .points
            .iter()
            .map(|(_, point)| point.at)
            .chain(self.words.iter().map(|(at, _)| *at))
            .collect::<Vec<_>>();
        for arc in &self.arcs {
            all.extend(arc.places(5.0));
        }
        all
    }

    /// Draws the figure into a grey picture `width` by `height`, with
    /// `per_mm` dots to the millimetre, and brings forward what `marked`
    /// names. What is brought forward is told by weight and tone alone, so it
    /// reads the same on every panel.
    pub fn draw(&self, marked: &str, width: usize, height: usize, per_mm: f32) -> Vec<u8> {
        let canvas = Canvas::new(width, height);
        let Some(sheet) = Sheet::fit(&self.outline(), &canvas, per_mm) else {
            return canvas.finish();
        };
        let mut pen = Pen {
            figure: self,
            sheet,
            canvas,
            per_mm,
        };
        let marked = marks(marked);
        pen.surfaces(&marked);
        pen.angles(&marked);
        pen.lines(&marked);
        pen.letters();
        pen.canvas.finish()
    }
}

impl Arc {
    /// Places along the arc, no more than `step` degrees apart.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn places(&self, step: f64) -> impl Iterator<Item = (f64, f64)> + '_ {
        let turns = (self.sweep / step).ceil().max(2.0) as u32;
        (0..=turns).map(move |turn| {
            let angle = (self.start + self.sweep * f64::from(turn) / f64::from(turns)).to_radians();
            (
                self.centre.0 + self.radius * angle.cos(),
                self.centre.1 + self.radius * angle.sin(),
            )
        })
    }
}

/// How the figure's own measure lies on the picture.
#[derive(Clone, Copy, Debug)]
struct Sheet {
    left: f64,
    foot: f64,
    scale: f64,
    x: f64,
    y: f64,
}

impl Sheet {
    #[allow(clippy::cast_precision_loss)]
    fn fit(outline: &[(f64, f64)], canvas: &Canvas, per_mm: f32) -> Option<Self> {
        let edge = f64::from(EDGE * per_mm);
        let (width, height) = (canvas.width() as f64, canvas.height() as f64);
        let range = |values: &mut dyn Iterator<Item = f64>| {
            values.fold((f64::MAX, f64::MIN), |(low, high), value| {
                (low.min(value), high.max(value))
            })
        };
        let (left, right) = range(&mut outline.iter().map(|place| place.0));
        let (foot, head) = range(&mut outline.iter().map(|place| place.1));
        let (wide, tall) = (right - left, head - foot);
        let room = width.min(height) > 2.0 * edge;
        if !room || wide <= 0.0 || tall <= 0.0 {
            return None;
        }
        let scale = ((width - 2.0 * edge) / wide).min((height - 2.0 * edge) / tall);
        Some(Self {
            left,
            foot,
            scale,
            x: (width - wide * scale) / 2.0,
            // The picture counts down from its top, the figure up from its
            // foot.
            y: height - (height - tall * scale) / 2.0,
        })
    }

    #[allow(clippy::cast_possible_truncation)]
    fn at(&self, (x, y): (f64, f64)) -> Place {
        (
            (self.x + (x - self.left) * self.scale) as f32,
            (self.y - (y - self.foot) * self.scale) as f32,
        )
    }
}

fn distance(a: Place, b: Place) -> f32 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

fn between(a: Place, b: Place, share: f32) -> Place {
    (a.0 + (b.0 - a.0) * share, a.1 + (b.1 - a.1) * share)
}

struct Pen<'a> {
    figure: &'a Figure,
    sheet: Sheet,
    canvas: Canvas,
    per_mm: f32,
}

impl Pen<'_> {
    fn named(&self, name: &str) -> Option<Place> {
        self.figure.point(name).map(|at| self.sheet.at(at))
    }

    fn stroke(&mut self, a: Place, b: Place, wide: f32) {
        let long = distance(a, b);
        if long <= 0.0 {
            return;
        }
        let half = (wide * self.per_mm).max(1.0) / 2.0;
        let (dx, dy) = ((b.1 - a.1) / long * half, (a.0 - b.0) / long * half);
        let ring = vec![
            (a.0 + dx, a.1 + dy),
            (b.0 + dx, b.1 + dy),
            (b.0 - dx, b.1 - dy),
            (a.0 - dx, a.1 - dy),
        ];
        self.canvas.fill(&[ring], Paint::Ink(0));
    }

    fn dashes(&mut self, a: Place, b: Place, wide: f32) {
        let long = distance(a, b);
        let mut from = 0.0;
        while from < long {
            let to = (from + DASH * self.per_mm).min(long);
            self.stroke(between(a, b, from / long), between(a, b, to / long), wide);
            from += DASH_PERIOD * self.per_mm;
        }
    }

    /// A band of `wide` along an arc, drawn as one shape so that its joints
    /// do not show.
    fn band(&mut self, arc: &Arc, wide: f32) {
        let half = f64::from((wide * self.per_mm).max(1.0) / 2.0) / self.sheet.scale;
        let side = |radius: f64| {
            Arc {
                radius,
                ..arc.clone()
            }
            .places(2.0)
            .map(|at| self.sheet.at(at))
            .collect::<Vec<_>>()
        };
        let outer = side(arc.radius + half);
        let mut inner = side(arc.radius - half);
        if arc.sweep >= 360.0 {
            self.canvas.fill(&[outer, inner], Paint::Ink(0));
        } else {
            let mut ring = outer;
            inner.reverse();
            ring.append(&mut inner);
            self.canvas.fill(&[ring], Paint::Ink(0));
        }
    }

    fn curve(&mut self, arc: &Arc, wide: f32, style: Style) {
        if style != Style::Dashed {
            self.band(arc, wide);
            return;
        }
        let around = arc.radius * self.sheet.scale;
        let degrees = |mm: f32| (f64::from(mm * self.per_mm) / around).to_degrees();
        let (dash, period) = (degrees(DASH), degrees(DASH_PERIOD));
        let mut from = 0.0;
        while from < arc.sweep {
            let part = Arc {
                start: arc.start + from,
                sweep: dash.min(arc.sweep - from),
                ..arc.clone()
            };
            self.band(&part, wide);
            from += period;
        }
    }

    fn dot(&mut self, at: Place, radius: f32) {
        let radius = radius * self.per_mm;
        let ring = (0..24_u8)
            .map(|turn| {
                let angle = f32::from(turn) * std::f32::consts::TAU / 24.0;
                (at.0 + radius * angle.cos(), at.1 + radius * angle.sin())
            })
            .collect();
        self.canvas.fill(&[ring], Paint::Ink(0));
    }

    /// Surfaces go down first, so that every line stands on them.
    fn surfaces(&mut self, marked: &[Mark<'_>]) {
        for mark in marked {
            let Mark::Surface(names) = mark else { continue };
            let ring = names.iter().map(|name| self.named(name)).collect();
            if let Some(ring) = ring {
                let shade = Paint::Shade(SURFACE_GREY, DARKEST_SURFACE);
                self.canvas.fill(&[ring], shade);
            }
        }
    }

    fn angles(&mut self, marked: &[Mark<'_>]) {
        for mark in marked {
            let &Mark::Angle(a, vertex, b) = mark else {
                continue;
            };
            let places = (
                self.figure.point(a),
                self.figure.point(vertex),
                self.figure.point(b),
            );
            if let (Some(a), Some(vertex), Some(b)) = places {
                self.angle(a, vertex, b);
            }
        }
    }

    fn angle(&mut self, a: (f64, f64), vertex: (f64, f64), b: (f64, f64)) {
        let leg = |end: (f64, f64)| {
            let (x, y) = (end.0 - vertex.0, end.1 - vertex.1);
            (y.atan2(x).to_degrees(), x.hypot(y))
        };
        let ((mut start, one), (other, two)) = (leg(a), leg(b));
        let mut sweep = (other - start).rem_euclid(360.0);
        if sweep > 180.0 {
            start = other;
            sweep = 360.0 - sweep;
        }
        let limit = f64::from(WEDGE * self.per_mm) / self.sheet.scale;
        let radius = limit.min(one.min(two) / 2.0);
        if (sweep - 90.0).abs() < 0.01 {
            // A right angle has the small square every reader knows.
            let side = radius * 0.6;
            let out = |degrees: f64| {
                let angle = (start + degrees).to_radians();
                (side * angle.cos(), side * angle.sin())
            };
            let (p, q) = (out(0.0), out(90.0));
            let place = |x: f64, y: f64| self.sheet.at((vertex.0 + x, vertex.1 + y));
            let ring = [
                place(0.0, 0.0),
                place(p.0, p.1),
                place(p.0 + q.0, p.1 + q.1),
                place(q.0, q.1),
            ];
            self.canvas.fill(&[ring.to_vec()], Paint::Ink(WEDGE_GREY));
            self.stroke(ring[1], ring[2], 0.3);
            self.stroke(ring[2], ring[3], 0.3);
            return;
        }
        let arc = Arc {
            names: Vec::new(),
            centre: vertex,
            radius,
            start,
            sweep,
            style: Style::Solid,
        };
        let mut ring = vec![self.sheet.at(vertex)];
        ring.extend(arc.places(4.0).map(|at| self.sheet.at(at)));
        self.canvas.fill(&[ring], Paint::Ink(WEDGE_GREY));
        self.band(&arc, 0.3);
    }

    fn lines(&mut self, marked: &[Mark<'_>]) {
        let figure = self.figure;
        for line in &figure.lines {
            if let (Some(a), Some(b)) = (self.named(line.from), self.named(line.to)) {
                if line.style == Style::Dashed {
                    self.dashes(a, b, DASHED);
                } else {
                    self.stroke(a, b, LINE);
                }
            }
        }
        for arc in &figure.arcs {
            match arc.style {
                Style::Solid => self.curve(arc, LINE, Style::Solid),
                Style::Dashed => self.curve(arc, DASHED, Style::Dashed),
                Style::Unseen => {}
            }
        }
        for mark in marked {
            match mark {
                Mark::Line(a, b) => {
                    if let (Some(a), Some(b)) = (self.named(a), self.named(b)) {
                        self.stroke(a, b, MARKED_LINE);
                    }
                }
                Mark::Arc(name) => {
                    if let Some(arc) = figure.arcs.iter().find(|arc| arc.names.contains(name)) {
                        self.curve(arc, MARKED_ARC, Style::Solid);
                    }
                }
                _ => {}
            }
        }
        for (name, point) in &figure.points {
            if point.letter.is_some() {
                let marked = marked.contains(&Mark::Point(name));
                let radius = if marked { MARKED_DOT } else { DOT };
                self.dot(self.sheet.at(point.at), radius);
            }
        }
    }

    fn letters(&mut self) {
        let alphabet = alphabet();
        let figure = self.figure;
        for (name, point) in &figure.points {
            if let Some((right, up)) = point.letter {
                let at = self.sheet.at(point.at);
                let at = (at.0 + right * self.per_mm, at.1 - up * self.per_mm);
                self.write(&alphabet, &name[..1], at, LETTER);
            }
        }
        for (at, text) in &figure.words {
            let em = if text.len() == 1 { LETTER } else { WORD };
            self.write(&alphabet, text, self.sheet.at(*at), em);
        }
    }

    /// Sets a word with its middle at `at`.
    fn write(&mut self, alphabet: &HashMap<char, Letter>, text: &str, at: Place, em: f32) {
        let unit = em * self.per_mm / 1000.0;
        let advance = |c: char| alphabet.get(&c).map_or(280.0, |letter| letter.advance);
        let mut left = at.0 - text.chars().map(advance).sum::<f32>() * unit / 2.0;
        let base = at.1 + 350.0 * unit;
        for character in text.chars() {
            if let Some(letter) = alphabet.get(&character) {
                let placed = |right: f32, down: f32| {
                    letter
                        .contours
                        .iter()
                        .map(|ring| {
                            ring.iter()
                                .map(|&(x, y)| (left + x * unit + right, base - y * unit + down))
                                .collect()
                        })
                        .collect::<Vec<Vec<Place>>>()
                };
                let halo = HALO * self.per_mm;
                for turn in 0..8_u8 {
                    let angle = f32::from(turn) * std::f32::consts::FRAC_PI_4;
                    let ghost = placed(halo * angle.cos(), halo * angle.sin());
                    self.canvas.fill(&ghost, Paint::Ink(255));
                }
                self.canvas.fill(&placed(0.0, 0.0), Paint::Ink(0));
            }
            left += advance(character) * unit;
        }
    }
}

/// The outline of one letter, in thousandths of its height, up from its base.
#[derive(Clone, Debug)]
struct Letter {
    advance: f32,
    contours: Vec<Vec<Place>>,
}

/// The letters are outlines rather than text because the figure is a picture,
/// and a picture holds nothing the runtime could set type in.
fn alphabet() -> HashMap<char, Letter> {
    LETTERS
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('|');
            let name = fields.next()?.chars().next()?;
            let advance = fields.next()?.parse().ok()?;
            let contours = fields
                .next()?
                .split(';')
                .map(|ring| {
                    ring.split(',')
                        .map(|place| {
                            let (x, y) = place.split_once(' ')?;
                            Some((x.parse().ok()?, y.parse().ok()?))
                        })
                        .collect()
                })
                .collect::<Option<_>>()?;
            Some((name, Letter { advance, contours }))
        })
        .collect()
}

#[cfg(test)]
#[path = "figure_tests.rs"]
mod tests;
