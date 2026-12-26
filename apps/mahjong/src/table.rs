//! Where the tiles lie on the picture of the table, and drawing them.
//!
//! The picture and the places that can be tapped come from one layout, so a
//! tile is always tapped where it is seen.
use crate::board::Game;
use crate::shapes::{self, Shape};
use kobo_pieces::{Canvas, Kind, Tiles, KINDS};
use kobo_sdk::{action_id, ActionId, PictureLink, MAX_PICTURE_LINKS};

/// A tap anywhere on the table that is not a free tile.
pub const TABLE: &str = "table";

pub fn tile_name(tile: usize) -> String {
    format!("tile-{tile}")
}

/// How tall a tile can be, in hundredths of its width.
const LEAST: i32 = 127;
const MOST: i32 = 136;

/// How a layout is placed on a picture: the size of a tile and where the
/// bottom layer starts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Plan {
    pub width: i32,
    pub height: i32,
    pub tile: (i32, i32),
    pub thick: i32,
    left: i32,
    top: i32,
}

impl Plan {
    /// The largest tiles that fit. A tile may be a little taller or squarer
    /// than usual to use all of the page, but never so far that it looks
    /// wrong.
    pub fn new(shape: &Shape, width: i32, height: i32) -> Self {
        let (across, down, layers) = shape.size();
        let thick = (width * 9 / 1000).max(3);
        // Each layer moves up and to the left by the side of one tile.
        let climb = (layers + 1) * thick;
        let (room, drop) = (width - climb, height - climb);
        let wide = (2 * room / across).min(2 * drop * 100 / (LEAST * down)) & !1;
        let tall = (2 * drop / down).min(wide * MOST / 100) & !1;
        Self::with_tiles(shape, (width, height), (wide, tall), thick)
    }

    /// The layout in the middle of a page, with tiles of a given size.
    pub fn with_tiles(
        shape: &Shape,
        (width, height): (i32, i32),
        tile: (i32, i32),
        thick: i32,
    ) -> Self {
        let (across, down, layers) = shape.size();
        let climb = (layers + 1) * thick;
        let (wide, tall) = tile;
        Self {
            width,
            height,
            tile,
            thick,
            left: (width - wide * across / 2 - climb) / 2 + (layers - 1) * thick,
            top: (height - tall * down / 2 - climb) / 2 + (layers - 1) * thick,
        }
    }

    /// The top left corner of a tile's face.
    pub fn corner(&self, shape: &Shape, tile: usize) -> (i32, i32) {
        let spot = shape.spots[tile];
        (
            self.left + spot.x * self.tile.0 / 2 - spot.layer * self.thick,
            self.top + spot.y * self.tile.1 / 2 - spot.layer * self.thick,
        )
    }

    /// The whole table first, then every free tile over it. A tile that is
    /// not free answers as the table does, with the reason.
    pub fn links(&self, game: &Game) -> Vec<PictureLink> {
        let size = |value: i32| u32::try_from(value).unwrap_or(0);
        let shape = game.shape();
        let table = PictureLink {
            action: action_id(TABLE),
            x: 0,
            y: 0,
            width: size(self.width),
            height: size(self.height),
        };
        std::iter::once(table)
            .chain(game.free().into_iter().map(|tile| {
                let (x, y) = self.corner(shape, tile);
                PictureLink {
                    action: action_id(&tile_name(tile)),
                    x: size(x),
                    y: size(y),
                    width: size(self.tile.0),
                    height: size(self.tile.1),
                }
            }))
            .take(MAX_PICTURE_LINKS)
            .collect()
    }

    pub fn read(game: &Game, action: ActionId) -> Option<usize> {
        game.free()
            .into_iter()
            .find(|&tile| action == action_id(&tile_name(tile)))
    }

    /// Draws the table. With `grey_shut`, tiles that are not free are printed on
    /// grey, so that what can be taken stands out.
    pub fn draw(&self, game: &Game, tiles: &Tiles, held: &[usize], grey_shut: bool) -> Vec<u8> {
        let mut canvas = Canvas::new(self.width, self.height);
        let shape = game.shape();
        self.draw_last(&mut canvas, game);
        // The tiles are listed from the bottom up, so each covers what is
        // under and behind it.
        for tile in (0..game.on.len()).filter(|&tile| game.on[tile]) {
            let (x, y) = self.corner(shape, tile);
            if held.contains(&tile) {
                tiles.held(&mut canvas, game.kinds[tile], x, y);
            } else {
                let shut = grey_shut && !shape.is_free(&game.on, tile);
                tiles.tile(&mut canvas, game.kinds[tile], x, y, shut);
            }
        }
        canvas.into_grey()
    }

    /// The pair last taken, small, in a corner the layout leaves empty. The
    /// line over the table names it as well, for the layouts that leave none.
    fn draw_last(&self, canvas: &mut Canvas, game: &Game) {
        let Some(kind) = game.last_pair() else {
            return;
        };
        let size = (self.tile.0 * 56 / 100, self.tile.1 * 56 / 100);
        let small = Tiles::new(size.0, size.1, self.thick / 2);
        let gap = self.thick;
        let wide = 2 * (size.0 + self.thick) + gap;
        let tall = size.1 + self.thick;
        let ends = [self.width - wide - gap, gap];
        let corner = [gap, self.height - tall - gap]
            .into_iter()
            .flat_map(|y| ends.map(|x| (x, y)))
            .find(|&(x, y)| self.is_bare(game, (x - gap, y - gap, wide + 2 * gap, tall + 2 * gap)));
        if let Some((x, y)) = corner {
            small.tile(canvas, kind, x, y, false);
            small.tile(canvas, kind, x + size.0 + self.thick + gap / 2, y, false);
        }
    }

    /// Whether no tile of the layout, taken or not, reaches into a box.
    fn is_bare(&self, game: &Game, (x, y, width, height): (i32, i32, i32, i32)) -> bool {
        let shape = game.shape();
        (0..shape.spots.len()).all(|tile| {
            let (left, top) = self.corner(shape, tile);
            left >= x + width
                || top >= y + height
                || left + self.tile.0 + self.thick <= x
                || top + self.tile.1 + self.thick <= y
        })
    }
}

/// The layouts drawn small, to choose one by its shape, each showing its
/// first deal. The tiles are of one size, so that the layouts can be compared
/// and each face has to be drawn only once.
pub fn small(side: i32) -> Vec<Canvas> {
    let plans = || {
        shapes::all()
            .iter()
            .map(|shape| Plan::new(shape, side, side))
    };
    let least = |of: fn(&Plan) -> i32| plans().map(|plan| of(&plan)).min().unwrap_or(20);
    let tile = (least(|plan| plan.tile.0), least(|plan| plan.tile.1));
    let thick = least(|plan| plan.thick);
    let tiles = Tiles::new(tile.0, tile.1, thick);
    shapes::all()
        .iter()
        .enumerate()
        .map(|(layout, shape)| {
            let game = Game::new(layout, 1);
            let plan = Plan::with_tiles(shape, (side, side), tile, thick);
            let mut canvas = Canvas::new(side, side);
            for (at, &kind) in game.kinds.iter().enumerate() {
                let (x, y) = plan.corner(shape, at);
                tiles.tile(&mut canvas, kind, x, y, false);
            }
            canvas
        })
        .collect()
}

/// The whole set in order, nine to a row: shown with the rules, and when a
/// table has been cleared.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Chart {
    pub width: i32,
    pub height: i32,
    pub tile: (i32, i32),
    pub thick: i32,
    gap: i32,
}

impl Chart {
    /// The chart is as tall as its rows, and as wide as the page.
    pub fn new(width: i32, most: i32) -> Self {
        let thick = (width * 9 / 1000).max(3);
        let gap = thick / 2 + 2;
        let across = (width - 9 * thick - 8 * gap) / 9;
        let down = (most - 4 * (thick + 3 * gap)) / 4;
        let wide = across.min(down * 100 / 132).max(20) & !1;
        let tall = (wide * 132 / 100) & !1;
        Self {
            width,
            height: 4 * (tall + thick) + 3 * 3 * gap,
            tile: (wide, tall),
            thick,
            gap,
        }
    }

    pub fn draw(&self, tiles: &Tiles) -> Canvas {
        let mut canvas = Canvas::new(self.width, self.height);
        let step = self.tile.0 + self.thick + self.gap;
        let left = (self.width - 9 * step + self.gap) / 2;
        for index in 0..KINDS {
            let Some(kind) = Kind::from_index(index) else {
                continue;
            };
            let (row, column) = (i32::from(index / 9), i32::from(index % 9));
            // The dragons stand apart from the winds in the last row.
            let column = if index >= 31 { column + 2 } else { column };
            tiles.tile(
                &mut canvas,
                kind,
                left + column * step,
                row * (self.tile.1 + self.thick + 3 * self.gap),
                false,
            );
        }
        canvas
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [(i32, i32); 4] = [(1072, 1010), (758, 714), (1072, 860), (1400, 1500)];

    #[test]
    fn every_layout_stays_on_the_page_with_tiles_a_finger_can_hit() {
        for (layout, shape) in shapes::all().iter().enumerate() {
            for (width, height) in SIZES {
                let plan = Plan::new(shape, width, height);
                let (wide, tall) = plan.tile;
                assert!(tall * 100 >= wide * 124 && tall * 100 <= wide * 137);
                for tile in 0..shape.spots.len() {
                    let (x, y) = plan.corner(shape, tile);
                    assert!(x >= 0 && y >= 0, "{layout} {width}x{height}");
                    assert!(x + wide + plan.thick <= width, "{layout} {width}");
                    assert!(y + tall + plan.thick <= height, "{layout} {height}");
                }
            }
            // Eight and a half millimetres on both supported panels.
            assert!(Plan::new(shape, 1072, 1010).tile.0 >= 104, "{layout}");
            assert!(Plan::new(shape, 758, 714).tile.0 >= 72, "{layout}");
        }
    }

    #[test]
    fn free_tiles_can_be_tapped_where_they_are_seen_and_the_rest_cannot() {
        for layout in 0..6 {
            let game = Game::new(layout, 1);
            let plan = Plan::new(game.shape(), 1072, 1010);
            let links = plan.links(&game);
            assert_eq!(links.len(), game.free().len() + 1);
            assert!(links.len() <= MAX_PICTURE_LINKS);
            for link in &links {
                assert!(link.fits((1072, 1010)));
            }
            assert_eq!(links[0].action, action_id(TABLE));
            for (link, tile) in links[1..].iter().zip(game.free()) {
                assert_eq!(Plan::read(&game, link.action), Some(tile));
            }
            let shut = (0..game.on.len()).find(|tile| !game.free().contains(tile));
            let name = tile_name(shut.unwrap());
            assert_eq!(Plan::read(&game, action_id(&name)), None);
        }
    }

    #[test]
    fn the_tile_in_hand_is_drawn_differently_and_a_taken_one_not_at_all() {
        let mut game = Game::new(0, 1);
        let plan = Plan::new(game.shape(), 758, 714);
        let tiles = Tiles::new(plan.tile.0, plan.tile.1, plan.thick);
        let untouched = plan.draw(&game, &tiles, &[], false);
        assert_eq!(untouched.len(), 758 * 714);
        let free = game.free();
        assert_ne!(untouched, plan.draw(&game, &tiles, &free[..1], false));
        game.on[free[0]] = false;
        assert_ne!(untouched, plan.draw(&game, &tiles, &[], false));
    }

    #[test]
    fn the_chart_holds_all_the_tiles_inside_its_own_height() {
        for (width, most) in [(978, 900), (692, 600), (692, 300)] {
            let chart = Chart::new(width, most);
            assert!(chart.height <= most, "{chart:?}");
            let tiles = Tiles::new(chart.tile.0, chart.tile.1, chart.thick);
            let grey = chart.draw(&tiles).into_grey();
            assert_eq!(
                grey.len(),
                usize::try_from(chart.width * chart.height).unwrap()
            );
            // Paper down both edges: nothing has been cut off.
            let row = usize::try_from(chart.width).unwrap();
            assert!(grey.chunks(row).all(|line| line[row - 1] == 255));
        }
    }

    #[test]
    fn tiles_that_are_not_free_can_be_shaded() {
        // The courtyard has long rows, whose middles are shut in.
        let game = Game::new(1, 1);
        let plan = Plan::new(game.shape(), 758, 714);
        let tiles = Tiles::new(plan.tile.0, plan.tile.1, plan.thick);
        let white = plan.draw(&game, &tiles, &[], false);
        let shaded = plan.draw(&game, &tiles, &[], true);
        // A higher tile beside a free one may lie over its edge, so most of
        // its face is what has to stay as it was, not all of it.
        for tile in game.free() {
            let (x, y) = plan.corner(game.shape(), tile);
            let points =
                (0..plan.tile.1).flat_map(|down| (0..plan.tile.0).map(move |on| (on, down)));
            let same = points
                .filter(|(on, down)| {
                    let at = usize::try_from((y + down) * plan.width + x + on).unwrap();
                    white[at] == shaded[at]
                })
                .count();
            let whole = usize::try_from(plan.tile.0 * plan.tile.1).unwrap();
            assert!(same * 10 > whole * 7, "{tile} is free: {same} of {whole}");
        }
        let darker = white.iter().zip(&shaded).filter(|(a, b)| a > b).count();
        assert!(darker * 10 > white.len(), "{darker}");
        assert!(white.iter().zip(&shaded).all(|(a, b)| a >= b));
    }

    #[test]
    fn the_last_pair_is_shown_where_a_layout_leaves_a_corner() {
        let shown: Vec<_> = (0..6)
            .filter(|&layout| {
                let mut game = Game::new(layout, 1);
                let ((a, b), _) = game.hint(&mut Vec::new()).unwrap();
                assert_eq!(game.last_pair(), None);
                assert!(game.play(crate::board::Step::Pair(a, b)));
                assert_eq!(game.last_pair(), Some(game.kinds[a]));
                let plan = Plan::new(game.shape(), 1072, 1010);
                let mut canvas = Canvas::new(1072, 1010);
                plan.draw_last(&mut canvas, &game);
                canvas.into_grey().iter().any(|&grey| grey < 64)
            })
            .collect();
        // The diamond and the crossing. The others fill their corners, and
        // there the line over the table names the pair.
        assert_eq!(shown, [0, 2]);
    }
}
