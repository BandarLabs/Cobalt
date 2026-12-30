//! Pictures among the letters, where the computer has its own in color.
//!
//! The face that comes along shows them as black outlines, which is right on
//! paper. Whoever has better ones lends them to the book. A sign then has a
//! number of its own above all that a face of ours has, and by it the picture
//! is found, and the outline for where only a shape will do.

use super::{bundled, FaceId, FontBook, Shelf};
use crate::scene::{Image, Rect, Run};
use std::collections::HashMap;
use std::rc::Rc;

/// Where a picture is for text of some size that begins at 0 on a line at 0,
/// all in the unit of that size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub left: f32,
    /// How far it goes below the line.
    pub below: f32,
    /// How wide and high it is.
    pub side: f32,
    /// Where the next letter begins.
    pub wide: f32,
}
pub trait Pictures {
    /// What a sign with all that belongs to it is known by here, if it is.
    fn number(&self, sign: &str) -> Option<u16>;
    fn room(&self, size: f32) -> Room;
    /// The picture for a place that is so many pixels high.
    fn image(&self, number: u16, pixels: f32) -> Option<Image>;
}

/// The numbers of signs begin here.
pub(super) const FIRST: u16 = 30_000;

/// The signs of the text so far.
#[derive(Default)]
pub(super) struct Lent {
    pub by: Option<Rc<dyn Pictures>>,
    /// The number each has where it comes from, and in our own face.
    all: Vec<[u16; 2]>,
    known: HashMap<u16, u16>,
}
impl Lent {
    /// The number of a sign from now on. `None` when there are too many.
    pub fn add(&mut self, number: u16, own: u16) -> Option<u16> {
        if let Some(id) = self.known.get(&number) {
            return Some(*id);
        }
        let id = u16::try_from(self.all.len()).ok()?.checked_add(FIRST)?;
        self.all.push([number, own]);
        self.known.insert(number, id);
        Some(id)
    }
    pub fn get(&self, id: u16) -> Option<[u16; 2]> {
        let at = id.checked_sub(FIRST)?;
        self.all.get(usize::from(at)).copied()
    }
    /// How much more room a picture takes than one of ours at some size.
    pub fn more(&self, size: f32) -> f32 {
        let room = self.by.as_ref().map(|p| p.room(size).wide);
        room.map_or(0.0, |w| w - size)
    }
}
impl Shelf {
    /// The sign that a number of a face stands for.
    pub(super) fn lent(&self, face: FaceId, id: u16) -> Option<[u16; 2]> {
        let file = self.faces.get(usize::from(face.0))?.file;
        let is_ours = self.bundled.get(&bundled::EMOJI) == Some(&file);
        self.lent.get(id).filter(|_| is_ours)
    }
}

impl FontBook {
    /// Shows signs with these pictures from now on.
    pub fn with_pictures(self, all: Rc<dyn Pictures>) -> Self {
        self.shelf.borrow_mut().lent.by = Some(all);
        self
    }
    /// Whether there may be such pictures among the letters of a face.
    pub(super) fn has_pictures(&self, face: FaceId) -> bool {
        self.shelf.borrow().lent(face, FIRST).is_some()
    }
    /// The picture that a run has in place of one of its letters, and where
    /// that is from where the letter begins. `by` is how much larger it is
    /// shown.
    pub fn picture(&self, run: &Run, id: u16, by: f32) -> Option<(Image, Rect)> {
        let (from, number) = {
            let shelf = self.shelf.borrow();
            let [number, _] = shelf.lent(run.face, id)?;
            (shelf.lent.by.clone()?, number)
        };
        // Ours are drawn smaller than the text they are in.
        let room = from.room(run.size / bundled::PICTURES);
        let to = Rect {
            at: [room.left, room.below - room.side],
            size: [room.side; 2],
        };
        let mut image = from.image(number, room.side * by)?;
        let alpha = u32::from(run.color.0[3]);
        if alpha < 255 {
            let mut rgba = image.rgba.to_vec();
            for dot in rgba.chunks_exact_mut(4) {
                dot[3] = (u32::from(dot[3]) * alpha / 255) as u8;
            }
            image.rgba = rgba.into();
        }
        Some((image, to))
    }
    /// The pictures of some runs, each with its place, and the runs without
    /// them.
    pub fn apart(&self, runs: &[Run], by: f32) -> (Vec<(Image, Rect)>, Vec<Run>) {
        let mut all = Vec::new();
        let mut rest = Vec::with_capacity(runs.len());
        for run in runs {
            if !self.has_pictures(run.face) {
                rest.push(run.clone());
                continue;
            }
            let mut plain = Vec::new();
            for g in run.glyphs.iter() {
                match self.picture(run, g.id, by) {
                    Some((image, to)) => {
                        let at = [0, 1].map(|i| run.at[i] + g.at[i] + to.at[i]);
                        all.push((image, Rect { at, ..to }));
                    }
                    None => plain.push(*g),
                }
            }
            if !plain.is_empty() {
                rest.push(Run {
                    glyphs: plain.into(),
                    ..run.clone()
                });
            }
        }
        (all, rest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Color;
    use kobo_flow::style::Font;
    use kobo_flow::Fonts;

    /// Knows a face with a smile and a thumb with a skin.
    struct Two;
    impl Pictures for Two {
        fn number(&self, sign: &str) -> Option<u16> {
            ["😀", "👍🏽"]
                .iter()
                .position(|s| *s == sign)
                .map(|n| n as u16)
        }
        fn room(&self, size: f32) -> Room {
            Room {
                left: 1.0,
                below: 4.0,
                side: size + 4.0,
                wide: size + 6.0,
            }
        }
        fn image(&self, number: u16, pixels: f32) -> Option<Image> {
            let side = pixels as u32;
            Some(Image {
                size: [side; 2],
                rgba: vec![number as u8 + 200; (side * side * 4) as usize].into(),
            })
        }
    }
    fn font() -> Font {
        Font {
            size: 16.0,
            ..Font::default()
        }
    }

    #[test]
    fn a_sign_takes_the_room_of_the_picture_that_is_lent_for_it() {
        let (own, lent) = (FontBook::new(), FontBook::new().with_pictures(Rc::new(Two)));
        let more = |s: &str| (lent.width(&font(), s) - own.width(&font(), s)).round();
        assert_eq!([more("Word"), more("😀"), more("a😀b👍🏽")], [0.0, 6.0, 12.0]);
        // One that nobody lends stays as it was.
        assert_eq!(more("🐨"), 0.0);
    }
    #[test]
    fn pictures_stand_between_the_letters_and_keep_an_outline_of_ours() {
        let book = FontBook::new().with_pictures(Rc::new(Two));
        let ink = Color([0, 0, 0, 255]);
        let runs = book.runs(&font(), "a😀🐨👍🏽b", [10.0, 50.0], ink);
        let (all, rest) = book.apart(&runs, 2.0);
        assert_eq!(
            all.iter().map(|p| p.0.rgba[0]).collect::<Vec<_>>(),
            [200, 201]
        );
        assert_eq!(all[0].0.size, [40, 40]);
        assert_eq!(all[0].1.size, [20.0, 20.0]);
        assert_eq!(all[0].1.at[1], 34.0);
        // The one after it begins where its room ends.
        assert!((all[1].1.at[0] - all[0].1.at[0] - 38.0).abs() < 0.5);
        assert_eq!(rest.iter().map(|r| r.glyphs.len()).sum::<usize>(), 3);
        let of = |r: &Run| {
            r.glyphs
                .iter()
                .find(|g| g.id >= FIRST)
                .map(|g| (r.face, g.id))
        };
        let (face, id) = runs.iter().find_map(of).expect("one of them");
        assert!(book.outline(face, id).is_some());
    }
    #[test]
    fn text_that_is_seen_through_has_pictures_that_are_too() {
        let book = FontBook::new().with_pictures(Rc::new(Two));
        let runs = book.runs(&font(), "😀", [0.0; 2], Color([0, 0, 0, 51]));
        let (all, _) = book.apart(&runs, 1.0);
        assert_eq!(all[0].0.rgba[..4], [200, 200, 200, 40]);
    }
}
