//! Scenes with numbers that no page means to have. What lays out a page makes
//! few of them, but one that ends in a panic would close the whole program.

use super::*;
use crate::scene::{Glyph, Lean, Run, Stick, Tint, TintStep};
use crate::trials;
use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::{Duration, Instant};

const NUMBERS: &[f32] = &[
    0.0,
    -0.0,
    1.0,
    3.0,
    0.3,
    40.0,
    40.0,
    250.0,
    -7.0,
    1e-30,
    -1e-6,
    1e5,
    16_777_217.0,
    2_147_483_648.0,
    -2_147_483_648.0,
    1e30,
    f32::MIN_POSITIVE,
    f32::MAX,
    f32::MIN,
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::NAN,
];
const STYLES: &[LineStyle] = &[
    LineStyle::None,
    LineStyle::Solid,
    LineStyle::Dashed,
    LineStyle::Dotted,
    LineStyle::Double,
    LineStyle::Groove,
    LineStyle::Ridge,
    LineStyle::Inset,
    LineStyle::Outset,
    LineStyle::Wavy,
];

struct Dice(u64);
impl Dice {
    fn next(&mut self) -> u64 {
        // Any row of numbers does, as long as it is the same one each time.
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.next() as usize % of.len()]
    }
    fn is(&mut self, of: u64) -> bool {
        self.next() % of == 0
    }
    /// Most numbers are ones a page has, or nothing would be painted at all.
    fn number(&mut self) -> f32 {
        if self.is(3) {
            self.one(NUMBERS)
        } else {
            (self.next() % 900) as f32 / 10.0
        }
    }
    fn numbers<const N: usize>(&mut self) -> [f32; N] {
        std::array::from_fn(|_| self.number())
    }
    fn color(&mut self) -> Color {
        Color(self.next().to_le_bytes()[..4].try_into().expect("four"))
    }
    fn rect(&mut self) -> Rect {
        Rect {
            at: self.numbers(),
            size: self.numbers(),
        }
    }
    fn shape(&mut self) -> Shape {
        Shape {
            rect: self.rect(),
            radii: if self.is(2) {
                Default::default()
            } else {
                std::array::from_fn(|_| self.numbers())
            },
            bends: std::array::from_fn(|_| match self.next() % 4 {
                0 => crate::scene::Bend::new(self.number()),
                1 => crate::scene::Bend::new(f32::NEG_INFINITY),
                2 => crate::scene::Bend::new(f32::INFINITY),
                _ => Default::default(),
            }),
        }
    }
    fn stops(&mut self) -> Vec<(f32, Color)> {
        let count = self.next() % 4;
        let one = |d: &mut Dice| (d.number() / 40.0, d.color());
        (0..count).map(|_| one(self)).collect()
    }
    fn brush(&mut self) -> Brush {
        let (stops, repeats) = (self.stops(), self.is(2));
        match self.next() % 4 {
            0 => Brush::Solid(self.color()),
            1 => Brush::Linear {
                from: self.numbers(),
                to: self.numbers(),
                stops,
                repeats,
            },
            2 => Brush::Radial {
                at: self.numbers(),
                radii: self.numbers(),
                stops,
                repeats,
            },
            _ => Brush::Conic {
                at: self.numbers(),
                angle: self.number(),
                stops,
                repeats,
            },
        }
    }
    fn image(&mut self) -> Image {
        // Some say a size that they do not have.
        let size = [self.one(&[1, 2, 9, 40]), self.one(&[1, 3, 9, 40])];
        let bytes = size[0] as usize * size[1] as usize * self.one(&[1, 2, 4]);
        Image {
            size: match self.next() % 9 {
                0 => [u32::MAX; 2],
                1 => [0, 9],
                _ => size,
            },
            rgba: (0..bytes).map(|i| i as u8).collect(),
        }
    }
    fn run(&mut self) -> Run {
        let one = |d: &mut Dice| Glyph {
            id: d.one(&[0, 5, 36, 40, 70, u16::MAX]),
            at: d.numbers(),
        };
        Run {
            face: crate::fonts::FaceId(self.one(&[0, 1, 2, 9999])),
            size: self.number(),
            at: self.numbers(),
            glyphs: (0..3).map(|_| one(self)).collect(),
            color: self.color(),
            fake_bold: self.is(3),
            fake_italic: self.is(3),
            stroke: if self.is(6) { self.number() } else { 0.0 },
            edged: self.is(6),
            blur: if self.is(2) { 0.0 } else { self.number() },
        }
    }
    fn layer(&mut self, deep: u32) -> Layer {
        Layer {
            mover: 0,
            clip: self.is(3).then(|| self.shape()),
            opacity: self.is(3).then(|| self.number() / 40.0),
            matrix: self.is(3).then(|| self.numbers()),
            lean: self.is(4).then(|| Lean {
                at: self.numbers(),
                by: self.numbers(),
            }),
            filter: self.is(4).then(|| self.numbers()),
            tint: self.is(4).then(|| {
                let mut mix = [0.0; 20];
                mix.iter_mut().for_each(|m| *m = self.number());
                let curves = [
                    vec![self.number(), self.number()],
                    vec![],
                    vec![],
                    vec![0.5],
                ];
                let one = |step| Tint {
                    steps: vec![step],
                    linear: self.is(2),
                };
                [TintStep::Mix(mix), TintStep::Curves(curves)]
                    .map(one)
                    .into()
            }),
            blur: if self.is(4) { self.number() } else { 0.0 },
            apart: self.is(4),
            shadow: self.is(4).then(|| DropShadow {
                offset: self.numbers(),
                sigma: self.number(),
                color: self.color(),
            }),
            corners: self.is(4).then(|| (0..4).map(|_| self.numbers()).collect()),
            is_odd: self.is(2),
            mask: self.is(4).then(|| self.items(deep + 1).into()),
            blend: match self.is(4) {
                true => [
                    Blend::Difference,
                    Blend::PlusLighter,
                    Blend::Beyond,
                    Blend::Either,
                ][(self.next() % 4) as usize],
                false => Blend::Normal,
            },
            stick: self.is(4).then(|| Stick {
                top: self.is(2).then(|| self.number()),
                bottom: self.is(2).then(|| self.number()),
                least: self.number(),
                most: self.number(),
            }),
        }
    }
    fn items(&mut self, deep: u32) -> Vec<Item> {
        let mut all = Vec::new();
        for _ in 0..1 + self.next() % 3 {
            self.add(&mut all, deep);
        }
        all
    }
    fn add(&mut self, all: &mut Vec<Item>, deep: u32) {
        let item = match self.next() % if deep < 3 { 10 } else { 8 } {
            0 => Item::Fill {
                shape: self.shape(),
                brush: self.brush(),
            },
            1 => Item::Border {
                shape: self.shape(),
                widths: self.numbers(),
                styles: std::array::from_fn(|_| self.one(STYLES)),
                colors: std::array::from_fn(|_| self.color()),
            },
            2 => self.glass(),
            3 => Item::Shadow {
                shape: self.shape(),
                offset: self.numbers(),
                blur: self.number(),
                spread: self.number(),
                color: self.color(),
                inset: self.is(2),
            },
            4 => {
                let mut all = vec![Item::Text(self.run())];
                for _ in 0..self.one(&[0, 1, 5]) {
                    Item::add_text(&mut all, self.run());
                }
                all.pop().expect("there is one at least")
            }
            5 => {
                let mut all = Vec::new();
                let look = (self.number(), self.one(STYLES), self.color());
                for _ in 0..self.one(&[1, 1, 4]) {
                    Item::add_stroke(&mut all, look, self.numbers(), self.number());
                }
                all.pop().expect("there is one at least")
            }
            6 | 7 => Item::Image {
                image: self.image(),
                to: self.rect(),
                shown: self.shape(),
                repeats: [self.is(2), self.is(2)],
                pixelated: self.is(3),
            },
            8 => Item::Tiles {
                items: self.items(deep + 1).into(),
                tile: self.rect(),
                step: self.numbers(),
                shown: self.shape(),
            },
            _ => {
                all.push(Item::layer(self.layer(deep)));
                all.extend(self.items(deep + 1));
                Item::Pop
            }
        };
        all.push(item);
    }
    fn glass(&mut self) -> Item {
        Item::Glass {
            shape: self.shape(),
            blur: self.number(),
            filter: self.numbers(),
            tint: None,
            through: self.is(2),
        }
    }
}

/// Paints scenes for so long. It goes on after one that ends in a panic, as
/// each place where one ends counts.
fn try_many(most: Duration) {
    trials::keep_places();
    let first = std::env::var("SEED").ok().and_then(|s| s.parse().ok());
    let fonts = FontBook::new();
    let mut painter = Painter::new();
    painter.set_paper(true);
    let mut dice = Dice(first.unwrap_or(1));
    let mut found = BTreeMap::new();
    let start = Instant::now();
    let mut count = 0;
    while start.elapsed() < most {
        let from = dice.0;
        trials::now(format!("SEED={from}"));
        let scene = Scene {
            size: dice.numbers(),
            ground: dice.color(),
            items: dice.items(0),
            fixed: dice.items(1),
            between: vec![(dice.one(&[0, 1, 9]), dice.one(&[0, 1, u32::MAX]))],
            ..Scene::default()
        };
        let window = Window {
            top: dice.one(&[0.0, 0.0, 40.0, -7.0, 1e5, 1e7]),
            width: dice.one(&[90, 1, 300]),
            height: dice.one(&[90, 1, 300]),
            scale: dice.one(&[1.0, 2.0, 0.3, 1.37]),
            fixed: dice.is(2),
            stuck: dice.is(2),
            color: dice.is(2),
        };
        let one = Instant::now();
        let painted = catch_unwind(AssertUnwindSafe(|| {
            painter.paint(&scene, &Bands::of(&scene), &fonts, window);
        }));
        let took = one.elapsed();
        if painted.is_err() {
            let place = trials::last_place();
            found.entry(place).or_insert((from, took));
        } else if took > Duration::from_secs(3) {
            found.entry("too long".into()).or_insert((from, took));
        }
        count += 1;
    }
    let _ = std::panic::take_hook();
    println!("{count} scenes");
    // The numbers are those to give as SEED.
    assert!(found.is_empty(), "{found:#?}");
}
#[test]
fn scenes_with_numbers_that_nobody_means_are_painted_without_harm() {
    try_many(Duration::from_secs(3));
}
#[test]
#[ignore = "takes as many seconds as SECONDS says"]
fn a_minute_of_scenes_with_numbers_that_nobody_means_does_no_harm() {
    trials::watch_memory();
    try_many(trials::long());
}
