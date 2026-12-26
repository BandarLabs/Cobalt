//! A floor as small as a thumbnail, where bricks and faces would be mud: grey
//! walls with a black edge, square crates and a dot for each mark.
use super::art::{standing, Plan};
use super::canvas::{Area, Canvas, FINE, INK, PAPER};
use super::levels::{Level, Way};
use super::yard::Yard;

const WALL: u8 = 153;
/// A crate not on its mark. One on its mark is black.
const CRATE: u8 = 238;

/// The middle of a square, in eighths of a pixel.
fn middle(square: Area) -> (i32, i32) {
    (
        square.x * FINE + square.width * FINE / 2,
        square.y * FINE + square.height * FINE / 2,
    )
}

pub fn floor(canvas: &mut Canvas, plan: Plan, level: &Level, yard: &Yard) {
    draw_walls(canvas, plan, level);
    for cell in (0..level.floor.len()).filter(|&cell| level.floor[cell]) {
        let square = plan.square(level, cell);
        let side = square.width;
        if yard.crates[cell] {
            let edge = square.inset((side / 12).max(1));
            canvas.fill(edge, INK);
            if !level.marks[cell] {
                canvas.fill(edge.inset((side / 14).max(1)), CRATE);
            }
            continue;
        }
        if level.marks[cell] {
            canvas.disc(middle(square), side * FINE * 24 / 100, INK);
            canvas.disc(middle(square), side * FINE * 12 / 100, PAPER);
        }
        if yard.keeper == cell {
            draw_keeper(canvas, square);
        }
    }
}

fn draw_walls(canvas: &mut Canvas, plan: Plan, level: &Level) {
    let beside = |cell: Option<usize>, way: Way| cell.and_then(|cell| level.step(cell, way));
    let drawn = standing(level);
    let line = (plan.cell() / 24).max(1);
    for cell in (0..drawn.len()).filter(|&cell| drawn[cell]) {
        let square = plan.square(level, cell);
        canvas.fill(square, WALL);
        let open = |way: Way| !level.step(cell, way).is_some_and(|next| drawn[next]);
        let Area {
            x,
            y,
            width,
            height,
        } = square;
        for (way, edge) in [
            (Way::Left, Area::new(x, y, line, height)),
            (Way::Right, Area::new(x + width - line, y, line, height)),
            (Way::Up, Area::new(x, y, width, line)),
            (Way::Down, Area::new(x, y + height - line, width, line)),
        ] {
            if open(way) {
                canvas.fill(edge, INK);
            }
        }
        // Two walls that turn a corner leave its point without a line.
        for (across, x) in [(Way::Left, x), (Way::Right, x + width - line)] {
            for (down, y) in [(Way::Up, y), (Way::Down, y + height - line)] {
                let corner = beside(level.step(cell, across), down);
                let gap = !corner.is_some_and(|next| drawn[next]);
                if gap && !open(across) && !open(down) {
                    canvas.fill(Area::new(x, y, line, line), INK);
                }
            }
        }
    }
}

/// The keeper: a head and shoulders.
fn draw_keeper(canvas: &mut Canvas, square: Area) {
    let side = square.width;
    let at = |along: i32, down: i32| {
        (
            square.x * FINE + side * FINE * along / 100,
            square.y * FINE + side * FINE * down / 100,
        )
    };
    canvas.disc(at(50, 32), side * FINE * 15 / 100, INK);
    canvas.stroke(at(41, 68), at(59, 68), side * FINE * 32 / 100, INK);
}
