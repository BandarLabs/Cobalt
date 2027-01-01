//! One figure of an engraving, cut out of its paper to stand on a flat ground.
//!
//! The ink comes from the same pictures the Store shows. Beside each is a small
//! mask that says where the figure ends, made by `art/source/figures.py`.

use crate::art::{shrink, Art};
use kobo_sdk::{Drawing, Part};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Figure {
    /// The White Rabbit and his watch.
    Rabbit,
    /// Alice in the armchair.
    #[cfg_attr(not(test), allow(dead_code))]
    Chair,
    /// Two of the chessmen.
    Kings,
    /// The Mock Turtle.
    Turtle,
    Humpty,
    /// The passenger in white paper.
    Reader,
    /// The footmen with their letter.
    Footmen,
    Gryphon,
}

/// Where a figure stands on its block, in the units of the page: how many of
/// them one pixel of the engraving takes, in thousandths, and where the top
/// left corner of the whole engraving would be.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stand {
    pub figure: Figure,
    pub scale: i32,
    pub x: i32,
    pub y: i32,
    pub flipped: bool,
}

/// How much of every pixel of a block the figure covers, and how much of that
/// is paper.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Cut {
    width: u32,
    height: u32,
    figure: Vec<u8>,
    paper: Vec<u8>,
}

/// The figure, its paper, and how many pixels each has across and down.
type Planes = (Vec<u8>, Vec<u8>, (usize, usize));

/// The largest a mask or an engraving is, either way.
const LARGEST: usize = 4096;

impl Figure {
    #[cfg(test)]
    const ALL: [Self; 8] = [
        Self::Rabbit,
        Self::Chair,
        Self::Kings,
        Self::Turtle,
        Self::Humpty,
        Self::Reader,
        Self::Footmen,
        Self::Gryphon,
    ];

    const fn art(self) -> Art {
        match self {
            Self::Rabbit => Art::Rabbit,
            Self::Chair => Art::Armchair,
            Self::Kings => Art::Chessmen,
            Self::Turtle | Self::Gryphon => Art::Turtle,
            Self::Humpty => Art::Humpty,
            Self::Reader => Art::Train,
            Self::Footmen => Art::Footmen,
        }
    }

    const fn mask(self) -> &'static [u8] {
        match self {
            Self::Rabbit => include_bytes!("../art/figures/rabbit.png"),
            Self::Chair => include_bytes!("../art/figures/chair.png"),
            Self::Kings => include_bytes!("../art/figures/kings.png"),
            Self::Turtle => include_bytes!("../art/figures/turtle.png"),
            Self::Humpty => include_bytes!("../art/figures/humpty.png"),
            Self::Reader => include_bytes!("../art/figures/reader.png"),
            Self::Footmen => include_bytes!("../art/figures/footmen.png"),
            Self::Gryphon => include_bytes!("../art/figures/gryphon.png"),
        }
    }

    /// The figure and its paper as two planes the size of the engraving, 0
    /// where there is some and 255 where there is none.
    ///
    /// On a dark ground the pale rim an engraver leaves outside his last line
    /// shows as a white outline, so there the edge is all ink.
    fn planes(self, dark: bool) -> Option<Planes> {
        let mask = kobo_image::decode_for_panel(self.mask(), false).ok()?;
        let drawn = kobo_image::decode_for_panel(self.art().packed(), false).ok()?;
        let size = (mask.width() as usize, mask.height() as usize);
        if (drawn.width() as usize, drawn.height() as usize) != size || size.0.max(size.1) > LARGEST
        {
            return None;
        }
        let figure: Vec<u8> = mask
            .grey()
            .iter()
            .map(|&level| if level > 192 { 255 } else { 0 })
            .collect();
        let paper = mask
            .grey()
            .iter()
            .zip(drawn.grey())
            .map(|(&place, &ink)| {
                let bare = place < 64 || (place <= 192 && !dark);
                if bare && ink > 0 {
                    0
                } else {
                    255
                }
            })
            .collect();
        Some((figure, paper, size))
    }
}

impl Stand {
    /// What of the figure falls on `block`, at the pixels it has on the page.
    pub fn cut(self, block: Part, pixels: (u32, u32), dark: bool) -> Option<Cut> {
        let (mut figure, mut paper, whole) = self.figure.planes(dark)?;
        if self.flipped {
            for plane in [&mut figure, &mut paper] {
                for row in plane.chunks_exact_mut(whole.0) {
                    row.reverse();
                }
            }
        }
        let scale = i64::from(self.scale.max(1));
        let source = |units: i32| i64::from(units) * 1000 / scale;
        let at = (source(-self.x), source(-self.y));
        let window = (
            usize::try_from(source(block.width)).ok()?.max(1),
            usize::try_from(source(block.height)).ok()?.max(1),
        );
        let out = (
            usize::try_from(pixels.0).ok()?,
            usize::try_from(pixels.1).ok()?,
        );
        let covered = |plane: &[u8]| -> Vec<u8> {
            shrink::<1>(plane, whole, at, window, out)
                .into_iter()
                .map(|none| 255 - none)
                .collect()
        };
        Some(Cut {
            width: pixels.0,
            height: pixels.1,
            figure: covered(&figure),
            paper: covered(&paper),
        })
    }
}

impl Cut {
    /// Prints it on the block it was cut for: all of it in ink, and then its
    /// paper, so that no light edge is left between the ink and the ground.
    pub fn print(&self, on: &mut Drawing, block: Part, ink: [u8; 3]) {
        let size = (self.width, self.height);
        on.stencil(block, size, &self.figure, ink);
        on.stencil(block, size, &self.paper, [255; 3]);
    }
}

#[cfg(test)]
mod tests {
    use super::{Figure, Stand};
    use kobo_sdk::Part;

    fn of(figure: Figure, dark: bool) -> super::Cut {
        let stand = Stand {
            figure,
            scale: 500,
            x: 0,
            y: 0,
            flipped: false,
        };
        stand
            .cut(Part::new(0, 0, 660, 480), (660, 480), dark)
            .expect("a figure")
    }

    #[test]
    fn every_figure_has_a_mask_as_large_as_its_engraving_and_both_tones_in_it() {
        for figure in Figure::ALL {
            let cut = of(figure, false);
            assert_eq!(cut.figure.len(), 660 * 480, "{figure:?}");
            let much = |plane: &[u8]| plane.iter().filter(|covered| **covered > 200).count();
            let (all, paper) = (much(&cut.figure), much(&cut.paper));
            assert!(all * 20 > cut.figure.len(), "{figure:?} is hardly there");
            assert!(all * 10 < cut.figure.len() * 9, "{figure:?} has no ground");
            assert!(paper > 0 && paper < all, "{figure:?} is one tone");
        }
    }

    #[test]
    fn paper_never_reaches_past_the_figure_and_stops_short_of_its_edge_on_a_dark_ground() {
        for figure in Figure::ALL {
            let (light, dark) = (of(figure, false), of(figure, true));
            assert_eq!(light.figure, dark.figure);
            for (all, paper) in light.figure.iter().zip(&light.paper) {
                assert!(paper <= all, "{figure:?}");
            }
            let sum = |plane: &[u8]| plane.iter().map(|&n| u64::from(n)).sum::<u64>();
            assert!(sum(&dark.paper) < sum(&light.paper), "{figure:?}");
        }
    }

    #[test]
    fn a_flipped_figure_is_the_same_one_the_other_way_round() {
        let stand = |flipped| Stand {
            figure: Figure::Gryphon,
            scale: 1000,
            x: 0,
            y: 0,
            flipped,
        };
        let block = Part::new(0, 0, 1320, 829);
        let cut = |flipped| {
            stand(flipped)
                .cut(block, (1320, 829), true)
                .expect("a figure")
        };
        let (plain, mut turned) = (cut(false), cut(true));
        assert_ne!(plain.figure, turned.figure);
        for row in turned.figure.chunks_exact_mut(1320) {
            row.reverse();
        }
        assert_eq!(plain.figure, turned.figure);
    }
}
