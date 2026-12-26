//! A grey drawing in panel pixels, with smooth edges.
//!
//! Straight edges are filled a row at a time and only the curves are sampled,
//! because a board is drawn again after every move and the reader has one slow
//! core to draw it with. What is drawn more than once is drawn on a canvas of
//! its own and laid down whole.
//!
//! The board puzzles share this file word for word, so that their lines and
//! curves come out alike. None of them uses all of it.
#![allow(dead_code)]

pub const PAPER: u8 = 255;
pub const INK: u8 = 0;

/// How finely a curve is measured: eighths of a pixel, four samples a side.
pub const FINE: i32 = 8;
const SAMPLES: [i32; 4] = [1, 3, 5, 7];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Area {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// The same area with `by` pixels taken off every side.
    pub const fn inset(self, by: i32) -> Self {
        Self::new(
            self.x + by,
            self.y + by,
            self.width - by * 2,
            self.height - by * 2,
        )
    }
}

#[derive(Clone, Debug)]
pub struct Canvas {
    width: i32,
    height: i32,
    pixels: Vec<u8>,
}

/// A coordinate already known not to be negative, as a place in the pixels.
fn index(value: i32) -> usize {
    usize::try_from(value).unwrap_or(0)
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        Self {
            width,
            height,
            pixels: vec![PAPER; index(width) * index(height)],
        }
    }

    /// The width, the height and the pixels, as the runtime takes a picture.
    pub fn into_picture(self) -> (u32, u32, Vec<u8>) {
        (
            u32::try_from(self.width).unwrap_or(0),
            u32::try_from(self.height).unwrap_or(0),
            self.pixels,
        )
    }

    pub fn at(&self, x: i32, y: i32) -> u8 {
        self.pixels[index(y * self.width + x)]
    }

    pub fn fill(&mut self, area: Area, tone: u8) {
        let left = area.x.clamp(0, self.width);
        let right = (area.x + area.width).clamp(left, self.width);
        for y in area.y.max(0)..(area.y + area.height).min(self.height) {
            let row = y * self.width;
            self.pixels[index(row + left)..index(row + right)].fill(tone);
        }
    }

    /// Lays `tone` over a pixel, `share` sixteenths of the way.
    fn blend(&mut self, x: i32, y: i32, tone: u8, share: i32) {
        let pixel = &mut self.pixels[index(y * self.width + x)];
        let under = i32::from(*pixel);
        let mixed = under + (i32::from(tone) - under) * share / 16;
        *pixel = u8::try_from(mixed).unwrap_or(tone);
    }

    /// Fills whatever `inside` says is inside, asked in eighths of a pixel.
    fn curve(&mut self, area: Area, tone: u8, inside: impl Fn(i32, i32) -> bool) {
        for y in area.y.max(0)..(area.y + area.height).min(self.height) {
            for x in area.x.max(0)..(area.x + area.width).min(self.width) {
                let hits = SAMPLES
                    .iter()
                    .flat_map(|down| SAMPLES.iter().map(move |along| (*along, *down)))
                    .filter(|(along, down)| inside(x * FINE + along, y * FINE + down))
                    .count();
                if hits > 0 {
                    self.blend(x, y, tone, i32::try_from(hits).unwrap_or(16));
                }
            }
        }
    }

    /// A round spot. The centre and the radius are in eighths of a pixel.
    pub fn disc(&mut self, centre: (i32, i32), radius: i32, tone: u8) {
        let reach = radius / FINE + 1;
        let (x, y) = (centre.0 / FINE, centre.1 / FINE);
        self.curve(
            Area::new(x - reach, y - reach, reach * 2 + 1, reach * 2 + 1),
            tone,
            |px, py| {
                let (dx, dy) = (px - centre.0, py - centre.1);
                dx * dx + dy * dy <= radius * radius
            },
        );
    }

    /// A rectangle with rounded corners.
    pub fn rounded(&mut self, area: Area, radius: i32, tone: u8) {
        if area.width <= 0 || area.height <= 0 {
            return;
        }
        let radius = radius.clamp(0, area.width.min(area.height) / 2);
        self.fill(
            Area::new(
                area.x,
                area.y + radius,
                area.width,
                area.height - radius * 2,
            ),
            tone,
        );
        let across = area.width - radius * 2;
        for y in [area.y, area.y + area.height - radius] {
            self.fill(Area::new(area.x + radius, y, across, radius), tone);
        }
        let far = radius * FINE;
        for (x, centre_x) in [
            (area.x, area.x + radius),
            (area.x + area.width - radius, area.x + area.width - radius),
        ] {
            for (y, centre_y) in [
                (area.y, area.y + radius),
                (area.y + area.height - radius, area.y + area.height - radius),
            ] {
                self.curve(Area::new(x, y, radius, radius), tone, |px, py| {
                    let (dx, dy) = (px - centre_x * FINE, py - centre_y * FINE);
                    dx * dx + dy * dy <= far * far
                });
            }
        }
    }

    /// A straight stroke with round ends. Ends and thickness are in eighths
    /// of a pixel.
    pub fn stroke(&mut self, from: (i32, i32), to: (i32, i32), thickness: i32, tone: u8) {
        let reach = thickness / 2;
        let left = (from.0.min(to.0) - reach) / FINE - 1;
        let top = (from.1.min(to.1) - reach) / FINE - 1;
        let right = (from.0.max(to.0) + reach) / FINE + 1;
        let foot = (from.1.max(to.1) + reach) / FINE + 1;
        let (along_x, along_y) = (i64::from(to.0 - from.0), i64::from(to.1 - from.1));
        let length = along_x * along_x + along_y * along_y;
        let near = i64::from(reach) * i64::from(reach);
        self.curve(
            Area::new(left, top, right - left + 1, foot - top + 1),
            tone,
            |px, py| {
                let (dx, dy) = (i64::from(px - from.0), i64::from(py - from.1));
                let along = dx * along_x + dy * along_y;
                if along <= 0 || length == 0 {
                    dx * dx + dy * dy <= near
                } else if along >= length {
                    let (dx, dy) = (dx - along_x, dy - along_y);
                    dx * dx + dy * dy <= near
                } else {
                    let off = dx * along_y - dy * along_x;
                    off * off <= near * length
                }
            },
        );
    }

    /// An upright oval. The centre and both radii are in eighths of a pixel.
    pub fn oval(&mut self, centre: (i32, i32), (across, down): (i32, i32), tone: u8) {
        if across <= 0 || down <= 0 {
            return;
        }
        let (left, top) = ((centre.0 - across) / FINE - 1, (centre.1 - down) / FINE - 1);
        let size = (across * 2 / FINE + 3, down * 2 / FINE + 3);
        let (wide, tall) = (
            i64::from(across) * i64::from(across),
            i64::from(down) * i64::from(down),
        );
        self.curve(Area::new(left, top, size.0, size.1), tone, |px, py| {
            let (dx, dy) = (i64::from(px - centre.0), i64::from(py - centre.1));
            dx * dx * tall + dy * dy * wide <= wide * tall
        });
    }

    /// Whatever is inside a closed outline, its corners in eighths of a pixel.
    pub fn polygon(&mut self, corners: &[(i32, i32)], tone: u8) {
        let bounds = |pick: fn(&(i32, i32)) -> i32| {
            let values = || corners.iter().map(pick);
            values().min().zip(values().max())
        };
        let (Some((left, right)), Some((top, foot))) = (bounds(|p| p.0), bounds(|p| p.1)) else {
            return;
        };
        let area = Area::new(
            left / FINE - 1,
            top / FINE - 1,
            (right - left) / FINE + 3,
            (foot - top) / FINE + 3,
        );
        self.curve(area, tone, |x, y| {
            let mut inside = false;
            let mut before = corners[corners.len() - 1];
            for &corner in corners {
                let ((x1, y1), (x2, y2)) = (before, corner);
                // The sample is measured from the edge without dividing, so
                // two outlines that share an edge share it exactly.
                if (y1 > y) != (y2 > y) {
                    let run = i64::from(x2 - x1) * i64::from(y - y1);
                    let rise = i64::from(y2 - y1);
                    let ahead = i64::from(x - x1) * rise;
                    if (rise > 0 && ahead < run) || (rise < 0 && ahead > run) {
                        inside = !inside;
                    }
                }
                before = corner;
            }
            inside
        });
    }

    /// A frame `weight` thick just inside an area.
    pub fn frame(&mut self, area: Area, weight: i32, tone: u8) {
        let Area {
            x,
            y,
            width,
            height,
        } = area;
        self.fill(Area::new(x, y, width, weight), tone);
        self.fill(Area::new(x, y + height - weight, width, weight), tone);
        self.fill(Area::new(x, y, weight, height), tone);
        self.fill(Area::new(x + width - weight, y, weight, height), tone);
    }

    /// A tick that stands in a square `size` across.
    pub fn tick(&mut self, x: i32, y: i32, size: i32, tone: u8) {
        let at = |along: i32, down: i32| {
            (
                x * FINE + size * FINE * along / 100,
                y * FINE + size * FINE * down / 100,
            )
        };
        let thick = (size * FINE / 7).max(FINE * 2);
        self.stroke(at(8, 55), at(38, 86), thick, tone);
        self.stroke(at(38, 86), at(94, 16), thick, tone);
    }

    /// Lays another drawing down over this one with its corner at `x`, `y`.
    pub fn lay(&mut self, other: &Self, x: i32, y: i32) {
        let left = x.clamp(0, self.width);
        let right = (x + other.width).clamp(left, self.width);
        for row in y.max(0)..(y + other.height).min(self.height) {
            let from = index((row - y) * other.width + left - x);
            let to = index(row * self.width + left);
            let run = index(right - left);
            self.pixels[to..to + run].copy_from_slice(&other.pixels[from..from + run]);
        }
    }

    /// The same drawing with its rows for columns.
    pub fn turned(&self) -> Self {
        let mut turned = Self::new(self.height, self.width);
        for y in 0..turned.height {
            for x in 0..turned.width {
                turned.pixels[index(y * turned.width + x)] = self.pixels[index(x * self.width + y)];
            }
        }
        turned
    }

    /// Lays `tone` over one pixel as thickly as `cover` says, up to 255.
    pub fn ink(&mut self, x: i32, y: i32, tone: u8, cover: u8) {
        if cover == 0 || !(0..self.width).contains(&x) || !(0..self.height).contains(&y) {
            return;
        }
        let pixel = &mut self.pixels[index(y * self.width + x)];
        let mixed = u16::from(*pixel) * u16::from(255 - cover) + u16::from(tone) * u16::from(cover);
        *pixel = u8::try_from((mixed + 127) / 255).unwrap_or(tone);
    }

    /// Sets one pixel, if it is on the drawing.
    pub fn set(&mut self, x: i32, y: i32, tone: u8) {
        if (0..self.width).contains(&x) && (0..self.height).contains(&y) {
            self.pixels[index(y * self.width + x)] = tone;
        }
    }

    pub const fn size(&self) -> (i32, i32) {
        (self.width, self.height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rounded_block_is_solid_inside_and_empty_at_its_corners() {
        let mut canvas = Canvas::new(60, 40);
        canvas.rounded(Area::new(5, 5, 50, 30), 10, INK);
        assert_eq!(canvas.at(30, 20), INK);
        assert_eq!(canvas.at(5, 20), INK);
        assert_eq!(canvas.at(5, 5), PAPER);
        assert_eq!(canvas.at(54, 34), PAPER);
        assert_eq!(canvas.at(4, 20), PAPER);
    }

    #[test]
    fn drawing_past_the_edge_is_cut_off_rather_than_refused() {
        let mut canvas = Canvas::new(20, 20);
        canvas.fill(Area::new(-5, -5, 100, 8), INK);
        canvas.disc((0, 19 * FINE), 6 * FINE, INK);
        canvas.stroke(
            (10 * FINE, 10 * FINE),
            (90 * FINE, 10 * FINE),
            3 * FINE,
            INK,
        );
        assert_eq!(canvas.at(19, 2), INK);
        assert_eq!(canvas.at(19, 3), PAPER);
        assert_eq!(canvas.at(19, 10), INK);
    }

    #[test]
    fn two_outlines_that_share_an_edge_leave_nothing_between_them_and_overlap_nowhere() {
        let mut canvas = Canvas::new(40, 40);
        let (left, right) = ((5 * FINE, 5 * FINE), (35 * FINE, 5 * FINE));
        let (foot, middle) = ((35 * FINE, 35 * FINE), (5 * FINE, 35 * FINE));
        canvas.polygon(&[left, right, foot], INK);
        assert_eq!(canvas.at(30, 10), INK);
        assert_eq!(canvas.at(10, 30), PAPER);
        canvas.polygon(&[left, foot, middle], INK);
        assert_eq!(canvas.at(10, 30), INK);
        assert_eq!(canvas.at(2, 20), PAPER);
    }

    #[test]
    fn a_drawing_laid_over_the_edge_is_cut_off_there_and_turning_twice_changes_nothing() {
        let mut stamp = Canvas::new(6, 4);
        stamp.fill(Area::new(0, 0, 3, 2), INK);
        let mut canvas = Canvas::new(10, 10);
        canvas.lay(&stamp, 8, 9);
        canvas.lay(&stamp, -1, -1);
        assert_eq!((canvas.at(9, 9), canvas.at(1, 0)), (INK, INK));
        assert_eq!((canvas.at(2, 0), canvas.at(7, 9)), (PAPER, PAPER));
        assert_eq!(stamp.turned().size(), (4, 6));
        assert_eq!(stamp.turned().at(1, 2), INK);
        assert_eq!(stamp.turned().turned().into_picture(), stamp.into_picture());
    }
}
