//! The six layouts, and which tiles hold which others in place.
use std::sync::OnceLock;

const LAYOUTS: &str = include_str!("../assets/layouts.txt");

/// Where a tile lies: its top left corner counted in half tiles, and how
/// many layers are under it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Spot {
    pub x: i32,
    pub y: i32,
    pub layer: i32,
}

/// One layout, with its tiles in the order they are drawn: from the bottom
/// layer up, and from the top left of each.
#[derive(Clone, Debug, Default)]
pub struct Shape {
    /// The name it is saved under, and the one it is shown by.
    pub key: &'static str,
    pub name: &'static str,
    pub spots: Vec<Spot>,
    above: Vec<Vec<usize>>,
    left: Vec<Vec<usize>>,
    right: Vec<Vec<usize>>,
}

pub fn all() -> &'static [Shape] {
    static SHAPES: OnceLock<Vec<Shape>> = OnceLock::new();
    SHAPES.get_or_init(|| read(LAYOUTS))
}

fn read(text: &'static str) -> Vec<Shape> {
    let mut shapes: Vec<Shape> = Vec::new();
    let (mut layer, mut row) = (0, 0);
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, name)) = line
            .strip_prefix('[')
            .and_then(|line| line.split_once("] "))
        {
            shapes.push(Shape {
                key,
                name,
                ..Shape::default()
            });
            continue;
        }
        if let Some(number) = line.strip_prefix("layer ") {
            layer = number.parse().unwrap_or(0);
            row = 0;
            continue;
        }
        if let Some(shape) = shapes.last_mut() {
            for (mark, x) in line.chars().zip(0..) {
                if mark == 'o' {
                    shape.spots.push(Spot { x, y: row, layer });
                }
            }
        }
        row += 1;
    }
    for shape in &mut shapes {
        shape.link();
    }
    shapes
}

impl Shape {
    /// Works out once which tiles lie on and beside each other, so asking
    /// whether a tile is free is a look at a few neighbours.
    fn link(&mut self) {
        let find = |keep: &dyn Fn(Spot, Spot) -> bool| -> Vec<Vec<usize>> {
            self.spots
                .iter()
                .map(|&spot| {
                    (0..self.spots.len())
                        .filter(|&other| keep(spot, self.spots[other]))
                        .collect()
                })
                .collect()
        };
        let level = |a: Spot, b: Spot| a.layer == b.layer && (a.y - b.y).abs() < 2;
        let above =
            find(&|a, b| b.layer == a.layer + 1 && (a.y - b.y).abs() < 2 && (a.x - b.x).abs() < 2);
        let left = find(&|a, b| level(a, b) && b.x == a.x - 2);
        let right = find(&|a, b| level(a, b) && b.x == a.x + 2);
        self.above = above;
        self.left = left;
        self.right = right;
    }

    /// Whether a tile can be taken: nothing on it, and one side open.
    pub fn is_free(&self, on: &[bool], tile: usize) -> bool {
        let open = |list: &[Vec<usize>]| list[tile].iter().all(|&other| !on[other]);
        on[tile] && open(&self.above) && (open(&self.left) || open(&self.right))
    }

    pub fn free(&self, on: &[bool]) -> Vec<usize> {
        (0..self.spots.len())
            .filter(|&tile| self.is_free(on, tile))
            .collect()
    }

    /// Half tiles across, half tiles down, and layers.
    pub fn size(&self) -> (i32, i32, i32) {
        self.spots.iter().fold((0, 0, 0), |(x, y, layers), spot| {
            (
                x.max(spot.x + 2),
                y.max(spot.y + 2),
                layers.max(spot.layer + 1),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_are_six_layouts_of_a_full_and_even_number_of_tiles() {
        assert_eq!(all().len(), 6);
        for shape in all() {
            let tiles = shape.spots.len();
            assert!(tiles % 2 == 0 && (80..=136).contains(&tiles), "{tiles}");
            let (across, down, layers) = shape.size();
            assert!(across <= 18 && down <= 14, "{}", shape.name);
            assert!((3..=6).contains(&layers), "{} {layers}", shape.name);
            assert!(!shape.key.is_empty() && !shape.name.is_empty());
        }
    }

    #[test]
    fn every_tile_rests_on_whole_tiles_and_none_share_a_place() {
        for shape in all() {
            for (at, &spot) in shape.spots.iter().enumerate() {
                let over =
                    |other: &&Spot| (other.x - spot.x).abs() < 2 && (other.y - spot.y).abs() < 2;
                let same = shape.spots[at + 1..]
                    .iter()
                    .filter(over)
                    .filter(|other| other.layer == spot.layer)
                    .count();
                assert_eq!(same, 0, "{} {spot:?}", shape.name);
                if spot.layer > 0 {
                    let held: i32 = shape
                        .spots
                        .iter()
                        .filter(over)
                        .filter(|other| other.layer == spot.layer - 1)
                        .map(|other| {
                            (2 - (other.x - spot.x).abs()) * (2 - (other.y - spot.y).abs())
                        })
                        .sum();
                    assert_eq!(held, 4, "{} {spot:?}", shape.name);
                }
            }
        }
    }

    #[test]
    fn a_tile_is_free_with_one_side_open_and_nothing_on_it() {
        let shape = &read("[test] Test\nlayer 0\no.o.o.\n......\nlayer 1\n..o...\n......")[0];
        let mut on = vec![true; 4];
        assert_eq!(shape.free(&on), [0, 2, 3]);
        on[3] = false;
        assert_eq!(shape.free(&on), [0, 2], "the middle one is shut in");
        on[0] = false;
        assert_eq!(shape.free(&on), [1, 2]);
    }

    #[test]
    fn a_tile_half_a_row_away_still_holds_its_neighbour() {
        let shape = &read("[test] Test\nlayer 0\n..o...\no...o.\n......")[0];
        assert_eq!(shape.free(&[true; 3]), [1, 2]);
        assert_eq!(shape.free(&[true, true, false]), [0, 1]);
    }
}
