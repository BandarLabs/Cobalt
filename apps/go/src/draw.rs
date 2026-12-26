//! Draws the board as one picture.
//!
//! A board of nineteen lines has 361 points, far more than a screen may have
//! buttons, so the board is a picture and a tap on it arrives as a place in
//! that picture. Everything here is worked out in whole pixels of the panel
//! for the same reason: a picture as wide as the panel is shown without being
//! scaled, so its lines stay sharp and a tap needs no correction.
//!
//! The board is one flat light grey, a tone the panel has, so it is neither
//! broken up into dots nor left behind as a ghost. White stones need it: on
//! white paper they are only rings.

use kobo_sdk::DisplayMetrics;

use crate::letters::{Canvas, Cut, From, Letters};
use crate::rules::{star_points, Board, Stone};
use crate::sgf::Mark;
use crate::stone::Stones;

const PAPER: u8 = 0xff;
const INK: u8 = 0x00;
/// The wood.
pub const GROUND: u8 = 0xdd;
const LINE: u8 = 0x22;
/// The letters and numbers round the board: there when they are looked for.
const QUIET: u8 = 0x66;

/// The largest space between lines, in tenths of a millimetre. A small
/// problem drawn any larger looks like a poster.
const LARGEST_CELL: i32 = 110;
/// The smallest space a finger can be trusted with, in the same units. Below
/// it a tap only offers a stone, and a second tap plays it.
const STEADY_CELL: i32 = 64;

/// The part of a board that is drawn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Window {
    pub lines: usize,
    pub left: usize,
    pub top: usize,
    pub columns: usize,
    pub rows: usize,
}

impl Window {
    #[must_use]
    pub const fn whole(lines: usize) -> Self {
        Self {
            lines,
            left: 0,
            top: 0,
            columns: lines,
            rows: lines,
        }
    }

    /// The same part with more of the board round it, up to `columns` across
    /// and `rows` down, so that a small problem still fills the place it is
    /// given.
    #[must_use]
    fn wider(self, columns: usize, rows: usize) -> Self {
        let grown = |first: usize, count: usize, most: usize| {
            let most = most.clamp(count, self.lines);
            let more = most - count;
            let first = if first == 0 {
                0
            } else if first + count == self.lines {
                first.saturating_sub(more)
            } else {
                first.saturating_sub(more / 2).min(self.lines - most)
            };
            (first, most)
        };
        let (left, columns) = grown(self.left, self.columns, columns);
        let (top, rows) = grown(self.top, self.rows, rows);
        Self {
            lines: self.lines,
            left,
            top,
            columns,
            rows,
        }
    }

    #[cfg(test)]
    pub const fn holds(&self, point: usize) -> bool {
        let (column, row) = (point % self.lines, point / self.lines);
        column >= self.left
            && column < self.left + self.columns
            && row >= self.top
            && row < self.top + self.rows
    }
}

/// Where everything on the picture goes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Sheet {
    pub width: i32,
    pub height: i32,
    window: Window,
    /// The space between lines, across and down. A real board is a little
    /// longer than it is wide, because it is looked at from one end.
    across: i32,
    down: i32,
    /// The middle of the first point drawn.
    x: i32,
    y: i32,
    /// The size of the letters round the board, or nothing without them.
    letters: i32,
    /// The room above the board for the two players, or nothing.
    players: i32,
}

fn small_count(value: i32) -> usize {
    usize::try_from(value).unwrap_or(0)
}

fn small(value: usize) -> i32 {
    i32::try_from(value).unwrap_or(0)
}

/// What a page asks of its board.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Wanted {
    pub window: Window,
    pub letters: bool,
    pub players: bool,
}

impl Sheet {
    /// The largest board that fits the panel's width and `room` pixels down.
    #[must_use]
    pub fn new(metrics: &DisplayMetrics, room: i32, wanted: Wanted) -> Self {
        let Wanted {
            window,
            letters,
            players,
        } = wanted;
        let players = if players { metrics.tenth_mm(74) } else { 0 };
        let letters = if letters { metrics.tenth_mm(21) } else { 0 };
        // The letters stand clear of a stone on the edge line.
        let gutter = letters * 3 / 2;
        let edge = metrics.tenth_mm(6);
        let (columns, rows) = (small(window.columns), small(window.rows));
        let tall = (room - players - gutter * 5 / 6 - 2 * edge) / rows;
        let across = ((metrics.width - gutter - edge) / columns)
            .min(tall)
            .min(metrics.tenth_mm(LARGEST_CELL))
            .max(8);
        let down = (across * 14 / 13).min(tall).max(across);
        let window = window.wider(
            small_count((metrics.width - gutter - edge) / across),
            small_count((room - players - gutter * 5 / 6 - 2 * edge) / down),
        );
        let (columns, rows) = (small(window.columns), small(window.rows));
        let left = (metrics.width - columns * across - gutter) / 2 + gutter;
        Self {
            width: metrics.width,
            height: players + rows * down + gutter * 5 / 6 + 2 * edge,
            window,
            across,
            down,
            x: left + across / 2,
            y: players + edge + down / 2,
            letters,
            players,
        }
    }

    /// Whether a point is large enough to be hit at the first try.
    #[must_use]
    pub fn steady(&self, metrics: &DisplayMetrics) -> bool {
        self.across >= metrics.tenth_mm(STEADY_CELL)
    }

    /// The middle of a point, when it is in the part that is drawn.
    #[must_use]
    pub fn centre(&self, point: usize) -> Option<(i32, i32)> {
        let Window {
            lines,
            left,
            top,
            columns,
            rows,
        } = self.window;
        let column = (point % lines).checked_sub(left)?;
        let row = (point / lines).checked_sub(top)?;
        (column < columns && row < rows).then(|| {
            (
                self.x + small(column) * self.across,
                self.y + small(row) * self.down,
            )
        })
    }

    /// The point nearest a tap, or none when the tap is off the board.
    #[must_use]
    pub fn point_at(&self, x: u32, y: u32) -> Option<usize> {
        let place = |at: u32, first: i32, step: i32, count: usize| {
            let along = i32::try_from(at).ok()? - first + step / 2;
            let index = usize::try_from(along.div_euclid(step)).ok()?;
            (index < count).then_some(index)
        };
        let column = place(x, self.x, self.across, self.window.columns)? + self.window.left;
        let row = place(y, self.y, self.down, self.window.rows)? + self.window.top;
        Some(row * self.window.lines + column)
    }
}

/// What is on the board besides the stones.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Marks {
    /// The last move played.
    pub last: Option<usize>,
    /// The point a ko closes for this move.
    pub ko: Option<usize>,
    /// A stone offered and not yet played.
    pub ghost: Option<(usize, Stone)>,
    /// A move somebody asked to be shown.
    pub shown: Option<(usize, Stone)>,
    /// The stones a problem is about.
    pub targets: Vec<usize>,
    /// Whose each point is, once the game is being counted.
    pub owners: Vec<Option<Stone>>,
    pub dead: Vec<bool>,
    pub shapes: Vec<(usize, Mark)>,
    /// Numbers on stones, letters on empty points.
    pub labels: Vec<(usize, String)>,
    pub players: Option<Players>,
}

/// The two sides of a game, for the strip over the board: Black first.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Players {
    pub names: [String; 2],
    /// How many of the other side's stones each has taken.
    pub taken: [usize; 2],
    /// Points, once they are being counted.
    pub points: Option<[String; 2]>,
    pub turn: Option<Stone>,
    /// A word or two between them.
    pub between: String,
}

/// The letter of a column. `I` is left out, as it is on every printed board,
/// so that it is not read as a one.
#[must_use]
pub fn column_letter(column: usize) -> char {
    let letter = b'A' + u8::try_from(column).unwrap_or(0);
    char::from(if letter >= b'I' { letter + 1 } else { letter })
}

/// A point the way players write it: a letter across and a number up.
#[must_use]
pub fn name(point: usize, lines: usize) -> String {
    format!("{}{}", column_letter(point % lines), lines - point / lines)
}

/// The stones and letters already worked out, kept from one picture to the
/// next. A page has stones of at most a few sizes.
#[derive(Debug)]
pub struct Kit {
    stones: Vec<Stones>,
    pub letters: Letters,
}

impl Kit {
    #[must_use]
    pub fn new() -> Self {
        Self {
            stones: Vec::new(),
            letters: Letters::new(),
        }
    }

    /// Makes sure there are stones of this size and says which they are.
    fn stones(&mut self, across: i32) -> usize {
        if let Some(index) = self.stones.iter().position(|set| set.across() == across) {
            return index;
        }
        if self.stones.len() >= 5 {
            self.stones.remove(0);
        }
        self.stones.push(Stones::new(across));
        self.stones.len() - 1
    }

    /// One stone by itself, with its middle at a place.
    pub fn stone(&mut self, canvas: &mut Canvas, at: (i32, i32), across: i32, stone: Stone) {
        let set = self.stones(across);
        self.stones[set].shade(canvas, at);
        self.stones[set].lay(canvas, at, stone, 1);
    }
}

/// The board as grey pixels, `sheet.width` by `sheet.height`.
#[must_use]
pub fn board(kit: &mut Kit, sheet: &Sheet, board: &Board, marks: &Marks) -> Vec<u8> {
    let mut canvas = Canvas::new(sheet.width, sheet.height, GROUND);
    if sheet.players > 0 {
        canvas.fill(0, 0, sheet.width, sheet.players, PAPER);
        if let Some(players) = &marks.players {
            strip(kit, &mut canvas, sheet, players);
        }
    }
    let mut pen = Pen {
        bounds: (0, sheet.players, sheet.width, sheet.height),
        set: kit.stones(sheet.across),
        kit,
        sheet,
        canvas,
    };
    pen.lines();
    if sheet.letters > 0 {
        let offered = marks.ghost.or(marks.shown).map(|(point, _)| point);
        pen.letters(offered);
    }
    pen.stones(board, marks);
    for &(point, shape) in &marks.shapes {
        pen.shape(point, board.at(point), shape);
    }
    let numbered = |point| marks.labels.iter().any(|(at, _)| *at == point);
    for &point in marks.targets.iter().filter(|&&point| !numbered(point)) {
        if board.at(point).is_some() {
            pen.shape(point, board.at(point), Mark::Triangle);
        }
    }
    for (point, label) in &marks.labels {
        pen.label(*point, board.at(*point), label);
    }
    if let Some(point) = marks.ko {
        pen.ko(point);
    }
    if let Some(point) = marks.last.filter(|&point| !numbered(point)) {
        pen.last(point, board.at(point));
    }
    for (point, stone) in marks.ghost.into_iter().chain(marks.shown) {
        pen.ghost(point, stone);
    }
    if let Some((point, stone)) = marks.shown {
        pen.ring(point, against(stone));
    }
    pen.canvas.grey
}

/// The two players, Black on the left and White on the right, each with what
/// they have taken. A heavy rule stands under the side to move.
fn strip(kit: &mut Kit, canvas: &mut Canvas, sheet: &Sheet, players: &Players) {
    let tall = sheet.players;
    let (width, middle) = (sheet.width, sheet.width / 2);
    let stone = tall * 58 / 100;
    let inset = tall * 55 / 100;
    let line = tall * 44 / 100;
    let size = u32::try_from(tall * 42 / 100).unwrap_or(12);
    let rule = (tall / 12).max(3);
    let little = size * 7 / 10;
    let foot = line + tall * 14 / 100;
    if !players.between.is_empty() {
        let at = (middle, foot);
        kit.letters.write(
            canvas,
            &players.between,
            at,
            From::Middle,
            little,
            Cut::Text,
            QUIET,
        );
    }
    let between = kit.letters.width(&players.between, little, Cut::Text) / 2 + tall / 4;
    for (side, colour) in [Stone::Black, Stone::White].into_iter().enumerate() {
        // Everything on the right is the left seen in a mirror.
        let place = |x: i32| if side == 0 { x } else { width - x };
        kit.stone(canvas, (place(inset + stone / 2), line), stone, colour);
        let words = inset + stone + tall / 4;
        let end = middle - between;
        // A long name is written smaller, with room kept for its prisoners.
        let room = end - words - tall * 6 / 10;
        let wide = kit.letters.width(&players.names[side], size, Cut::Strong);
        let least = size * 6 / 10;
        let name_size = if wide > room {
            let smaller = i64::from(size) * i64::from(room.max(0)) / i64::from(wide.max(1));
            u32::try_from(smaller).unwrap_or(least).max(least)
        } else {
            size
        };
        let from = if side == 0 { From::Left } else { From::Right };
        kit.letters.write(
            canvas,
            &players.names[side],
            (place(words), foot),
            from,
            name_size,
            Cut::Strong,
            INK,
        );
        let used = words
            + kit
                .letters
                .width(&players.names[side], name_size, Cut::Strong);
        if let Some(points) = &players.points {
            let to = if side == 0 { From::Right } else { From::Left };
            kit.letters.write(
                canvas,
                &points[side],
                (place(end), foot),
                to,
                size,
                Cut::Text,
                INK,
            );
        } else {
            let taken = players.taken[side];
            prisoners(
                kit,
                canvas,
                (used + tall / 3, end, line, foot),
                size,
                colour,
                taken,
                &place,
            );
        }
        if players.turn == Some(colour) {
            let from = if side == 0 { 0 } else { middle };
            canvas.fill(from, tall - rule, middle, rule, INK);
        }
    }
}

/// Stones taken off the board, laid out in a row beside the one who took them:
/// each its own stone while there is room, and always their number.
fn prisoners(
    kit: &mut Kit,
    canvas: &mut Canvas,
    (from, to, line, foot): (i32, i32, i32, i32),
    size: u32,
    taker: Stone,
    count: usize,
    place: &dyn Fn(i32) -> i32,
) {
    if count == 0 {
        return;
    }
    let number = count.to_string();
    let wide = kit.letters.width(&number, size, Cut::Text);
    let stone = i32::try_from(size * 72 / 100).unwrap_or(12);
    let step = stone * 45 / 100;
    let room = to - from - wide - stone * 3 / 2;
    if room >= 0 {
        let shown = small(count).min(room / step + 1).min(9);
        let set = kit.stones(stone);
        for index in 0..shown {
            let at = (place(from + stone / 2 + index * step), line);
            kit.stones[set].shade(canvas, at);
            kit.stones[set].lay(canvas, at, taker.other(), 0);
        }
        let words = from + stone + (shown - 1) * step + stone / 3;
        let mirrored = place(0) != 0;
        let end = if mirrored { From::Right } else { From::Left };
        kit.letters.write(
            canvas,
            &number,
            (place(words), foot),
            end,
            size,
            Cut::Text,
            INK,
        );
    }
}

const fn against(stone: Stone) -> u8 {
    match stone {
        Stone::Black => PAPER,
        Stone::White => INK,
    }
}

struct Pen<'a> {
    /// Where the wood begins and ends: left, top, right and bottom.
    bounds: (i32, i32, i32, i32),
    kit: &'a mut Kit,
    /// Which of the kit's stones are this board's.
    set: usize,
    sheet: &'a Sheet,
    canvas: Canvas,
}

impl Pen<'_> {
    /// The thickness of a line on the board.
    fn stroke(&self) -> i32 {
        ((self.sheet.across + 18) / 36).max(1)
    }

    fn lines(&mut self) {
        let Sheet {
            window,
            across,
            down,
            x,
            y,
            ..
        } = *self.sheet;
        let stroke = self.stroke();
        let heavy = (stroke * 2).max(2);
        // A line runs to the middle of the last point at the edge of the
        // board, and on to the edge of the picture where the board goes on
        // past it. A few pixels too many are cut off there.
        let bounds = self.bounds;
        let west = if window.left > 0 { bounds.0 } else { x };
        let north = if window.top > 0 { bounds.1 } else { y };
        let east = if window.left + window.columns < window.lines {
            bounds.2
        } else {
            x + small(window.columns - 1) * across
        };
        let south = if window.top + window.rows < window.lines {
            bounds.3
        } else {
            y + small(window.rows - 1) * down
        };
        let edge = |line: usize| line == 0 || line == window.lines - 1;
        // The edge is drawn last, over the ends of the thin lines.
        for last in [false, true] {
            let (thick, tone) = if last { (heavy, INK) } else { (stroke, LINE) };
            for row in (0..window.rows).filter(|row| edge(window.top + row) == last) {
                let at = y + small(row) * down - thick / 2;
                let (from, to) = (
                    (west - heavy / 2).max(bounds.0),
                    (east + heavy - heavy / 2).min(bounds.2),
                );
                self.canvas.fill(from, at, to - from, thick, tone);
            }
            for column in (0..window.columns).filter(|column| edge(window.left + column) == last) {
                let at = x + small(column) * across - thick / 2;
                let (from, to) = (
                    (north - heavy / 2).max(bounds.1),
                    (south + heavy - heavy / 2).min(bounds.3),
                );
                self.canvas.fill(at, from, thick, to - from, tone);
            }
        }
        for point in star_points(window.lines) {
            if let Some((x, y)) = self.sheet.centre(point) {
                self.canvas
                    .disc(x * 10 + 5, y * 10 + 5, (across * 3 / 4).max(32), INK);
            }
        }
    }

    /// The letters under the board and the numbers beside it. The pair that
    /// names the stone on offer is set darker.
    fn letters(&mut self, offered: Option<usize>) {
        let Sheet {
            window,
            across,
            down,
            x,
            y,
            letters,
            ..
        } = *self.sheet;
        let size = u32::try_from(letters).unwrap_or(12);
        let picked = offered.map(|point| (point % window.lines, point / window.lines));
        let look = |chosen: bool| {
            if chosen {
                (Cut::Strong, INK)
            } else {
                (Cut::Text, QUIET)
            }
        };
        let foot = y + small(window.rows - 1) * down + down / 2 + letters * 5 / 8;
        for column in 0..window.columns {
            let (cut, tone) = look(picked.is_some_and(|(at, _)| at == window.left + column));
            let text = column_letter(window.left + column).to_string();
            let at = (x + small(column) * across, foot);
            self.kit
                .letters
                .centre(&mut self.canvas, &text, at, size, cut, tone);
        }
        let left = x - across / 2 - letters * 2 / 3;
        for row in 0..window.rows {
            let (cut, tone) = look(picked.is_some_and(|(_, at)| at == window.top + row));
            let text = (window.lines - window.top - row).to_string();
            let at = (left, y + small(row) * down);
            self.kit
                .letters
                .centre(&mut self.canvas, &text, at, size, cut, tone);
        }
    }

    fn stones(&mut self, board: &Board, marks: &Marks) {
        let is_dead = |point: usize| marks.dead.get(point).copied().unwrap_or(false);
        let here = |point: usize| self.sheet.centre(point).zip(board.at(point));
        let set = &self.kit.stones[self.set];
        for point in (0..board.size()).filter(|&point| !is_dead(point)) {
            if let Some((at, _)) = here(point) {
                set.shade(&mut self.canvas, at);
            }
        }
        for point in 0..board.size() {
            // Neighbouring stones are never cut alike.
            let cut = point % board.lines() * 2 + point / board.lines() * 3;
            match here(point) {
                Some((at, stone)) if is_dead(point) => {
                    set.hint(&mut self.canvas, at, stone, cut);
                }
                Some((at, stone)) => set.lay(&mut self.canvas, at, stone, cut),
                None => {}
            }
        }
        for point in 0..board.size() {
            let owner = marks.owners.get(point).copied().flatten();
            if let (Some(at), Some(owner)) = (self.sheet.centre(point), owner) {
                if board.at(point).is_none() || is_dead(point) {
                    self.territory(at, owner);
                }
            }
        }
    }

    /// The radius of a stone.
    const fn radius(&self) -> i32 {
        self.sheet.across * 47 / 100
    }

    /// A ring on the last stone played.
    fn last(&mut self, point: usize, stone: Option<Stone>) {
        if let Some(stone) = stone {
            self.ring(point, against(stone));
        }
    }

    fn ring(&mut self, point: usize, tone: u8) {
        let Some((x, y)) = self.sheet.centre(point) else {
            return;
        };
        let radius = self.sheet.across * 21 / 10;
        let thick = (self.sheet.across * 6 / 10).max(18);
        let reach = (radius + thick) / 10 + 1;
        for down in -reach..=reach {
            for across in -reach..=reach {
                #[allow(clippy::cast_precision_loss, reason = "less than a hundred pixels")]
                let share = {
                    let far = (across as f32).hypot(down as f32) * 10.0;
                    (thick as f32 / 2.0 - (far - radius as f32).abs()) / 10.0 + 0.5
                };
                let share = crate::letters::portion(share);
                self.canvas.lay(x + across, y + down, tone, share);
            }
        }
    }

    /// A small open square where a ko may not be taken back yet.
    fn ko(&mut self, point: usize) {
        if let Some((x, y)) = self.sheet.centre(point) {
            let half = (self.sheet.across / 5).max(4);
            let thick = self.stroke().max(2);
            self.canvas
                .fill(x - half, y - half, 2 * half + 1, 2 * half + 1, INK);
            let inner = half - thick;
            self.canvas
                .fill(x - inner, y - inner, 2 * inner + 1, 2 * inner + 1, GROUND);
        }
    }

    fn cross(&mut self, (x, y): (i32, i32), tone: u8) {
        let reach = self.radius() / 2;
        let half = self.stroke().max(2);
        for step in -reach..=reach {
            for down in [step, -step] {
                self.canvas
                    .fill(x + step - half, y + down - half, 2 * half, 2 * half, tone);
            }
        }
    }

    /// A small square of a side's own colour on a point that counts for it.
    fn territory(&mut self, (x, y): (i32, i32), owner: Stone) {
        let half = (self.sheet.across * 15 / 100).max(3);
        self.canvas
            .fill(x - half, y - half, 2 * half + 1, 2 * half + 1, INK);
        if owner == Stone::White {
            let inner = half - self.stroke().max(1);
            self.canvas
                .fill(x - inner, y - inner, 2 * inner + 1, 2 * inner + 1, PAPER);
        }
    }

    /// A stone held over the board, with the lines showing through it.
    fn ghost(&mut self, point: usize, stone: Stone) {
        if let Some(at) = self.sheet.centre(point) {
            self.kit.stones[self.set].hint(&mut self.canvas, at, stone, 1);
        }
    }

    /// Clears the lines away from an empty point, for something to be read
    /// there.
    fn clear(&mut self, (x, y): (i32, i32)) {
        self.canvas
            .disc(x * 10 + 5, y * 10 + 5, self.radius() * 8, GROUND);
    }

    fn shape(&mut self, point: usize, stone: Option<Stone>, shape: Mark) {
        let Some((x, y)) = self.sheet.centre(point) else {
            return;
        };
        let tone = stone.map_or(INK, against);
        if stone.is_none() {
            self.clear((x, y));
        }
        let reach = self.radius() * 5 / 10;
        let half = self.stroke().max(2);
        match shape {
            Mark::Cross => self.cross((x, y), tone),
            Mark::Circle => self.ring(point, tone),
            Mark::Square => {
                for step in -reach..=reach {
                    for (across, down) in
                        [(step, -reach), (step, reach), (-reach, step), (reach, step)]
                    {
                        self.canvas.fill(
                            x + across - half,
                            y + down - half,
                            2 * half,
                            2 * half,
                            tone,
                        );
                    }
                }
            }
            Mark::Triangle => {
                // Filled, a row at a time from the top.
                for row in 0..=reach * 3 / 2 {
                    let wide = row * 2 / 3;
                    self.canvas
                        .fill(x - wide, y - reach + row, 2 * wide + 1, 1, tone);
                }
            }
        }
    }

    fn label(&mut self, point: usize, stone: Option<Stone>, label: &str) {
        let Some(at) = self.sheet.centre(point) else {
            return;
        };
        if stone.is_none() {
            self.clear(at);
        }
        let room = self.radius() * 16 / 10;
        let largest = u32::try_from(self.sheet.across * 56 / 100).unwrap_or(12);
        let size = (12..=largest)
            .rev()
            .step_by(2)
            .find(|&size| self.kit.letters.width(label, size, Cut::Strong) <= room)
            .unwrap_or(12);
        let tone = stone.map_or(INK, against);
        self.kit
            .letters
            .centre(&mut self.canvas, label, at, size, Cut::Strong, tone);
    }
}

/// The four arrows that move an offered stone, drawn in a strip because the
/// platform has no arrows for up and down.
#[must_use]
pub fn arrows(width: i32, height: i32) -> Vec<u8> {
    let mut canvas = Canvas::new(width, height, PAPER);
    let slot = width / 4;
    let reach = slot.min(height) / 4;
    let half = (reach / 7).max(2);
    let mut dot = |x: i32, y: i32| canvas.disc(x * 10, y * 10, half * 10, INK);
    for (index, (across, down)) in ARROWS.into_iter().enumerate() {
        let (x, y) = (small(index) * slot + slot / 2, height / 2);
        // The shaft, then two strokes back from the point.
        for step in -reach..=reach {
            dot(x + across * step, y + down * step);
        }
        for step in 0..=reach * 4 / 5 {
            for side in [-step, step] {
                dot(
                    x + across * (reach - step) + down * side,
                    y + down * (reach - step) + across * side,
                );
            }
        }
    }
    canvas.grey
}

/// A board with nothing round it, for a page that shows one small: the lines,
/// the stones and the last move, with the board's own colour to its edge.
pub fn miniature(
    kit: &mut Kit,
    canvas: &mut Canvas,
    (left, top, side): (i32, i32, i32),
    window: Window,
    board: &Board,
    last: Option<usize>,
) {
    let (columns, rows) = (small(window.columns), small(window.rows));
    let cell = (side / columns).min(side / rows).max(4);
    let spare = |count: i32| (side - count * cell) / 2;
    let sheet = Sheet {
        width: canvas.width,
        height: canvas.height,
        window,
        across: cell,
        down: cell,
        x: left + spare(columns) + cell / 2,
        y: top + spare(rows) + cell / 2,
        letters: 0,
        players: 0,
    };
    canvas.fill(left, top, side, side, GROUND);
    let whole = std::mem::replace(canvas, Canvas::new(1, 1, PAPER));
    let mut pen = Pen {
        bounds: (left, top, left + side, top + side),
        set: kit.stones(cell),
        kit,
        sheet: &sheet,
        canvas: whole,
    };
    pen.lines();
    pen.stones(board, &Marks::default());
    if let Some(point) = last {
        pen.last(point, board.at(point));
    }
    *canvas = pen.canvas;
}

/// Left, up, down and right, in the order they are drawn.
pub const ARROWS: [(i32, i32); 4] = [(-1, 0), (0, -1), (0, 1), (1, 0)];

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::CLARA_BW_METRICS;

    fn whole(lines: usize) -> Sheet {
        Sheet::new(
            &CLARA_BW_METRICS,
            1_160,
            Wanted {
                window: Window::whole(lines),
                letters: true,
                players: true,
            },
        )
    }

    #[test]
    fn a_tap_anywhere_near_a_point_finds_that_point() {
        for lines in [9, 13, 19] {
            let sheet = whole(lines);
            let slack = sheet.across / 2 - 1;
            for point in 0..lines * lines {
                let (x, y) = sheet.centre(point).expect("on the board");
                for (across, down) in [(0, 0), (slack, -slack), (-slack, slack)] {
                    let tap = |at: i32| u32::try_from(at).expect("inside the picture");
                    assert_eq!(sheet.point_at(tap(x + across), tap(y + down)), Some(point));
                }
            }
        }
    }

    #[test]
    fn a_tap_in_the_margin_is_not_a_move() {
        let sheet = whole(9);
        assert_eq!(sheet.point_at(0, 0), None);
        let foot = u32::try_from(sheet.height - 1).expect("height");
        assert_eq!(sheet.point_at(500, foot), None);
    }

    #[test]
    fn the_whole_board_lies_inside_its_picture() {
        for lines in [9, 13, 19] {
            let sheet = whole(lines);
            let half = sheet.down / 2;
            for point in [0, lines * lines - 1] {
                let (x, y) = sheet.centre(point).expect("on the board");
                let side = sheet.across / 2;
                assert!(x - side >= 0 && x + side <= sheet.width);
                assert!(y - half >= 0 && y + half <= sheet.height);
            }
            assert!(sheet.height <= 1_160);
        }
    }

    #[test]
    fn nineteen_lines_need_a_second_tap_and_nine_do_not() {
        assert!(!whole(19).steady(&CLARA_BW_METRICS));
        assert!(whole(9).steady(&CLARA_BW_METRICS));
    }

    #[test]
    fn points_are_named_without_the_letter_i() {
        assert_eq!(name(0, 19), "A19");
        assert_eq!(name(8, 19), "J19");
        assert_eq!(name(360, 19), "T1");
        assert_eq!(name(72, 9), "A1");
    }

    #[test]
    fn stones_marks_and_ghosts_change_the_picture_where_they_stand() {
        let sheet = whole(9);
        let mut kit = Kit::new();
        let mut position = Board::new(9);
        let empty = board(&mut kit, &sheet, &position, &Marks::default());
        assert_eq!(
            empty.len(),
            usize::try_from(sheet.width * sheet.height).expect("size")
        );
        let at = |picture: &[u8], point: usize, off: i32| {
            let (x, y) = sheet.centre(point).expect("on the board");
            picture[usize::try_from(y * sheet.width + x + off).expect("inside")]
        };
        let off = sheet.across * 3 / 10;
        position.set(30, Some(Stone::Black));
        position.set(31, Some(Stone::White));
        let played = board(&mut kit, &sheet, &position, &Marks::default());
        assert!(at(&played, 30, off) <= 0x33);
        assert!(at(&played, 31, off) >= 0xee);
        let marked = board(
            &mut kit,
            &sheet,
            &position,
            &Marks {
                last: Some(30),
                ghost: Some((50, Stone::Black)),
                ..Marks::default()
            },
        );
        assert_eq!(at(&marked, 30, sheet.across * 21 / 100), PAPER);
        assert_ne!(at(&marked, 50, off / 2), at(&empty, 50, off / 2));
    }

    /// The reader sends the panel only what has changed, so the size of the
    /// change is what a tap costs.
    #[test]
    fn a_stone_changes_no_more_of_the_picture_than_its_own_place() {
        for lines in [9, 13, 19] {
            let sheet = whole(lines);
            let mut kit = Kit::new();
            let mut position = Board::new(lines);
            let before = board(&mut kit, &sheet, &position, &Marks::default());
            let point = lines * 4 + 4;
            position.set(point, Some(Stone::Black));
            let marks = Marks {
                last: Some(point),
                ..Marks::default()
            };
            let after = board(&mut kit, &sheet, &position, &marks);
            let (x, y) = sheet.centre(point).expect("on the board");
            let changed = before.iter().zip(&after).enumerate();
            for (index, _) in changed.filter(|(_, (before, after))| before != after) {
                let index = i32::try_from(index).expect("a small picture");
                let (across, down) = (index % sheet.width - x, index / sheet.width - y);
                assert!(across.abs() <= sheet.across * 6 / 10, "{lines}: {across}");
                assert!(down.abs() <= sheet.down * 6 / 10, "{lines}: {down}");
            }
        }
    }

    #[test]
    #[ignore = "prints how long a board takes to draw"]
    fn how_long_a_board_takes_to_draw() {
        for lines in [9, 19] {
            let sheet = whole(lines);
            let mut kit = Kit::new();
            let mut position = Board::new(lines);
            for point in (0..position.size()).step_by(2) {
                let stone = if point % 4 == 0 {
                    Stone::Black
                } else {
                    Stone::White
                };
                position.set(point, Some(stone));
            }
            let start = std::time::Instant::now();
            let _ = board(&mut kit, &sheet, &position, &Marks::default());
            let first = start.elapsed();
            let start = std::time::Instant::now();
            for _ in 0..20 {
                let _ = board(&mut kit, &sheet, &position, &Marks::default());
            }
            println!(
                "BOARD {lines}: first {first:?}, then {:?}",
                start.elapsed() / 20
            );
        }
    }

    #[test]
    fn a_corner_shows_the_edges_it_has_and_runs_on_where_it_has_none() {
        let window = Window {
            lines: 19,
            left: 0,
            top: 0,
            columns: 8,
            rows: 6,
        };
        let sheet = Sheet::new(
            &CLARA_BW_METRICS,
            1_000,
            Wanted {
                window,
                letters: false,
                players: false,
            },
        );
        assert_eq!(sheet.centre(8), None);
        // The rows go on for as long as there is room for them.
        assert!(sheet.centre(19 * 6).is_some());
        assert_eq!(sheet.centre(19 * 9), None);
        assert!(sheet.centre(19 * 5 + 7).is_some());
        assert!(sheet.steady(&CLARA_BW_METRICS));
    }
}
