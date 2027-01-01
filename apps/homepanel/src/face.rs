//! The tiles, drawn: an icon, a name and a state on a block that is black
//! while the thing is on and pale while it is not.
//!
//! Drawn here because on and off have to be told apart from across a room,
//! and a grid of the runtime's buttons sets every one of them in the same
//! ink. They are one picture with a place to tap for each tile, so a page of
//! them reaches the panel in one piece. The sizes follow the owner's text
//! size, as the runtime's own words do.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "lengths on a panel, a few thousand at most, and shades held to a byte"
)]
use kobo_sdk::{Context, DisplayMetrics, Glyph, PictureHandle, PictureLink, TilePicture};
use kobo_ui::{Drawing, Inks, Letters, Part, Room};

const SHEET: PictureHandle = PictureHandle(1);
const ALERT: PictureHandle = PictureHandle(2);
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
/// How much of a tile's end shows how far up it is, and opens its controls.
const LEVEL: i32 = 120;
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
    /// How far up it is, for what can be turned up and down.
    pub level: Option<String>,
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
        let mut links = Vec::new();
        for (index, cell) in cells.iter().enumerate() {
            let (tile, level) = self.split(index, cell);
            let action = kobo_sdk::action_id(&format!("tile.{}", cell.id));
            links.push(Drawing::link(room, tile, action));
            if let Some(level) = level {
                let action = kobo_sdk::action_id(&format!("level.{}", cell.id));
                links.push(Drawing::link(room, level, action));
            }
        }
        links
    }

    /// What of a tile turns the thing on and off, and what opens its level.
    fn split(&self, index: usize, cell: &Cell) -> (Part, Option<Part>) {
        let whole = self.part(index);
        if cell.level.is_none() {
            return (whole, None);
        }
        let end = self.sized(LEVEL).min(whole.width / 2);
        let tile = Part::new(whole.x, whole.y, whole.width - end, whole.height);
        let level = Part::new(tile.x + tile.width, whole.y, end, whole.height);
        (tile, Some(level))
    }

    fn draw(&self, page: &mut Drawing, index: usize, cell: &Cell) {
        let ground = if cell.on { INK } else { PALE };
        let inks = Inks::on(ground);
        page.button(self.part(index), "", 1, Some(ground));
        let (part, level) = self.split(index, cell);
        if let (Some(level), Some(words)) = (level, &cell.level) {
            let inset = self.sized(PADDING);
            let line = Part::new(level.x, level.y + inset, 3, level.height - inset * 2);
            page.fill(line, inks.rest);
            let size = self.sized(STATE);
            let words = page.shortened(words, Letters::Plain, size, level.width - 12);
            let x = level.x + (level.width - page.width(&words, Letters::Plain, size)) / 2;
            let y = level.y + (level.height - size * 12 / 10) / 2;
            page.words((x, y), &words, Letters::Plain, size, inks.title);
        }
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
    pub alert: Option<Alert>,
}

/// The box over the tiles that says something needs attention, as the
/// runtime is holding it.
pub struct Alert {
    says: (String, String),
    width: u32,
    scale: i32,
    pub picture: TilePicture,
    pub links: Vec<PictureLink>,
}

/// Puts on `part` what `away` says is within a shape, given how far a point
/// of it is outside, with the corner of `part` as its start.
fn trace(page: &mut Drawing, part: Part, rgb: [u8; 3], away: impl Fn(f32, f32) -> f32) {
    let size = page.pixels_of(part);
    let unit = part.width as f32 / size.0.max(1) as f32;
    let covered: Vec<u8> = (0..size.1)
        .flat_map(|y| (0..size.0).map(move |x| (x, y)))
        .map(|(x, y)| {
            let out = away((x as f32 + 0.5) * unit, (y as f32 + 0.5) * unit) / unit;
            ((0.5 - out).clamp(0.0, 1.0) * 255.0) as u8
        })
        .collect();
    page.stencil(part, size, &covered, rgb);
}

/// How far a point is from the line between two others.
fn from_line((x, y): (f32, f32), from: (f32, f32), to: (f32, f32)) -> f32 {
    let (across, down) = (to.0 - from.0, to.1 - from.1);
    let along = ((x - from.0) * across + (y - from.1) * down) / (across * across + down * down);
    let along = along.clamp(0.0, 1.0);
    (x - from.0 - across * along).hypot(y - from.1 - down * along)
}

/// A triangle with an exclamation mark in it, `size` each way.
fn warning(page: &mut Drawing, (x, y): (i32, i32), size: i32) {
    let whole = size as f32;
    let half = whole * 0.04;
    let (top, left, right) = (
        (whole * 0.5, whole * 0.12),
        (whole * 0.07, whole * 0.87),
        (whole * 0.93, whole * 0.87),
    );
    trace(page, Part::new(x, y, size, size), INK, |x, y| {
        let at = (x, y);
        let sides = from_line(at, top, left)
            .min(from_line(at, left, right))
            .min(from_line(at, right, top));
        let mark = from_line(at, (whole * 0.5, whole * 0.4), (whole * 0.5, whole * 0.6));
        let dot = (x - whole * 0.5).hypot(y - whole * 0.73) - half * 1.2;
        sides.min(mark).min(dot + half) - half
    });
}

impl Faces {
    /// Draws and sends the box that says what needs attention, unless the
    /// runtime holds it already, or puts it away when nothing does.
    pub fn alert(
        &mut self,
        context: &mut Context,
        width: i32,
        wall: bool,
        says: Option<(String, String)>,
    ) {
        let Some(says) = says else {
            self.alert = None;
            return;
        };
        let metrics = context.metrics();
        let text = metrics.text_scale.percent();
        let scale = if wall { text * WALL / 100 } else { text };
        let width = u32::try_from(width.max(1)).unwrap_or(1);
        if self
            .alert
            .as_ref()
            .is_some_and(|held| (&held.says, held.width, held.scale) == (&says, width, scale))
        {
            return;
        }
        self.alert = None;
        let sized = |size: i32| size * scale / 100;
        let across = i32::try_from(width).unwrap_or(1) * 300 / metrics.pixels_per_inch.max(1);
        let room = |height: i32| Room {
            width,
            height: u32::try_from(height * metrics.pixels_per_inch / 300).unwrap_or(1),
            across,
        };
        let (padding, icon, chevron) = (sized(PADDING), sized(ICON), sized(22));
        let (name, state) = (sized(NAME), sized(STATE));
        let x = padding + icon + padding * 3 / 4;
        let words = across - padding * 2 - chevron - x;
        // Only a page can say how many lines words take on it.
        let Some(page) = Drawing::new(room(100), false) else {
            return;
        };
        let lines = page.count(&says.0, Letters::Plain, name, words).clamp(1, 2);
        let leading = name * 118 / 100;
        let more = if says.1.is_empty() {
            0
        } else {
            state * 120 / 100
        };
        let height = leading * lines + more + padding * 3 / 2;
        let Some(mut page) = Drawing::new(room(height), false) else {
            return;
        };
        let whole = Part::new(0, 0, across, height);
        page.button(whole, "", 1, None);
        warning(&mut page, (padding, (height - icon) / 2), icon);
        let y = page.lines(
            (x, padding * 3 / 4),
            &says.0,
            Letters::Plain,
            name,
            (words, leading),
            usize::try_from(lines).unwrap_or(1),
            INK,
        );
        let second = page.shortened(&says.1, Letters::Plain, state, words);
        page.words(
            (x, y),
            &second,
            Letters::Plain,
            state,
            Inks::on([255; 3]).quiet,
        );
        let (across_it, down_it) = (chevron as f32, chevron as f32 * 1.8);
        let at = Part::new(
            across - padding - chevron,
            (height - chevron * 18 / 10) / 2,
            chevron,
            chevron * 18 / 10,
        );
        trace(&mut page, at, INK, |x, y| {
            let tip = (across_it * 0.85, down_it * 0.5);
            from_line((x, y), (across_it * 0.15, down_it * 0.1), tip).min(from_line(
                (x, y),
                (across_it * 0.15, down_it * 0.9),
                tip,
            )) - 2.5
        });
        let size = room(height);
        let mut taps = page.turning();
        taps.push(Drawing::link(size, whole, kobo_sdk::action_id("attention")));
        self.alert = page
            .finish()
            .and_then(|drawn| {
                context.put_picture(ALERT, size.width, size.height, drawn.grey().to_vec())
            })
            .map(|picture| Alert {
                says,
                width,
                scale,
                picture,
                links: taps,
            });
    }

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
                level: (index % 3 == 0).then(|| "100%".into()),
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
                    let levels = cells.iter().filter(|cell| cell.level.is_some()).count();
                    assert_eq!(links.len(), cells.len() + levels);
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
