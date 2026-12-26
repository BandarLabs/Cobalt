//! The board in play and the page of small boards.
use super::canvas::{Area, Canvas, FINE, INK, PAPER};
use super::lettering::Lettering;
use super::puzzles::{Board, CELLS, EXIT_ROW, SIDE};
use super::sheet::{Entry, SheetPlan};
use super::wood::{self, Workshop};
use kobo_sdk::{action_id, PictureLink};

/// A block on a small board. Dark enough to hold an edge on the panel, light
/// enough that the black block is the first thing seen.
const BLOCK: u8 = 204;

fn px(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(0)
}

/// Where a board's squares fall in a picture of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    frame: i32,
    cell: i32,
}

impl Plan {
    /// The largest board of whole squares no wider or taller than `room`.
    pub fn within(room: i32) -> Self {
        // Under this size a box is a thumbnail, whose frame is a line.
        let share = if room < 400 { 40 } else { 19 };
        let frame = (room / share).max(3);
        Self {
            frame,
            cell: ((room - frame * 2) / px(SIDE)).max(1),
        }
    }

    pub fn side(self) -> i32 {
        self.cell * px(SIDE) + self.frame * 2
    }

    fn corner(self, cell: usize) -> (i32, i32) {
        (
            self.frame + px(cell % SIDE) * self.cell,
            self.frame + px(cell / SIDE) * self.cell,
        )
    }

    /// The middle of a square, in eighths of a pixel.
    fn middle(self, cell: usize) -> (i32, i32) {
        let (x, y) = self.corner(cell);
        (
            x * FINE + self.cell * FINE / 2,
            y * FINE + self.cell * FINE / 2,
        )
    }

    /// A tap area over every empty square and one over each whole block, so
    /// that the block and not a part of it answers the finger. A block's area
    /// has the name of its first square.
    pub fn links(self, board: &Board) -> Vec<PictureLink> {
        let blocks = board.blocks.iter().filter_map(|block| {
            let first = block.cells().next()?;
            let (x, y) = self.corner(first);
            let long = px(block.length) * self.cell;
            let (width, height) = if block.across {
                (long, self.cell)
            } else {
                (self.cell, long)
            };
            Some(link(&cell_name(first), Area::new(x, y, width, height)))
        });
        let empty = (0..CELLS)
            .filter(|&cell| board.occupant(cell).is_none())
            .map(|cell| {
                let (x, y) = self.corner(cell);
                link(&cell_name(cell), Area::new(x, y, self.cell, self.cell))
            });
        blocks.chain(empty).collect()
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

/// Everything the board's picture depends on. Two that are equal are the same
/// picture, which is how a tap that changes nothing sends nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardArt {
    pub plan: Plan,
    pub board: Board,
    /// The block in hand, or every block that could answer the last tap.
    pub held: Vec<usize>,
    /// The squares it can be sent to.
    pub dots: Vec<usize>,
}

impl BoardArt {
    pub fn draw(&self, workshop: &mut Workshop) -> Canvas {
        let Plan { frame, cell } = self.plan;
        let mut canvas = workshop.empty(frame, cell);
        let gap = wood::gap(cell);
        for (index, block) in self.board.blocks.iter().enumerate() {
            let (mut x, y) = self.plan.corner(block.cells().next().unwrap_or(0));
            if index == 0 && self.board.is_out() {
                // Out of the last square and through the cut, so that a solved
                // board does not look like one with a move still to make.
                x += frame + gap;
            }
            let held = self.held.contains(&index);
            let made = workshop.block(index, px(block.length), block.across, held);
            canvas.lay(made, x + gap, y + gap);
        }
        for &square in &self.dots {
            let middle = self.plan.middle(square);
            canvas.disc(middle, cell * FINE * 12 / 100, INK);
        }
        canvas
    }
}

/// A board the size of a thumbnail, where grain would be dirt: a frame with a
/// gap in it, grey blocks and one black.
fn draw_small(canvas: &mut Canvas, at: (i32, i32), plan: Plan, board: &Board) {
    let side = plan.side();
    let whole = Area::new(at.0, at.1, side, side);
    canvas.fill(whole, INK);
    canvas.fill(whole.inset(plan.frame), PAPER);
    let row = at.1 + plan.frame + px(EXIT_ROW) * plan.cell;
    let cut = Area::new(at.0 + side - plan.frame, row, plan.frame, plan.cell);
    canvas.fill(cut, PAPER);
    let radius = plan.cell / 8;
    for (index, block) in board.blocks.iter().enumerate() {
        let (x, y) = plan.corner(block.cells().next().unwrap_or(0));
        let long = px(block.length) * plan.cell;
        let (width, height) = if block.across {
            (long, plan.cell)
        } else {
            (plan.cell, long)
        };
        let area = Area::new(at.0 + x, at.1 + y, width, height).inset(1);
        canvas.rounded(area, radius, INK);
        if index != 0 {
            canvas.rounded(area.inset(1), radius - 1, BLOCK);
        }
    }
}

/// The page of small boards, each as it was left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetArt {
    pub plan: SheetPlan,
    pub entries: Vec<(Board, Entry)>,
}

impl SheetArt {
    pub fn draw(&self) -> Canvas {
        let (width, height) = self.plan.size();
        let mut canvas = Canvas::new(width, height);
        let mut letters = Lettering::default();
        let entries = self.entries.iter().map(|(_, entry)| entry);
        let words = self.plan.fitted(&mut letters, &entries);
        for (place, (board, entry)) in self.entries.iter().enumerate() {
            let slot = self.plan.board(place);
            let plan = Plan::within(slot.width);
            let left = slot.x + (slot.width - plan.side()) / 2;
            draw_small(&mut canvas, (left, slot.y), plan, board);
            words.label(&mut canvas, &mut letters, place, entry);
        }
        canvas
    }
}
