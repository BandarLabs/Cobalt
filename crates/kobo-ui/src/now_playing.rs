//! What is being listened to, across the top of a drawn page: its art, what
//! it is called, how far in it is, and the controls.
//!
//! The same for a book, a song or a broadcast. Whatever of it has no meaning
//! for one of those is left out by leaving it out of [`NowPlaying`]: a book
//! never opened has no place to show, and a broadcast has nowhere to skip to.
#![allow(
    clippy::cast_precision_loss,
    reason = "a page is about a thousand units each way"
)]
use super::{Drawing, Inks, Jacket, Letters, Part};

/// From the edges of the block to what is in it.
const PAD: i32 = 52;
/// Below the art, for the line that says how far in it is and its two times.
const FOOT: i32 = 128;
/// Half as wide as the disc that plays and pauses, and as the ring of a skip.
const DISC: i32 = 62;
const RING: i32 = 38;
/// How many places along its length a tap on the line can mean.
pub const SEEK_STEPS: i32 = 48;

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
    /// played yet, which has no controls.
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

impl NowPlaying<'_> {
    /// Its art within a block this tall: as tall as there is room for and as
    /// wide as that makes it, so a square one is square.
    fn art_part(&self, height: i32) -> Part {
        let tall = height - PAD - FOOT;
        let wide = match self.art {
            Jacket::Own(_) | Jacket::Lettered(_) => tall * 2 / 3,
            Jacket::Whole(art) => {
                let wide = i64::from(tall) * i64::from(art.width) / i64::from(art.height.max(1));
                i32::try_from(wide).unwrap_or(tall).clamp(tall / 2, tall)
            }
        };
        Part::new(PAD, PAD, wide, tall)
    }

    /// Where its controls are in a block this tall, `across` units wide.
    #[must_use]
    pub fn controls(&self, across: i32, height: i32) -> Controls {
        let art = self.art_part(height);
        let left = art.x + art.width + 48;
        let y = art.y + art.height - DISC;
        // Set from the edge of the words, so the three read as one row that
        // belongs to them and not as three things in a corner.
        let play = left + DISC + self.place.map_or(0, |_| 2 * RING + 44);
        let around = |x: i32, half: i32| Part::new(x - half, y - half, half * 2, half * 2);
        Controls {
            play: around(play, DISC + 14),
            back: around(left + RING, RING + 22),
            forward: around(play + DISC + 44 + RING, RING + 22),
            line: Part::new(PAD, height - FOOT + 14, across - 2 * PAD, 56),
        }
    }
}

impl Drawing {
    /// Draws what is being listened to across the page from its top.
    pub fn now_playing(&mut self, height: i32, ground: [u8; 3], what: &NowPlaying) {
        self.block(Part::new(0, 0, self.across(), height), ground);
        let inks = Inks::on(ground);
        let art = what.art_part(height);
        self.jacket(art, what.art, what.title, what.author);
        let controls = what.controls(self.across(), height);
        let x = art.x + art.width + 48;
        let room = self.across() - x - PAD;
        let until = what
            .playing
            .map_or(art.y + art.height, |_| middle(controls.play).1 - DISC - 24);
        let part = if what.part.is_empty() { 0 } else { 46 };
        let author = if what.author.is_empty() { 0 } else { 48 };
        // As large as three lines of it go.
        let mut size = self.unbroken(what.title, Letters::Title, 68, room);
        while size > 34
            && self.count(what.title, Letters::Title, size, room)
                > (until - part - author - art.y) / (size * 122 / 100)
        {
            size -= 2;
        }
        let y = self.name(
            (x, art.y - 14),
            what.title,
            size,
            room,
            (4, until - part - author),
            inks.title,
        );
        let said = self.shortened(what.author, Letters::Plain, 31, room);
        self.words((x, y + 6), &said, Letters::Plain, 31, inks.quiet);
        let said = self.shortened(what.part, Letters::Plain, 29, room);
        self.words((x, y + 6 + author), &said, Letters::Plain, 29, inks.title);

        if let Some(playing) = what.playing {
            self.disc(middle(controls.play), playing, inks.title, ground);
        }
        let line = Part::new(PAD, controls.line.y + 22, controls.line.width, 12);
        let Some(place) = what.place else {
            let said = self.shortened(what.state, Letters::Plain, 31, line.width);
            self.words((PAD, line.y - 6), &said, Letters::Plain, 31, inks.title);
            return;
        };
        for (button, forward) in [(controls.back, false), (controls.forward, true)] {
            self.skip(middle(button), forward, inks.title);
        }
        self.bar(line, place.read, inks);
        let knob = line.x + 14 + (line.width - 28) * i32::from(place.read.min(1000)) / 1000;
        self.round((knob, line.y + 6), 15, inks.bar);
        let y = line.y + 32;
        self.words((PAD, y), place.at, Letters::Plain, 28, inks.title);
        self.words_to(
            (PAD + line.width, y),
            place.left,
            Letters::Plain,
            28,
            inks.title,
        );
    }

    /// The disc a tap plays or pauses with.
    fn disc(&mut self, middle: (i32, i32), playing: bool, disc: [u8; 3], mark: [u8; 3]) {
        if !playing {
            self.play(middle, DISC, disc, mark);
            return;
        }
        self.round(middle, DISC, disc);
        for x in [middle.0 - 22, middle.0 + 8] {
            self.fill(Part::new(x, middle.1 - 26, 14, 52), mark);
        }
    }

    fn round(&mut self, middle: (i32, i32), radius: i32, rgb: [u8; 3]) {
        let (across, down) = (middle.0 as f32, middle.1 as f32);
        let part = Part::new(middle.0 - radius, middle.1 - radius, radius * 2, radius * 2);
        self.shape(part, rgb, |x, y| {
            (x - across).hypot(y - down) - radius as f32
        });
    }

    /// Half a minute either way: an arrow round the number.
    fn skip(&mut self, middle: (i32, i32), forward: bool, rgb: [u8; 3]) {
        let (across, down) = (middle.0 as f32, middle.1 as f32);
        let radius = RING as f32 - 6.0;
        let part = Part::new(
            middle.0 - RING,
            middle.1 - RING - 10,
            RING * 2,
            RING * 2 + 10,
        );
        // Drawn as the one forward, and the other way about for back.
        let turned = move |x: f32| if forward { x - across } else { across - x };
        self.shape(part, rgb, |x, y| {
            let (x, y) = (turned(x), y - down);
            let ring = (x.hypot(y) - radius).abs() - 2.5;
            // Open for a sixth of the way round, after the point.
            let open = (x.atan2(-y).to_degrees() - 32.0).abs() - 30.0;
            if open < 0.0 {
                4.0
            } else {
                ring
            }
        });
        self.shape(part, rgb, |x, y| {
            let (x, y) = (turned(x) + 3.0, (y - down + radius).abs());
            // A point facing the way it turns, its foot on the ring.
            (x * 0.6 + y - 12.0).mul_add(0.857, 0.0).max(-x)
        });
        let size = 27;
        let wide = self.width("30", Letters::Title, size);
        self.words(
            (
                middle.0 - wide / 2,
                middle.1 - size * 1177 / 1000 + size * 35 / 100,
            ),
            "30",
            Letters::Title,
            size,
            rgb,
        );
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

    fn within(inner: Part, outer: Part) -> bool {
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

    #[test]
    fn every_control_can_be_tapped_and_none_covers_another() {
        let square = Jacket::Whole(super::super::Art {
            width: 500,
            height: 500,
            grey: &[],
            colour: None,
        });
        for height in [560, 620, 700] {
            for art in [square, Jacket::Lettered([34; 3])] {
                let playing = what("Dracula", art);
                let controls = playing.controls(ACROSS, height);
                let all = [
                    controls.play,
                    controls.back,
                    controls.forward,
                    controls.line,
                    playing.art_part(height),
                ];
                for (nth, one) in all.iter().enumerate() {
                    assert!(
                        within(*one, Part::new(0, 0, ACROSS, height)),
                        "{nth} {one:?}"
                    );
                    for other in &all[..nth] {
                        assert!(apart(*one, *other), "{height}: {one:?} on {other:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_steps_of_the_line_cover_it_without_a_gap() {
        let controls = what("Dracula", Jacket::Lettered([34; 3])).controls(ACROSS, 620);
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
            let play = what.controls(ACROSS, 620).play;
            let drawn = |title| {
                let mut page = Drawing::blank((1072, 1448));
                page.now_playing(620, [51; 3], &NowPlaying { title, ..what });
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
