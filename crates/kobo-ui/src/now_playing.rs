//! What is being listened to, on a drawn page: its art, what it is called, how
//! far in it is, and the controls.
//!
//! The same for a book, a song or a broadcast. Whatever of it has no meaning
//! for one of those is left out by leaving it out of [`NowPlaying`]: a book
//! never opened has no place to show, and a broadcast has nowhere to skip to.
//!
//! It stands on the bare page. The art is the only thing on it with a ground
//! of its own, and the disc that plays the only thing that is filled, so those
//! are what somebody sees first.
#![allow(
    clippy::cast_precision_loss,
    reason = "a page is about a thousand units each way"
)]
use super::{Drawing, Glyph, Inks, Jacket, Letters, Part};

/// Between the art and the words beside it.
const BESIDE: i32 = 40;
/// Below the art, for the line that says how far in it is and its two times.
const FOOT: i32 = 100;
/// Half as wide as the disc that plays and pauses.
const DISC: i32 = 56;
/// As wide as the mark of a skip, and what is left on each side of the disc.
const SKIP: i32 = 72;
const APART: i32 = 48;
/// As tall as the one button of a thing that is not here to be played yet.
const BUTTON: i32 = 84;
/// How many places along its length a tap on the line can mean.
pub const SEEK_STEPS: i32 = 48;

const BLACK: [u8; 3] = [0; 3];
const WHITE: [u8; 3] = [255; 3];
const QUIET: [u8; 3] = [85; 3];

/// One thing being listened to.
#[derive(Clone, Copy, Debug)]
pub struct NowPlaying<'a> {
    pub art: Jacket<'a>,
    pub title: &'a str,
    pub author: &'a str,
    /// The chapter, or whatever part of it is on now.
    pub part: &'a str,
    /// What is known of one that has no place in it yet.
    pub state: &'a str,
    /// Whether it plays just now, or `None` for one that is not here to be
    /// played yet, which has a button to get it where the controls would be.
    pub playing: Option<bool>,
    pub place: Option<Listened<'a>>,
}

/// How far in it is.
#[derive(Clone, Copy, Debug)]
pub struct Listened<'a> {
    /// Of a thousand.
    pub read: u16,
    pub at: &'a str,
    pub left: &'a str,
}

/// Where the controls are, for a page to say what a tap on each does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Controls {
    /// The disc, or the room for a button where there is no disc.
    pub play: Part,
    pub back: Part,
    pub forward: Part,
    pub line: Part,
}

impl Controls {
    /// The part of the line that means `step` of [`SEEK_STEPS`].
    #[must_use]
    pub const fn step(&self, step: i32) -> Part {
        let from = self.line.width * step / SEEK_STEPS;
        let to = self.line.width * (step + 1) / SEEK_STEPS;
        Part::new(self.line.x + from, self.line.y, to - from, self.line.height)
    }
}

/// The largest part of the square at `x`, `y` that art of this shape fills
/// without losing an edge of it.
fn within((x, y): (i32, i32), side: i32, art: &Jacket) -> Part {
    let (Jacket::Own(art) | Jacket::Whole(art)) = art else {
        return Part::new(x, y, side, side);
    };
    let (wide, tall) = (i64::from(art.width.max(1)), i64::from(art.height.max(1)));
    let long = wide.max(tall);
    let of = |length: i64| i32::try_from(i64::from(side) * length / long).unwrap_or(side);
    Part::new(x, y, of(wide).max(1), of(tall).max(1))
}

impl NowPlaying<'_> {
    /// How tall a block is whose art is `side` each way.
    #[must_use]
    pub const fn height(&self, side: i32) -> i32 {
        side + if self.place.is_some() { FOOT } else { 0 }
    }

    /// How tall the art of `block` may be.
    const fn side(&self, block: Part) -> i32 {
        block.height - if self.place.is_some() { FOOT } else { 0 }
    }

    /// Where its controls are when it is drawn in `block`.
    #[must_use]
    pub fn controls(&self, block: Part) -> Controls {
        let side = self.side(block);
        let left = block.x + within((block.x, block.y), side, &self.art).width + BESIDE;
        let foot = block.y + side;
        let around =
            |x: i32, half: i32| Part::new(x - half, foot - DISC - half, half * 2, half * 2);
        // Set from the edge of the words, so the three read as one row that
        // belongs to them and not as three things in a corner.
        let skips = if self.place.is_some() {
            SKIP + APART
        } else {
            0
        };
        let play = left + skips + DISC;
        Controls {
            play: if self.playing.is_some() {
                around(play, DISC + 10)
            } else {
                Part::new(left, foot - BUTTON, block.x + block.width - left, BUTTON)
            },
            back: around(left + SKIP / 2, SKIP / 2 + 18),
            forward: around(play + DISC + APART + SKIP / 2, SKIP / 2 + 18),
            line: Part::new(block.x, foot + 12, block.width, 60),
        }
    }
}

impl Drawing {
    /// Draws what is being listened to in `block`, with what is played and
    /// what has been heard in `accent`.
    pub fn now_playing(&mut self, block: Part, accent: [u8; 3], what: &NowPlaying) {
        let side = what.side(block);
        let art = within((block.x, block.y), side, &what.art);
        self.jacket(art, what.art, what.title, what.author);
        let controls = what.controls(block);
        let x = art.x + art.width + BESIDE;
        let room = block.x + block.width - x;
        let until = match what.playing {
            Some(_) => middle(controls.play).1 - DISC - 20,
            None => controls.play.y - 20,
        };
        // Under the title, each on a line of its own and only when there is
        // something to say.
        let said = if what.place.is_none() { what.state } else { "" };
        let under = [(what.author, 29), (what.part, 27), (said, 27)];
        let below = under
            .iter()
            .filter(|(words, _)| !words.is_empty())
            .map(|(_, size)| size + 11)
            .sum::<i32>()
            + 12;
        let mut set = self.unbroken(what.title, Letters::Title, 46, room);
        while set > 34
            && self.count(what.title, Letters::Title, set, room)
                > (until - below - block.y) / (set * 124 / 100)
        {
            set -= 2;
        }
        // The top of the capitals, not of the line, is level with the art.
        let mut y = self.name(
            (x, block.y - set * 2 / 10),
            what.title,
            set,
            room,
            (4, until - below),
            BLACK,
        ) + 12;
        for (words, size) in under {
            if !words.is_empty() {
                let words = self.shortened(words, Letters::Plain, size, room);
                self.words((x, y), &words, Letters::Plain, size, QUIET);
                y += size + 11;
            }
        }
        if let Some(playing) = what.playing {
            self.round(middle(controls.play), DISC, accent);
            self.play_mark(middle(controls.play), DISC, playing, WHITE);
        }
        let Some(place) = what.place else {
            return;
        };
        for (button, glyph) in [
            (controls.back, Glyph::Rewind30),
            (controls.forward, Glyph::Forward30),
        ] {
            let (across, down) = middle(button);
            self.glyph((across - SKIP / 2, down - SKIP / 2), glyph, SKIP, BLACK);
        }
        let line = Part::new(block.x, block.y + side + 36, block.width, 8);
        let inks = Inks {
            bar: accent,
            rest: [204; 3],
            ..Inks::on(WHITE)
        };
        self.bar(line, place.read, inks);
        let y = line.y + line.height + 14;
        self.words((line.x, y), place.at, Letters::Plain, 27, QUIET);
        self.words_to(
            (line.x + line.width, y),
            place.left,
            Letters::Plain,
            27,
            QUIET,
        );
    }

    /// A thin line with a ring on it where the thing playing is, for a page
    /// that is only about that. `line` is as thick as the ring is wide.
    pub fn listened(&mut self, line: Part, read: u16, accent: [u8; 3]) {
        let radius = line.height / 2;
        let y = line.y + radius;
        let along = (line.width - 2 * radius) * i32::from(read.min(1000)) / 1000;
        let ring = line.x + radius + along;
        self.fill(Part::new(line.x, y - 2, line.width, 4), [136; 3]);
        self.fill(Part::new(line.x, y - 3, radius + along, 6), accent);
        self.round((ring, y), radius, accent);
        self.round((ring, y), radius - 4, WHITE);
    }

    /// The mark that plays, or the one that pauses once something does, as it
    /// stands on a disc of `radius`, and as large where there is no disc.
    pub fn play_mark(&mut self, middle: (i32, i32), radius: i32, playing: bool, ink: [u8; 3]) {
        if !playing {
            let (across, down, size) = (middle.0 as f32, middle.1 as f32, radius as f32);
            let part = Part::new(middle.0 - radius, middle.1 - radius, radius * 2, radius * 2);
            let (left, right, half) = (across - size * 0.286, across + size * 0.536, size * 0.5);
            let slope = half / (right - left);
            let length = 1.0_f32.hypot(slope);
            self.shape(part, ink, |x, y| {
                let slant = ((y - down).abs() - (right - x) * slope) / length;
                slant.max(left - x)
            });
            return;
        }
        let (wide, tall, gap) = (radius * 22 / 100, radius * 84 / 100, radius * 14 / 100);
        for x in [middle.0 - gap - wide, middle.0 + gap] {
            self.fill(Part::new(x, middle.1 - tall / 2, wide, tall), ink);
        }
    }

    fn round(&mut self, middle: (i32, i32), radius: i32, rgb: [u8; 3]) {
        let (across, down) = (middle.0 as f32, middle.1 as f32);
        let part = Part::new(middle.0 - radius, middle.1 - radius, radius * 2, radius * 2);
        self.shape(part, rgb, |x, y| {
            (x - across).hypot(y - down) - radius as f32
        });
    }
}

const fn middle(part: Part) -> (i32, i32) {
    (part.x + part.width / 2, part.y + part.height / 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ACROSS;

    const TITLES: [&str; 3] = [
        "Dracula",
        "The Strange Case of Dr Jekyll and Mr Hyde and Other Stories",
        "Honorificabilitudinitatibus",
    ];

    fn what<'a>(title: &'a str, art: Jacket<'static>) -> NowPlaying<'a> {
        NowPlaying {
            art,
            title,
            author: "Bram Stoker",
            part: "Chapter 3",
            state: "",
            playing: Some(false),
            place: Some(Listened {
                read: 400,
                at: "1:12:04",
                left: "2 h left",
            }),
        }
    }

    fn inside(inner: Part, outer: Part) -> bool {
        inner.x >= outer.x
            && inner.y >= outer.y
            && inner.x + inner.width <= outer.x + outer.width
            && inner.y + inner.height <= outer.y + outer.height
    }

    fn apart(a: Part, b: Part) -> bool {
        a.x + a.width <= b.x
            || b.x + b.width <= a.x
            || a.y + a.height <= b.y
            || b.y + b.height <= a.y
    }

    fn block(height: i32) -> Part {
        Part::new(48, 116, ACROSS - 96, height)
    }

    #[test]
    fn every_control_can_be_tapped_and_none_covers_another() {
        let shaped = |width, height| {
            Jacket::Whole(super::super::Art {
                width,
                height,
                grey: &[],
                colour: None,
            })
        };
        for side in [260, 300, 440] {
            for art in [
                shaped(500, 500),
                shaped(300, 500),
                shaped(500, 300),
                Jacket::Lettered([34; 3]),
            ] {
                let playing = what("Dracula", art);
                let block = block(playing.height(side));
                let controls = playing.controls(block);
                let all = [
                    controls.play,
                    controls.back,
                    controls.forward,
                    controls.line,
                    within((block.x, block.y), side, &playing.art),
                ];
                for (nth, one) in all.iter().enumerate() {
                    assert!(
                        inside(*one, Part::new(0, 0, ACROSS, block.y + block.height)),
                        "{nth} {one:?}"
                    );
                    for other in &all[..nth] {
                        assert!(apart(*one, *other), "{side}: {one:?} on {other:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn art_of_any_shape_is_shown_whole_in_the_same_square() {
        let shaped = |width, height| {
            let art = Jacket::Whole(super::super::Art {
                width,
                height,
                grey: &[],
                colour: None,
            });
            let part = within((48, 20), 300, &art);
            (part.width, part.height)
        };
        assert_eq!(shaped(500, 500), (300, 300));
        assert_eq!(shaped(400, 600), (200, 300));
        assert_eq!(shaped(600, 400), (300, 200));
    }

    #[test]
    fn what_is_not_here_yet_has_room_for_a_button_and_nothing_to_play() {
        let what = NowPlaying {
            playing: None,
            place: None,
            ..what("Dracula", Jacket::Lettered([34; 3]))
        };
        let block = block(what.height(300));
        let button = what.controls(block).play;
        assert_eq!(button.height, BUTTON);
        assert_eq!(button.y + button.height, block.y + block.height);
        assert_eq!(button.x + button.width, block.x + block.width);
    }

    #[test]
    fn the_steps_of_the_line_cover_it_without_a_gap() {
        let controls = what("Dracula", Jacket::Lettered([34; 3])).controls(block(400));
        let mut x = controls.line.x;
        for step in 0..SEEK_STEPS {
            assert_eq!(controls.step(step).x, x);
            x += controls.step(step).width;
        }
        assert_eq!(x, controls.line.x + controls.line.width);
    }

    #[test]
    fn nothing_is_written_over_the_controls_however_long_the_name() {
        for title in TITLES {
            let what = what(title, Jacket::Lettered([34; 3]));
            let play = what.controls(block(400)).play;
            let drawn = |title| {
                let mut page = Drawing::blank((1072, 1448));
                page.now_playing(block(400), [34; 3], &NowPlaying { title, ..what });
                page.finish().expect("a picture").into_grey()
            };
            let (long, short) = (drawn(title), drawn("A"));
            for y in play.y..play.y + play.height {
                let row = |page: &[u8]| {
                    let from = (y * 1072 + play.x) as usize;
                    page[from..from + play.width as usize].to_vec()
                };
                assert_eq!(row(&long), row(&short), "{title} at {y}");
            }
        }
    }
}
