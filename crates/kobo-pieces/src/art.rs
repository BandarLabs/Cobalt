//! The engraved figures: court cards and the faces of tiles.
//!
//! They are far too fine to be written out as outlines, so `tools/art.py`
//! turns the drawings into pictures several times the size a piece is drawn
//! at, and they are brought down here to the size that is wanted.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
use crate::draw::PAPER;

/// A collection of pictures in one file, with a list of what is where.
pub struct Album {
    index: &'static str,
    data: &'static [u8],
}

pub const COURTS: Album = Album {
    index: include_str!("../assets/courts.txt"),
    data: include_bytes!("../assets/courts.bin"),
};

pub const TILES: Album = Album {
    index: include_str!("../assets/tiles.txt"),
    data: include_bytes!("../assets/tiles.bin"),
};

/// A picture at the size it was stored in.
#[derive(Clone, Debug)]
pub struct Art {
    pub width: i32,
    pub height: i32,
    grey: Vec<u8>,
}

impl Album {
    /// `None` for a name that is not in the album, which leaves a blank
    /// rather than stopping a game.
    pub fn open(&self, name: &str) -> Option<Art> {
        let line = self
            .index
            .lines()
            .find(|line| line.split(' ').next() == Some(name))?;
        let mut numbers = line.split(' ').skip(3).map(str::parse::<usize>);
        let (from, length) = (numbers.next()?.ok()?, numbers.next()?.ok()?);
        let picture = kobo_image::decode(self.data.get(from..from.checked_add(length)?)?).ok()?;
        Some(Art {
            width: i32::try_from(picture.width()).ok()?,
            height: i32::try_from(picture.height()).ok()?,
            grey: picture.into_grey(),
        })
    }
}

impl Art {
    /// The mean grey of a box given in the picture's own pixels, counting the
    /// part of each pixel that is inside. What is outside is paper.
    pub fn mean(&self, (left, right): (f32, f32), (top, foot): (f32, f32)) -> u8 {
        let area = (right - left) * (foot - top);
        if area <= 0.0 {
            return PAPER;
        }
        let part = |at: i32, from: f32, to: f32| {
            (((at + 1) as f32).min(to) - (at as f32).max(from)).max(0.0)
        };
        let mut sum = 0.0;
        let mut seen = 0.0;
        for y in (top.floor().max(0.0) as i32)..(foot.ceil() as i32).min(self.height) {
            let tall = part(y, top, foot);
            let row = &self.grey[(y * self.width) as usize..((y + 1) * self.width) as usize];
            for x in (left.floor().max(0.0) as i32)..(right.ceil() as i32).min(self.width) {
                let covered = tall * part(x, left, right);
                sum += covered * f32::from(row[x as usize]);
                seen += covered;
            }
        }
        let paper = (area - seen).max(0.0) * f32::from(PAPER);
        ((sum + paper) / area).round().clamp(0.0, 255.0) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_picture_opens_at_the_size_the_list_says() {
        for (album, count) in [(&COURTS, 12), (&TILES, 33)] {
            let mut names = 0;
            for line in album.index.lines() {
                let words: Vec<_> = line.split(' ').collect();
                let art = album.open(words[0]).expect(line);
                assert_eq!(art.width.to_string(), words[1], "{line}");
                assert_eq!(art.height.to_string(), words[2], "{line}");
                names += 1;
            }
            assert_eq!(names, count);
        }
        assert!(TILES.open("joker").is_none());
    }

    #[test]
    fn a_mean_counts_the_part_of_a_pixel_that_is_inside() {
        let art = Art {
            width: 2,
            height: 1,
            grey: vec![0, 255],
        };
        assert_eq!(art.mean((0.0, 1.0), (0.0, 1.0)), 0);
        assert_eq!(art.mean((0.5, 1.5), (0.0, 1.0)), 128);
        assert_eq!(art.mean((-1.0, 1.0), (0.0, 1.0)), 128);
        assert_eq!(art.mean((5.0, 6.0), (0.0, 1.0)), PAPER);
        assert_eq!(art.mean((1.0, 1.0), (0.0, 1.0)), PAPER);
    }
}
