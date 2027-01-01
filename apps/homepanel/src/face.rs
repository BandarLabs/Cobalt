//! The tiles, drawn: an icon, a name and a state on a block that is black
//! while the thing is on and pale while it is not.
//!
//! Drawn here because on and off have to be told apart from across a room,
//! and a grid of the runtime's buttons sets every one of them in the same
//! ink. They are one picture with a place to tap for each tile, so a page of
//! them reaches the panel in one piece. The sizes follow the owner's text
//! size, as the runtime's own words do.
use kobo_sdk::{Context, DisplayMetrics, Glyph, PictureHandle, PictureLink, TilePicture};
use kobo_ui::{Drawing, Inks, Letters, Part, Room};

const SHEET: PictureHandle = PictureHandle(1);
const INK: [u8; 3] = [0; 3];
/// Dark enough to read as a block on the panel and light enough that the
/// black one beside it is the one the eye goes to.
const PALE: [u8; 3] = [221; 3];
const GAP: i32 = 12;
/// Sizes at the ordinary text size, in units of a three hundredth of an inch.
/// Six rows of them stand under a status of two lines on a six inch reader,
/// so no tile moves to another page when a message wraps.
const TILE: i32 = 160;
const PADDING: i32 = 26;
const ICON: i32 = 62;
const NAME: i32 = 36;
const STATE: i32 = 30;
/// The narrowest tile with room for a name beside its icon.
const NARROWEST: i32 = 340;
/// How much larger everything on a wall panel is, in hundredths.
const WALL: i32 = 145;

/// What one tile says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Cell {
    pub id: String,
    pub glyph: Glyph,
    pub name: String,
    pub state: String,
    pub on: bool,
}

/// How the tiles of one page are laid out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Plan {
    room: Room,
    columns: i32,
    /// How large everything is, in hundredths.
    scale: i32,
    /// How many tiles a page holds.
    pub most: usize,
}

impl Plan {
    /// The plan for a space of `width` by `height` pixels under the bar.
    pub fn of(metrics: &DisplayMetrics, (width, height): (i32, i32), wall: bool) -> Self {
        let whole = |length: i32| u32::try_from(length.max(1)).unwrap_or(1);
        let room = Room {
            width: whole(width),
            height: whole(height),
            across: (width * 300 / metrics.pixels_per_inch.max(1)).max(1),
        };
        let text = metrics.text_scale.percent();
        let scale = if wall { text * WALL / 100 } else { text };
        let columns = if wall {
            1
        } else {
            (room.across / (NARROWEST * scale / 100)).clamp(1, 3)
        };
        // A gap after the last row as well, so that it stands clear of what is
        // under it: one gap for each row.
        let rows = (room.down() / (TILE * scale / 100 + GAP)).max(1);
        Self {
            room,
            columns,
            scale,
            most: usize::try_from(rows * columns).unwrap_or(1),
        }
    }

    const fn sized(&self, size: i32) -> i32 {
        size * self.scale / 100
    }

    fn part(&self, index: usize) -> Part {
        let index = i32::try_from(index).unwrap_or(0);
        let width = (self.room.across - GAP * (self.columns - 1)) / self.columns;
        let height = self.sized(TILE);
        Part::new(
            index % self.columns * (width + GAP),
            index / self.columns * (height + GAP),
            width,
            height,
        )
    }

    /// The room `count` tiles take, which is less than a page when there are
    /// few of them.
    fn taken(&self, count: usize) -> Room {
        let last = self.part(count.saturating_sub(1));
        let units = i64::from(last.y + last.height) * i64::from(self.room.width);
        let down = units / i64::from(self.room.across) + 1;
        Room {
            height: u32::try_from(down).unwrap_or(1).min(self.room.height),
            ..self.room
        }
    }

    /// Where a finger finds each of `cells`.
    fn links(&self, cells: &[Cell]) -> Vec<PictureLink> {
        let room = self.taken(cells.len());
        cells
            .iter()
            .enumerate()
            .map(|(index, cell)| {
                let action = kobo_sdk::action_id(&format!("tile.{}", cell.id));
                Drawing::link(room, self.part(index), action)
            })
            .collect()
    }

    fn draw(&self, page: &mut Drawing, index: usize, cell: &Cell) {
        let part = self.part(index);
        let ground = if cell.on { INK } else { PALE };
        let inks = Inks::on(ground);
        page.button(part, "", 1, Some(ground));
        let (padding, icon) = (self.sized(PADDING), self.sized(ICON));
        page.glyph(
            (part.x + padding, part.y + (part.height - icon) / 2),
            cell.glyph,
            icon,
            inks.title,
        );
        let x = part.x + padding + icon + padding * 3 / 4;
        let room = part.x + part.width - padding / 2 - x;
        let (name, state) = (self.sized(NAME), self.sized(STATE));
        let leading = name * 118 / 100;
        let lines = page
            .count(&cell.name, Letters::Plain, name, room)
            .clamp(1, 2);
        // Centred by what is seen: from the top of the capitals in the name
        // to the line the state stands on.
        let seen = (leading * lines + state * 95 / 100) - name * 28 / 100;
        let y = part.y + (part.height - seen) / 2 - name * 28 / 100;
        let most = usize::try_from(lines).unwrap_or(1);
        let y = page.lines(
            (x, y),
            &cell.name,
            Letters::Plain,
            name,
            (room, leading),
            most,
            inks.title,
        );
        let said = page.shortened(&cell.state, Letters::Plain, state, room);
        page.words((x, y), &said, Letters::Plain, state, inks.quiet);
    }
}

/// A page of tiles the runtime is holding.
pub struct Sheet {
    cells: Vec<Cell>,
    pub plan: Plan,
    pub picture: TilePicture,
    pub links: Vec<PictureLink>,
}

#[cfg(test)]
impl Sheet {
    /// A page as it would be held, for a test, which has no typeface to draw
    /// one with.
    pub fn held(plan: Plan, cells: Vec<Cell>) -> Self {
        let (width, height) = plan.taken(cells.len()).pixels();
        Self {
            picture: TilePicture::new(SHEET, width, height),
            links: plan.links(&cells),
            cells,
            plan,
        }
    }
}

/// The page of tiles last sent, if there is one.
#[derive(Default)]
pub struct Faces {
    pub sheet: Option<Sheet>,
}

impl Faces {
    /// Draws and sends `cells`, unless that is what the runtime already
    /// holds. Nothing is held afterwards when there is no typeface to draw
    /// with, and the tiles are then laid out as buttons.
    pub fn send(&mut self, context: &mut Context, plan: Plan, cells: Vec<Cell>) {
        if self
            .sheet
            .as_ref()
            .is_some_and(|sheet| sheet.plan == plan && sheet.cells == cells)
        {
            return;
        }
        self.sheet = None;
        let Some(mut page) = Drawing::new(plan.taken(cells.len()), false) else {
            return;
        };
        for (index, cell) in cells.iter().enumerate() {
            plan.draw(&mut page, index, cell);
        }
        // First what turns the page on a dark screen, then the tiles, which
        // are found before it.
        let mut links = page.turning();
        let (width, height) = plan.taken(cells.len()).pixels();
        self.sheet = page
            .finish()
            .and_then(|drawn| context.put_picture(SHEET, width, height, drawn.grey().to_vec()))
            .map(|picture| {
                links.extend(plan.links(&cells));
                Sheet {
                    cells,
                    plan,
                    picture,
                    links,
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_ui::{TextScale, CLARA_BW_METRICS};

    fn cells(count: usize) -> Vec<Cell> {
        (0..count)
            .map(|index| Cell {
                id: format!("light.{index}"),
                glyph: Glyph::Light,
                name: format!("Living room ceiling light {index}"),
                state: "On".into(),
                on: index % 2 == 0,
            })
            .collect()
    }

    #[test]
    fn tiles_never_overlap_or_leave_the_page_at_any_text_size() {
        for text_scale in TextScale::STEPS {
            for (space, ppi) in [((976, 1060), 300), ((1352, 690), 300), ((1300, 1500), 227)] {
                for wall in [false, true] {
                    let metrics = DisplayMetrics {
                        text_scale,
                        pixels_per_inch: ppi,
                        ..CLARA_BW_METRICS
                    };
                    let plan = Plan::of(&metrics, space, wall);
                    let cells = cells(plan.most.min(12));
                    let size = plan.taken(cells.len()).pixels();
                    let links = plan.links(&cells);
                    assert_eq!(links.len(), cells.len());
                    for (index, link) in links.iter().enumerate() {
                        assert!(link.fits(size), "{metrics:?} {wall} {link:?} {size:?}");
                        for other in &links[index + 1..] {
                            let apart =
                                other.x >= link.x + link.width || other.y >= link.y + link.height;
                            assert!(apart, "{link:?} {other:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_wall_panel_has_one_larger_tile_to_a_row() {
        let space = (976, 1060);
        let usual = Plan::of(&CLARA_BW_METRICS, space, false);
        let wall = Plan::of(&CLARA_BW_METRICS, space, true);
        assert_eq!((usual.columns, wall.columns), (2, 1));
        assert!(wall.part(0).height > usual.part(0).height);
    }

    #[test]
    fn twelve_tiles_share_one_page_of_a_six_inch_reader() {
        // 1044 is what a status of two lines leaves.
        for height in [1084, 1044] {
            let plan = Plan::of(&CLARA_BW_METRICS, (976, height), false);
            assert!(plan.most >= 12, "{height}");
        }
    }
}
