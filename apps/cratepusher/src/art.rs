//! The floor, seen from a little above and in front: walls with a lit top and
//! a face of brick, planked crates, rings for the marks and the keeper.
//!
//! The floor itself stays bare paper. That keeps the picture bright, and a
//! push then changes three squares of the panel and nothing else.
use super::canvas::{Area, Canvas, FINE, INK, PAPER};
use super::levels::{Level, Way};
use super::sheet::{Entry, SheetPlan};
use super::small;
use super::sprites::{self, Crate, Keeper};
use super::yard::Yard;
use crate::lettering::Lettering;
use kobo_sdk::{action_id, PictureLink};

/// The top of a wall, and the edge of it the light falls on.
const TOP: u8 = 119;
const LIT: u8 = 187;
/// The face of a wall, and the joints between its bricks.
const BRICK: u8 = 221;
const JOINT: u8 = 102;
/// Where a chosen crate can go.
const DOT: u8 = 0;

fn px(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(0)
}

/// Where a level's squares fall in a picture of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    size: (i32, i32),
    cell: i32,
    left: i32,
    top: i32,
}

impl Plan {
    /// The level in the middle of `size`, its squares as large as fit but no
    /// larger than `most`.
    ///
    /// The outermost rows and columns are always wall and never tapped, so
    /// they are drawn at half their width and the floor gets the room.
    pub fn within(size: (i32, i32), level: &Level, most: i32) -> Self {
        let (columns, rows) = (px(level.width) - 1, px(level.height) - 1);
        let cell = (size.0 / columns).min(size.1 / rows).clamp(1, most.max(1));
        Self {
            size,
            cell,
            left: (size.0 - cell * columns) / 2,
            top: (size.1 - cell * rows) / 2,
        }
    }

    pub fn size(self) -> (i32, i32) {
        self.size
    }

    pub const fn cell(self) -> i32 {
        self.cell
    }

    pub fn square(self, level: &Level, cell: usize) -> Area {
        let (x, width) = self.span(cell % level.width, level.width);
        let (y, height) = self.span(cell / level.width, level.height);
        Area::new(self.left + x, self.top + y, width, height)
    }

    /// Where one row or column of `count` starts, and how wide it is.
    fn span(self, at: usize, count: usize) -> (i32, i32) {
        let first = self.cell / 2;
        if at == 0 {
            (0, first)
        } else if at + 1 == count {
            (first + (px(at) - 1) * self.cell, self.cell - first)
        } else {
            (first + (px(at) - 1) * self.cell, self.cell)
        }
    }

    /// A tap area over every square of floor, named by its place in the grid.
    pub fn links(self, level: &Level) -> Vec<PictureLink> {
        (0..level.floor.len())
            .filter(|&cell| level.floor[cell])
            .map(|cell| link(&cell_name(cell), self.square(level, cell)))
            .collect()
    }
}

pub fn cell_name(cell: usize) -> String {
    format!("cell-{cell}")
}

fn link(name: &str, area: Area) -> PictureLink {
    let side = |value: i32| u32::try_from(value).unwrap_or(0);
    PictureLink {
        action: action_id(name),
        x: side(area.x),
        y: side(area.y),
        width: side(area.width),
        height: side(area.height),
    }
}

/// Everything the floor's picture depends on. Two that are equal are the same
/// picture, which is how a tap that changes nothing sends nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FloorArt {
    pub plan: Plan,
    pub level: usize,
    pub yard: Yard,
    /// The way the keeper is turned, and whether he has just pushed.
    pub facing: Way,
    pub pushing: bool,
    /// The crate in hand.
    pub chosen: Option<usize>,
    /// The squares it can be pushed to.
    pub dots: Vec<usize>,
}

impl FloorArt {
    pub fn draw(&self, levels: &[Level]) -> Canvas {
        let level = &levels[self.level];
        let (width, height) = self.plan.size;
        let mut canvas = Canvas::new(width, height);
        draw_walls(&mut canvas, self.plan, level);
        let side = self.plan.cell;
        let stuck = self.yard.stuck(level);
        let look = |cell: usize| Crate {
            placed: level.marks[cell],
            stuck: stuck.contains(&cell),
        };
        // Most crates on a floor look the same, so each look is drawn once.
        let mut drawn: Vec<(Crate, Canvas)> = Vec::new();
        for cell in (0..level.floor.len()).filter(|&cell| level.floor[cell]) {
            let square = self.plan.square(level, cell);
            if self.yard.crates[cell] {
                let look = look(cell);
                if drawn.iter().all(|(known, _)| *known != look) {
                    drawn.push((look, sprites::planked(side, look)));
                }
                if let Some((_, sprite)) = drawn.iter().find(|(known, _)| *known == look) {
                    canvas.lay(sprite, square.x, square.y);
                }
                if self.chosen == Some(cell) {
                    canvas.frame(square, (side / 18).max(2), INK);
                }
            } else if self.yard.keeper == cell {
                let keeper = Keeper {
                    facing: self.facing,
                    // His hands are out only while the crate is still there.
                    pushing: self.pushing
                        && level
                            .step(cell, self.facing)
                            .is_some_and(|next| self.yard.crates[next]),
                    marked: level.marks[cell],
                    done: self.yard.is_done(level),
                };
                canvas.lay(&sprites::keeper(side, keeper), square.x, square.y);
            } else if level.marks[cell] {
                sprites::ring(&mut canvas, square);
            }
        }
        for &cell in &self.dots {
            let square = self.plan.square(level, cell);
            let middle = (
                square.x * FINE + square.width * FINE / 2,
                square.y * FINE + square.height * FINE / 2,
            );
            // White round the dot parts it from the keeper, or from a ring.
            canvas.disc(middle, side * FINE * 19 / 100, PAPER);
            canvas.disc(middle, side * FINE * 13 / 100, DOT);
        }
        canvas
    }
}

/// Which wall squares are drawn. One that touches no floor says nothing about
/// the level and is left out, which keeps large areas of grey off the panel.
pub fn standing(level: &Level) -> Vec<bool> {
    let beside = |cell: Option<usize>, way: Way| cell.and_then(|cell| level.step(cell, way));
    (0..level.walls.len())
        .map(|cell| {
            let here = Some(cell);
            let row = [here, beside(here, Way::Left), beside(here, Way::Right)];
            let near = row
                .into_iter()
                .flat_map(|cell| [cell, beside(cell, Way::Up), beside(cell, Way::Down)]);
            level.walls[cell] && near.flatten().any(|cell| level.floor[cell])
        })
        .collect()
}

fn draw_walls(canvas: &mut Canvas, plan: Plan, level: &Level) {
    let drawn = standing(level);
    let wall = |cell: Option<usize>| cell.is_some_and(|cell| drawn[cell]);
    // Only a wall with floor in front of it shows its face.
    let faced = |cell: usize| {
        drawn[cell]
            && level
                .step(cell, Way::Down)
                .is_some_and(|front| level.floor[front])
    };
    let line = sprites::line(plan.cell);
    let lit = (plan.cell / 22).max(1);
    for cell in (0..drawn.len()).filter(|&cell| drawn[cell]) {
        let square = plan.square(level, cell);
        let Area {
            x,
            y,
            width,
            height,
        } = square;
        canvas.fill(square, TOP);
        let open = |way: Way| !wall(level.step(cell, way));
        if open(Way::Left) {
            canvas.fill(Area::new(x + line, y, lit, height), LIT);
            canvas.fill(Area::new(x, y, line, height), INK);
        }
        if open(Way::Up) {
            let from = if open(Way::Left) { line } else { 0 };
            canvas.fill(Area::new(x + from, y + line, width - from, lit), LIT);
            canvas.fill(Area::new(x, y, width, line), INK);
        }
        if open(Way::Right) {
            canvas.fill(Area::new(x + width - line, y, line, height), INK);
        }
        if open(Way::Down) {
            canvas.fill(Area::new(x, y + height - line, width, line), INK);
        }
        // Two walls that turn a corner leave its point without a line, and
        // the light on it without a corner.
        for (across, left) in [(Way::Left, true), (Way::Right, false)] {
            for (down, top) in [(Way::Up, true), (Way::Down, false)] {
                let corner = level
                    .step(cell, across)
                    .and_then(|next| level.step(next, down));
                if wall(corner) || open(across) || open(down) {
                    continue;
                }
                let place = |size: i32| {
                    Area::new(
                        if left { x } else { x + width - size },
                        if top { y } else { y + height - size },
                        size,
                        size,
                    )
                };
                if left && top {
                    canvas.fill(place(line + lit), LIT);
                } else if left {
                    canvas.fill(Area::new(x, y + height - line, line + lit, line), LIT);
                } else if top {
                    canvas.fill(Area::new(x + width - line, y, line, line + lit), LIT);
                }
                canvas.fill(place(line), INK);
            }
        }
    }
    for cell in (0..drawn.len()).filter(|&cell| faced(cell)) {
        let square = plan.square(level, cell);
        // The outermost row is drawn at half its height, and is still all top
        // but for its face.
        let tall = (plan.cell * 46 / 100).min(square.height - line - lit);
        let face = Area::new(
            square.x,
            square.y + square.height - tall,
            square.width,
            tall,
        );
        draw_bricks(canvas, plan, face);
        for (way, x) in [
            (Way::Left, face.x),
            (Way::Right, face.x + face.width - line),
        ] {
            if !level.step(cell, way).is_some_and(faced) {
                canvas.fill(Area::new(x, face.y, line, face.height), INK);
            }
        }
    }
}

/// Courses of brick across the face of one wall square. The joints keep to one
/// grid over the whole floor, so a long wall reads as one wall.
fn draw_bricks(canvas: &mut Canvas, plan: Plan, face: Area) {
    let side = plan.cell;
    let line = sprites::line(side);
    let joint = (line / 2).max(1);
    let courses = if side >= 44 { 3 } else { 2 };
    // A brick is a third of a square long, or a half where that is too fine.
    let bricks: i32 = if side >= 60 { 3 } else { 2 };
    canvas.fill(face, BRICK);
    for course in 0..courses {
        let top = face.y + face.height * course / courses;
        let foot = face.y + face.height * (course + 1) / courses;
        canvas.fill(Area::new(face.x, top, face.width, joint), JOINT);
        // Every other course is moved along by half a brick.
        let shift = i32::from(course % 2 == 0);
        let first = plan.left + side / 2;
        for half in -bricks * 2 - 2..=bricks * 2 * 40 {
            if half.rem_euclid(2) != shift {
                continue;
            }
            let x = first + half * side / (bricks * 2);
            if x >= face.x + face.width {
                break;
            }
            if x >= face.x {
                canvas.fill(Area::new(x, top, joint, foot - top), JOINT);
            }
        }
    }
    canvas.fill(Area::new(face.x, face.y, face.width, line), INK);
    canvas.fill(
        Area::new(face.x, face.y + face.height - line, face.width, line),
        INK,
    );
}

/// The page of small floors: which levels are on it, how each stands and what
/// is said under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetArt {
    pub plan: SheetPlan,
    pub entries: Vec<(usize, Yard, Entry)>,
}

impl SheetArt {
    pub fn draw(&self, levels: &[Level]) -> Canvas {
        let (width, height) = self.plan.size();
        let mut canvas = Canvas::new(width, height);
        let mut letters = Lettering::default();
        let entries = self.entries.iter().map(|(_, _, entry)| entry);
        let words = self.plan.fitted(&mut letters, &entries);
        for (place, (index, yard, entry)) in self.entries.iter().enumerate() {
            let level = &levels[*index];
            let board = self.plan.board(place);
            // A small level is not blown up to fill its place, so the page
            // also shows which levels are large.
            let mut plan = Plan::within((board.width, board.height), level, board.width / 8);
            plan.left += board.x;
            plan.top += board.y;
            small::floor(&mut canvas, plan, level, yard);
            words.label(&mut canvas, &mut letters, place, entry);
        }
        canvas
    }
}
