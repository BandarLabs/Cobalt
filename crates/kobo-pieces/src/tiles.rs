//! A set of mahjong tiles at one size.
use crate::art::TILES;
use crate::draw::{Canvas, Mask, INK, PAPER};
use crate::kept::kept;
use crate::print::letters;

/// How many different tiles there are: nine in each of three suits, four
/// winds and three dragons.
pub const KINDS: u8 = 34;

/// One face, numbered 0 to 33: characters one to nine, dots one to nine,
/// bamboo one to nine, the winds east, south, west and north, then the red,
/// green and white dragons.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Kind(u8);

const NUMBERS: [&str; 9] = [
    "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
];
const WINDS: [&str; 4] = ["east", "south", "west", "north"];

impl Kind {
    /// `None` for a number that is not a tile.
    #[must_use]
    pub const fn from_index(index: u8) -> Option<Self> {
        if index < KINDS {
            Some(Self(index))
        } else {
            None
        }
    }

    #[must_use]
    pub const fn index(self) -> u8 {
        self.0
    }

    /// The tile as a sentence says it: "seven of dots".
    #[must_use]
    pub fn name(self) -> String {
        let number = NUMBERS[usize::from(self.0 % 9)];
        match self.0 {
            0..=8 => format!("{number} of characters"),
            9..=17 => format!("{number} of dots"),
            18..=26 => format!("{number} of bamboo"),
            27..=30 => format!("{} wind", WINDS[usize::from(self.0 - 27)]),
            31 => "red dragon".to_owned(),
            32 => "green dragon".to_owned(),
            _ => "white dragon".to_owned(),
        }
    }

    /// The small figure in the corner of the signs, for a player who does not
    /// read them. Dots and bamboo can be counted, and the dragons need none:
    /// there are three and they look nothing alike.
    fn corner(self) -> &'static str {
        match self.0 {
            0..=26 => ["1", "2", "3", "4", "5", "6", "7", "8", "9"][usize::from(self.0 % 9)],
            27..=30 => ["E", "S", "W", "N"][usize::from(self.0 - 27)],
            _ => "",
        }
    }
}

/// `part` hundredths of `whole`, to the nearest pixel.
const fn share(whole: i32, part: i32) -> i32 {
    (whole * part + 50) / 100
}

/// What a tile that cannot be taken yet is printed on.
const SHADE: u8 = 204;

/// Tiles of one size.
///
/// A tile stands `thick` pixels off whatever it lies on. Its side shows along
/// the right and the foot in two layers, light over dark as bone over bamboo,
/// so the height of a pile is read without any black shadow.
#[derive(Clone, Debug)]
pub struct Tiles {
    width: i32,
    height: i32,
    thick: i32,
    side: Canvas,
    outline: Mask,
    cut: Mask,
}

impl Tiles {
    #[must_use]
    pub fn new(width: i32, height: i32, thick: i32) -> Self {
        let (width, height, thick) = (width.max(20), height.max(26), thick.max(2));
        let cut = Mask::rounded(width, height, Self::radius(width));
        let mut outline = Mask::empty(width + thick, height + thick);
        let mut side = Canvas::new(width + thick, height + thick);
        for step in (0..=thick).rev() {
            let tone = if step == thick {
                INK
            } else if step * 2 > thick {
                102
            } else {
                221
            };
            side.paint(&cut, step, step, tone);
            for y in 0..height {
                for x in 0..width {
                    let cover = cut.at(x, y).max(outline.at(x + step, y + step));
                    outline.set(x + step, y + step, cover);
                }
            }
        }
        Self {
            width,
            height,
            thick,
            side,
            outline,
            cut,
        }
    }

    fn radius(width: i32) -> f32 {
        f32::from(u16::try_from(width).unwrap_or(0)) * 0.10
    }

    #[must_use]
    pub const fn width(&self) -> i32 {
        self.width
    }

    #[must_use]
    pub const fn height(&self) -> i32 {
        self.height
    }

    #[must_use]
    pub const fn thick(&self) -> i32 {
        self.thick
    }

    /// Lays a tile down with the corner of its face at `x`, `y`. A shaded one
    /// is printed on grey: a tile that cannot be taken yet.
    pub fn tile(&self, canvas: &mut Canvas, kind: Kind, x: i32, y: i32, shaded: bool) {
        let size = (self.width, self.height);
        let mut face = kept(("tile", size, kind.index()), || self.draw(kind));
        if shaded {
            face = kept(("shaded tile", size, kind.index()), || {
                let mut grey = Canvas::clone(&face);
                grey.wash(&self.cut, 0, 0, SHADE);
                grey
            });
        }
        self.blank(canvas, x, y);
        canvas.place(&face, &self.cut, x, y);
    }

    /// The body of a tile with nothing on its face yet.
    fn blank(&self, canvas: &mut Canvas, x: i32, y: i32) {
        canvas.place(&self.side, &self.outline, x, y);
    }

    /// How far a tile in hand is lifted, up and to the left.
    #[must_use]
    pub const fn lift(&self) -> (i32, i32) {
        (share(self.width, 4), share(self.width, 6))
    }

    /// The tile in hand: lifted off its place at `x`, `y`, with a heavy line
    /// round it and its shadow where it lay.
    pub fn held(&self, canvas: &mut Canvas, kind: Kind, x: i32, y: i32) {
        const SHADOW: u8 = 119;
        canvas.paint(&self.outline, x + 2, y + 2, SHADOW);
        let (left, up) = self.lift();
        let (x, y) = (x - left, y - up);
        self.tile(canvas, kind, x, y, false);
        let thick = share(self.width, 5).max(4);
        let whole = (x, y, self.width, self.height);
        canvas.ring(whole, Self::radius(self.width), thick, INK);
    }

    const fn edge(&self) -> i32 {
        if self.width < 60 {
            1
        } else {
            2
        }
    }

    fn draw(&self, kind: Kind) -> Canvas {
        let (width, height) = (self.width, self.height);
        let mut face = Canvas::new(width, height);
        let whole = (0, 0, width, height);
        face.ring(whole, Self::radius(width), self.edge(), INK);
        let index = kind.index();
        let Some(art) = TILES.open(&index.to_string()) else {
            // The white dragon is a blank tile with a frame round it.
            for (inset, line) in [(15, 5), (24, 2)] {
                let inset = share(width, inset);
                face.ring(
                    (inset, inset, width - 2 * inset, height - 2 * inset),
                    Self::radius(width) * 0.6,
                    share(width, line).max(2),
                    INK,
                );
            }
            return face;
        };
        // The signs that have to be read get a small figure in the corner, so
        // they stand a little lower and to the right. The rest can be counted.
        let sign = matches!(index, 0..=8 | 27..=30);
        let wide = share(width, if sign { 74 } else { 80 });
        let tall = wide * art.height / art.width;
        let left = (width - wide) / 2 + if sign { share(width, 5) } else { 0 };
        let top = (height - tall) / 2 + if sign { share(height, 3) } else { 0 };
        let scale = |part: i32, whole: i32, all: i32| {
            let real = |n: i32| f32::from(i16::try_from(n).unwrap_or(0));
            real(part) * real(all) / real(whole)
        };
        for y in 0..tall {
            for x in 0..wide {
                let across = |x| scale(x, wide, art.width);
                let down = |y| scale(y, tall, art.height);
                let tone = art.mean((across(x), across(x + 1)), (down(y), down(y + 1)));
                if tone < PAPER {
                    face.set(left + x, top + y, tone);
                }
            }
        }
        // Too small to be read, a corner figure would only be a smudge.
        if sign && width >= 60 {
            let corner = letters(kind.corner(), share(width, 16));
            face.paint(&corner, share(width, 8), share(width, 8), INK);
        }
        face
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(tiles: &Tiles, index: u8) -> Canvas {
        let mut canvas = Canvas::new(
            tiles.width() + tiles.thick(),
            tiles.height() + tiles.thick(),
        );
        tiles.tile(&mut canvas, Kind::from_index(index).unwrap(), 0, 0, false);
        canvas
    }

    #[test]
    fn every_tile_looks_different_at_every_size_a_board_uses() {
        for (width, height) in [(66, 88), (102, 136), (150, 200)] {
            let tiles = Tiles::new(width, height, 9);
            let faces: Vec<_> = (0..KINDS).map(|index| drawn(&tiles, index)).collect();
            for (index, face) in faces.iter().enumerate() {
                assert!(!faces[..index].contains(face), "{index} at {width}");
            }
        }
    }

    #[test]
    fn nothing_on_a_tile_runs_into_its_edge() {
        let tiles = Tiles::new(102, 136, 9);
        for index in 0..KINDS {
            let face = drawn(&tiles, index);
            for y in 8..128 {
                assert_eq!(face.at(3, y), PAPER, "{index} at the left");
                assert_eq!(face.at(98, y), PAPER, "{index} at the right");
            }
            for x in 8..94 {
                assert_eq!(face.at(x, 3), PAPER, "{index} at the top");
                assert_eq!(face.at(x, 132), PAPER, "{index} at the foot");
            }
        }
    }

    #[test]
    fn the_side_of_a_tile_is_two_greys_inside_a_line() {
        let tiles = Tiles::new(102, 136, 9);
        let face = drawn(&tiles, 33);
        assert_eq!(face.at(103, 70), 221);
        assert_eq!(face.at(108, 70), 102);
        assert_eq!(face.at(110, 70), INK);
        assert_eq!(face.at(50, 139), 221);
    }

    #[test]
    fn a_shaded_tile_keeps_its_face_on_grey() {
        let tiles = Tiles::new(102, 136, 9);
        let mut canvas = Canvas::new(120, 160);
        let kind = Kind::from_index(9).unwrap();
        tiles.tile(&mut canvas, kind, 0, 0, true);
        assert_eq!(canvas.at(6, 20), SHADE);
        let ink = |canvas: &Canvas| {
            canvas
                .clone()
                .into_grey()
                .iter()
                .filter(|&&g| g < 64)
                .count()
        };
        let shaded = ink(&canvas);
        tiles.tile(&mut canvas, kind, 0, 0, false);
        assert_eq!(canvas.at(6, 20), PAPER);
        assert!(shaded.abs_diff(ink(&canvas)) < 200);
    }

    #[test]
    fn a_tile_in_hand_is_lifted_and_keeps_its_face() {
        let tiles = Tiles::new(102, 136, 9);
        let mut canvas = Canvas::new(160, 200);
        tiles.held(&mut canvas, Kind::from_index(33).unwrap(), 20, 20);
        let (left, up) = tiles.lift();
        assert!(left > 0 && up > 0);
        assert_eq!(canvas.at(20 - left + 51, 20 - up + 2), INK);
        assert_eq!(canvas.at(20 - left + 51, 20 - up + 68), PAPER);
    }

    #[test]
    fn every_tile_can_be_named_in_a_sentence() {
        let name = |index| Kind::from_index(index).unwrap().name();
        assert_eq!(name(0), "one of characters");
        assert_eq!(name(15), "seven of dots");
        assert_eq!(name(26), "nine of bamboo");
        assert_eq!(name(27), "east wind");
        assert_eq!(name(33), "white dragon");
        assert_eq!(Kind::from_index(34), None);
    }
}
