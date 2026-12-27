//! The clock as it lies on the table: two halves and a button between them.
//!
//! It is one picture, as wide as the panel and drawn to its pixels. Each half
//! is drawn again only when something on it has changed, and the runtime
//! refreshes only the pixels that differ, so a second passing costs the
//! panel one or two figures.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::similar_names,
    clippy::cast_sign_loss,
    reason = "places on a panel a few thousand pixels wide, across and down"
)]

use crate::dial;
use crate::ink::{rounded, Canvas, Frame, Outline, Point, Turn, INK, PAPER};
use crate::letters::{Anchor, Letters, Style};
use crate::numerals::{width, Numerals, Setting};

/// How the two halves lie.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Layout {
    /// The reader lies between the players and each reads their own half.
    #[default]
    Between,
    /// Both halves face the same way, one beside the other.
    Beside,
    /// Both halves face the same way, one above the other.
    Above,
}

impl Layout {
    /// Whether the page lies on its side. Between two players it does, so
    /// that the bar with the way out is at the side of the table and not at
    /// the edge one player reaches over.
    pub const fn sideways(self) -> bool {
        !matches!(self, Self::Above)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Kind {
    #[default]
    Figures,
    Dials,
}

/// What a half of the clock is saying.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    /// Nothing has started.
    Ready,
    Running,
    Waiting,
    /// The clock is stopped, and whether it was this player's turn.
    Stopped(bool),
}

/// Everything drawn on one half.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a separate thing to be seen"
)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Look {
    pub state: State,
    /// This player's time has run out.
    pub fallen: bool,
    pub time: String,
    /// Tenths of a second, on a clock that is standing still.
    pub tenths: Option<char>,
    /// Where the hands stand, in milliseconds to go.
    pub hands: u64,
    pub name: String,
    /// Whether the player has the white pieces.
    pub white: bool,
    pub note: String,
    /// The time left has come down to where a warning was asked for.
    pub warned: bool,
    /// The whole half turns black while its clock runs, and not only the
    /// band with the name.
    pub whole: bool,
}

/// The button between the halves.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Button {
    None,
    Pause,
    GoOn,
    /// The game is over, and the button leads to how it went.
    Done,
}

/// A rectangle in the picture that answers a tap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub struct Tools {
    pub numerals: Numerals,
    pub letters: Letters,
}

impl Tools {
    pub fn open() -> Result<Self, &'static str> {
        Ok(Self {
            numerals: Numerals::default(),
            letters: Letters::open()?,
        })
    }
}

/// Millimetres of the drawing.
const MARGIN: f32 = 2.4;
const GAP: f32 = 2.6;
const CORNER: f32 = 3.2;
const EDGE: f32 = 0.9;
const HEAVY_EDGE: f32 = 2.4;
/// The button, and the paper round it.
const BUTTON: f32 = 6.9;
const HALO: f32 = 8.3;

/// The paper left round the clock, in pixels.
pub fn margin(unit: f32) -> i32 {
    (MARGIN * unit) as i32
}

pub struct Face {
    layout: Layout,
    kind: Kind,
    /// Pixels to a millimetre.
    unit: f32,
    canvas: Canvas,
    halves: [Frame; 2],
    looks: [Option<Look>; 2],
    button: Option<Button>,
}

impl Face {
    pub fn new(layout: Layout, kind: Kind, (width, height): (i32, i32), unit: f32) -> Self {
        let margin = margin(unit);
        let gap = (GAP * unit) as i32;
        let canvas = Canvas::new(width, height, false);
        // The page has a margin of its own under the picture, and the bar over
        // it is margin enough at the top.
        let top = margin / 4;
        let halves = if layout == Layout::Above {
            let tall = (height - top - gap) / 2;
            [top, top + tall + gap].map(|y| Frame::upright(margin, y, width - margin * 2, tall))
        } else {
            let wide = (width - margin * 2 - gap) / 2;
            let tall = height - top;
            let at = [margin, margin + wide + gap];
            if layout == Layout::Beside {
                at.map(|x| Frame::upright(x, top, wide, tall))
            } else {
                let turned = |x, turn| Frame {
                    x,
                    y: top,
                    width: tall,
                    height: wide,
                    turn,
                };
                [
                    turned(at[0], Turn::FootLeft),
                    turned(at[1], Turn::FootRight),
                ]
            }
        };
        Self {
            layout,
            kind,
            unit,
            canvas,
            halves,
            looks: [None, None],
            button: None,
        }
    }

    /// A clock drawn small for a page, with soft edges.
    pub fn small(layout: Layout, kind: Kind, size: (i32, i32), unit: f32) -> Self {
        let mut face = Self::new(layout, kind, size, unit);
        face.canvas = Canvas::new(size.0, size.1, true);
        face
    }

    pub fn matches(&self, layout: Layout, kind: Kind, (width, height): (i32, i32)) -> bool {
        self.layout == layout
            && self.kind == kind
            && (self.canvas.width, self.canvas.height) == (width, height)
    }

    pub fn size(&self) -> (i32, i32) {
        (self.canvas.width, self.canvas.height)
    }

    pub fn pixels(&self) -> &[u8] {
        self.canvas.pixels()
    }

    /// Where a finger lands on each half. Each is its whole share of the
    /// picture, edges and all.
    pub fn sides(&self) -> [Area; 2] {
        let (width, height) = self.size();
        if self.layout == Layout::Above {
            let half = self.halves[1].y - (GAP * self.unit) as i32 / 2;
            [(0, half), (half, height - half)].map(|(y, height)| Area {
                x: 0,
                y,
                width,
                height,
            })
        } else {
            let half = width / 2;
            [(0, half), (half, width - half)].map(|(x, width)| Area {
                x,
                y: 0,
                width,
                height,
            })
        }
    }

    /// The middle of the button.
    ///
    /// Between two times it is in the middle of the clock. Two dials leave no
    /// room there, so with those it is at one end, where they curve away.
    fn button_at(&self) -> Point {
        let (width, height) = (self.canvas.width as f32, self.canvas.height as f32);
        let clear = (HALO + 0.6) * self.unit;
        match (self.layout, self.kind) {
            (Layout::Above, kind) => {
                let y = self.halves[1].y as f32 - GAP * self.unit / 2.0;
                match kind {
                    Kind::Figures => (width / 2.0, y),
                    Kind::Dials => (width - clear, y),
                }
            }
            (Layout::Between, Kind::Figures) => (
                width / 2.0,
                self.halves[0].y as f32 + self.halves[0].width as f32 / 2.0,
            ),
            (Layout::Between, Kind::Dials) | (Layout::Beside, _) => (width / 2.0, height - clear),
        }
    }

    /// Where a finger lands on the button: a little more than is drawn.
    pub fn button_area(&self) -> Area {
        let (x, y) = self.button_at();
        let reach = (HALO * self.unit) as i32;
        let (width, height) = self.size();
        let left = (x as i32 - reach).max(0);
        let top = (y as i32 - reach).max(0);
        Area {
            x: left,
            y: top,
            width: (reach * 2).min(width - left),
            height: (reach * 2).min(height - top),
        }
    }

    /// Brings the picture up to date. Says whether anything changed.
    pub fn show(&mut self, tools: &Tools, looks: [Look; 2], button: Button) -> bool {
        let mut changed = self.button != Some(button);
        if changed {
            // The halves are drawn afresh below and take their part of the
            // last button with them. The rest of it lay on the gap between.
            let (width, height) = self.size();
            let whole = Frame::upright(0, 0, width, height);
            let reach = HALO * self.unit;
            self.canvas.disc(&whole, self.button_at(), reach, PAPER);
        }
        for (place, look) in looks.into_iter().enumerate() {
            if self.looks[place].as_ref() == Some(&look) && !changed {
                continue;
            }
            if self.looks[place].as_ref() != Some(&look) || self.button != Some(button) {
                self.half(tools, place, &look);
                self.looks[place] = Some(look);
                changed = true;
            }
        }
        if changed {
            self.draw_button(button);
            self.button = Some(button);
        }
        changed
    }

    fn draw_button(&mut self, button: Button) {
        if button == Button::None {
            return;
        }
        let (width, height) = self.size();
        let whole = Frame::upright(0, 0, width, height);
        let (x, y) = self.button_at();
        let u = self.unit;
        self.canvas.disc(&whole, (x, y), HALO * u, PAPER);
        self.canvas.ring(&whole, (x, y), BUTTON * u, 0.75 * u, INK);
        // The bars stand up for whoever the clock faces.
        let upright = self.layout != Layout::Between;
        if button == Button::Done {
            // Three bars, as on the page it leads to.
            for (at, tall) in [(-1.0_f32, 3.0_f32), (0.0, 5.6), (1.0, 4.2)] {
                let wide = 1.3 * u;
                let foot = 2.7 * u;
                self.canvas.rect(
                    &whole,
                    (x + at * 2.1 * u - wide / 2.0, y + foot - tall * u),
                    (wide, tall * u),
                    INK,
                );
            }
        } else if button == Button::Pause {
            for side in [-1.0, 1.0] {
                let (across, along) = (0.85 * u, 2.7 * u);
                let at = side * 1.6 * u;
                let (corner, size) = if upright {
                    ((x + at - across, y - along), (across * 2.0, along * 2.0))
                } else {
                    ((x - along, y + at - across), (along * 2.0, across * 2.0))
                };
                self.canvas.rect(&whole, corner, size, INK);
            }
        } else {
            self.canvas.fill(
                &whole,
                &[vec![
                    (x - 1.9 * u, y - 3.1 * u),
                    (x + 3.3 * u, y),
                    (x - 1.9 * u, y + 3.1 * u),
                ]],
                INK,
            );
        }
    }

    fn half(&mut self, tools: &Tools, place: usize, look: &Look) {
        let frame = self.halves[place];
        let u = self.unit;
        let (w, h) = (frame.width as f32, frame.height as f32);
        let running = look.state == State::Running;
        let (ground, ink) = if running && look.whole {
            (INK, PAPER)
        } else {
            (PAPER, INK)
        };
        // The words stand on the band, which is black while the clock runs.
        let words = if running { PAPER } else { INK };
        self.canvas.rect(&frame, (0.0, 0.0), (w, h), PAPER);
        self.canvas
            .fill(&frame, &[rounded((0.0, 0.0), (w, h), CORNER * u)], INK);
        if ground == PAPER {
            let edge = u * match look.state {
                State::Stopped(true) => HEAVY_EDGE,
                _ if look.fallen => HEAVY_EDGE,
                _ => EDGE,
            };
            self.canvas.fill(
                &frame,
                &[rounded(
                    (edge, edge),
                    (w - edge * 2.0, h - edge * 2.0),
                    CORNER * u - edge,
                )],
                ground,
            );
        }
        if look.warned {
            self.warning(&frame, ink);
        }
        if running && !look.whole {
            self.band(place);
        }
        match self.kind {
            Kind::Dials => self.with_dial(tools, place, look, (ink, words)),
            Kind::Figures if w >= h => self.wide(tools, place, look, (ink, words)),
            Kind::Figures => self.tall(tools, look, &frame, (ink, words)),
        }
    }

    /// The black band behind the name of the player whose clock runs.
    ///
    /// A press moves it from one half to the other and leaves the figures as
    /// they are. That is a fifth of the pixels that turning both halves over
    /// would take, so the panel has settled sooner, and it needs one of its
    /// cleaning flashes far less often.
    fn band(&mut self, place: usize) {
        let frame = self.halves[place];
        let u = self.unit;
        let (w, h) = (frame.width as f32, frame.height as f32);
        let upright = w < h;
        let at_head =
            upright || (self.kind == Kind::Dials && self.layout == Layout::Above && place == 0);
        let tall = if upright { 14.0 } else { 11.6 } * u;
        let radius = CORNER * u;
        let whole = rounded((0.0, 0.0), (w, h), radius);
        // The plate's own outline, cut off where the band ends.
        let cut = |y: f32| {
            if at_head {
                y.min(tall)
            } else {
                y.max(h - tall)
            }
        };
        let band = whole.into_iter().map(|(x, y)| (x, cut(y))).collect();
        self.canvas.fill(&frame, &[band], INK);
    }

    /// A second, heavier line inside the edge.
    fn warning(&mut self, frame: &Frame, ink: u8) {
        let u = self.unit;
        let (w, h) = (frame.width as f32, frame.height as f32);
        let line = |inset: f32| {
            rounded(
                (inset, inset),
                (w - inset * 2.0, h - inset * 2.0),
                (CORNER * u - inset).max(u),
            )
        };
        let mut inner: Outline = line(3.1 * u);
        inner.reverse();
        self.canvas.fill(frame, &[line(1.7 * u), inner], ink);
    }

    /// The figures, as large as the room allows, and any tenths after them.
    fn figures(
        &mut self,
        tools: &Tools,
        frame: &Frame,
        look: &Look,
        (left, top): Point,
        (room, tall): Point,
        ink: u8,
    ) {
        const SMALL: f32 = 0.46;
        let main = width(&look.time, Setting::Even);
        let tail = look
            .tenths
            .map(|tenths| (tenths.to_string(), SMALL * (0.54 + 0.12)));
        let whole = main + tail.as_ref().map_or(0.0, |(_, wide)| *wide);
        let size = (room / whole).min(tall);
        let from = left + (room - whole * size) / 2.0;
        let top = top + (tall - size) / 2.0;
        tools.numerals.draw(
            &mut self.canvas,
            frame,
            &look.time,
            Setting::Even,
            (from + main * size / 2.0, top),
            size,
            ink,
        );
        if let Some((tenths, wide)) = tail {
            // Raised, as pence are beside pounds.
            tools.numerals.draw(
                &mut self.canvas,
                frame,
                &tenths,
                Setting::Even,
                (from + (main + wide * 0.54) * size, top),
                size * SMALL,
                ink,
            );
        }
    }

    /// The name with the player's colour before it.
    #[allow(clippy::too_many_arguments, reason = "a place, a size and a tone")]
    fn name(
        &mut self,
        tools: &Tools,
        frame: &Frame,
        look: &Look,
        anchor: Anchor,
        (x, y): Point,
        size: f32,
        room: f32,
        ink: u8,
    ) {
        let radius = size * 0.25;
        let before = radius * 2.0 + size * 0.28;
        let words = (size, Style::Heavy);
        let wide = tools
            .letters
            .width(&look.name, size, Style::Heavy)
            .min(room - before)
            + before;
        let left = match anchor {
            Anchor::Left => x,
            Anchor::Middle => x - wide / 2.0,
            Anchor::Right => x - wide,
        };
        let centre = (left + radius, y - size * 0.33);
        self.canvas.disc(frame, centre, radius, ink);
        let filled = if look.white { PAPER } else { INK };
        if filled != ink {
            self.canvas
                .disc(frame, centre, radius - 0.45 * self.unit, filled);
        }
        tools.letters.set(
            &mut self.canvas,
            frame,
            &look.name,
            words,
            Anchor::Left,
            (left + before, y),
            room - before,
            ink,
        );
    }

    fn flag(&mut self, frame: &Frame, (x, y): Point, tall: f32, ink: u8) {
        self.canvas
            .rect(frame, (x, y - tall), (tall * 0.09, tall), ink);
        self.canvas.fill(
            frame,
            &[vec![
                (x, y - tall),
                (x + tall * 0.85, y - tall * 0.95),
                (x + tall * 0.62, y - tall * 0.7),
                (x + tall * 0.85, y - tall * 0.42),
                (x, y - tall * 0.42),
            ]],
            ink,
        );
    }

    /// A half wider than it is tall: the time over a line with the name at
    /// one end and the moves at the other.
    fn wide(&mut self, tools: &Tools, place: usize, look: &Look, (ink, words): (u8, u8)) {
        let frame = self.halves[place];
        let u = self.unit;
        let (w, h) = (frame.width as f32, frame.height as f32);
        // The button comes into the head of a half, or into its foot when it
        // is the upper of two that face the same way.
        let foot_button = self.layout == Layout::Above && place == 0;
        let head = if foot_button { 5.0 } else { 7.8 } * u;
        // Clear of the black band, which is 11.6 tall.
        let foot = 14.6 * u;
        let inset = 4.6 * u;
        self.figures(
            tools,
            &frame,
            look,
            (inset, head),
            (w - inset * 2.0, h - head - foot),
            ink,
        );
        let y = h - 5.0 * u;
        let side = if foot_button {
            w / 2.0 - HALO * u - inset - u
        } else {
            w / 2.0 - inset - 1.5 * u
        };
        self.name(
            tools,
            &frame,
            look,
            Anchor::Left,
            (inset, y),
            5.4 * u,
            side,
            words,
        );
        let wide = tools.letters.set(
            &mut self.canvas,
            &frame,
            &look.note,
            (4.5 * u, Style::Slanted),
            Anchor::Right,
            (w - inset, y),
            side,
            words,
        );
        if look.fallen {
            self.flag(&frame, (w - inset - wide - 5.6 * u, y), 4.6 * u, words);
        }
    }

    /// A half taller than it is wide: the name, the time and the moves, each
    /// in the middle.
    fn tall(&mut self, tools: &Tools, look: &Look, frame: &Frame, (ink, words): (u8, u8)) {
        let u = self.unit;
        let (w, h) = (frame.width as f32, frame.height as f32);
        let inset = 3.8 * u;
        self.name(
            tools,
            frame,
            look,
            Anchor::Middle,
            (w / 2.0, 10.5 * u),
            6.4 * u,
            w - inset * 2.0,
            words,
        );
        self.figures(
            tools,
            frame,
            look,
            (inset, 15.0 * u),
            (w - inset * 2.0, h - 36.0 * u),
            ink,
        );
        if look.fallen {
            self.flag(frame, (w / 2.0 - 2.6 * u, h - 15.5 * u), 6.0 * u, ink);
        }
        tools.letters.set(
            &mut self.canvas,
            frame,
            &look.note,
            (4.8 * u, Style::Slanted),
            Anchor::Middle,
            (w / 2.0, h - 7.0 * u),
            w - (HALO + 2.0) * 2.0 * u,
            ink,
        );
    }

    /// Hands on a dial, with the time and the words in the corners it leaves.
    fn with_dial(&mut self, tools: &Tools, place: usize, look: &Look, (ink, words): (u8, u8)) {
        let frame = self.halves[place];
        let u = self.unit;
        let (w, h) = (frame.width as f32, frame.height as f32);
        let small = |canvas: &mut Canvas, middle: Point, tall: f32, tone: u8| {
            tools.numerals.draw(
                canvas,
                &frame,
                &look.time,
                Setting::Even,
                (middle.0, middle.1 - tall),
                tall,
                tone,
            );
        };
        if w < h {
            let radius = (w / 2.0 - 4.3 * u).min((h - 29.0 * u) / 2.0);
            let middle = 13.0 * u + (h - 29.0 * u) / 2.0;
            self.name(
                tools,
                &frame,
                look,
                Anchor::Middle,
                (w / 2.0, 9.6 * u),
                5.8 * u,
                w - 8.0 * u,
                words,
            );
            dial::draw(
                &mut self.canvas,
                &frame,
                &tools.numerals,
                (w / 2.0, middle),
                radius,
                look.hands,
            );
            small(&mut self.canvas, (w / 2.0, h - 5.4 * u), 8.6 * u, ink);
            return;
        }
        let radius = h / 2.0 - 4.2 * u;
        let centre = (w / 2.0, h / 2.0);
        dial::draw(
            &mut self.canvas,
            &frame,
            &tools.numerals,
            centre,
            radius,
            look.hands,
        );
        // The words go to the foot of a half, or to its head when the button
        // is at the foot.
        let up = self.layout == Layout::Above && place == 0;
        let inset = 4.2 * u;
        // How far a line between two heights may run before it meets the dial.
        let room = |top: f32, foot: f32| {
            let near = if centre.1 < top {
                top - centre.1
            } else {
                (centre.1 - foot).max(0.0)
            };
            let half = (radius * radius - near * near).max(0.0).sqrt();
            w / 2.0 - half - inset - u
        };
        let high = 4.6 * u;
        let row = |up: bool, tall: f32| if up { inset + tall * 0.78 } else { h - inset };
        let y = row(up, high);
        self.name(
            tools,
            &frame,
            look,
            Anchor::Left,
            (inset, y),
            high,
            room(y - high * 0.75, y),
            words,
        );
        let y = row(up, 7.4 * u);
        let tall = (room(y - 5.6 * u, y) / width(&look.time, Setting::Even)).min(5.8 * u);
        let half = width(&look.time, Setting::Even) * tall / 2.0;
        small(&mut self.canvas, (w - inset - half, y), tall, words);
        let note = 3.9 * u;
        let y = row(!up, note);
        // Opposite the button, which is at the right of the upper half and
        // changes sides with the player across the table.
        let right = self.layout == Layout::Between && place == 1;
        tools.letters.set(
            &mut self.canvas,
            &frame,
            &look.note,
            (note, Style::Slanted),
            if right { Anchor::Right } else { Anchor::Left },
            (if right { w - inset } else { inset }, y),
            room(y - note * 0.75, y),
            ink,
        );
    }
}
