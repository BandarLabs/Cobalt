//! How much of each pixel a shape covers, to the exact part of its area.
//!
//! An edge that goes through a pixel leaves two numbers there: how far it
//! goes down, which holds for all pixels to the right as well, and how much
//! of this pixel itself is to its right. Adding them up along a row gives the
//! part that is covered. Only pixels with an edge in them take memory, so a
//! box as large as the page costs no more than its outline.

use super::area::Area;

struct Cell {
    y: i32,
    x: i32,
    down: f32,
    here: f32,
}

/// The pixels that a shape covers, as stretches of rows that are covered
/// alike.
#[derive(Clone, Debug, Default)]
pub struct Spans {
    top: i32,
    /// Where the stretches of each row begin, and where the last one ends.
    rows: Vec<u32>,
    spans: Vec<(i32, i32, u8)>,
}
impl Spans {
    /// Takes away from a row of amounts what is not covered here.
    pub fn cut(&self, y: i32, x: i32, row: &mut [u8]) {
        self.each_part(y, x, row, |part, amount| match amount {
            255 => {}
            0 => part.fill(0),
            c => part.iter_mut().for_each(|v| *v = of(*v, c)),
        });
    }
    /// Takes away from a row of amounts what is covered here.
    pub fn leave(&self, y: i32, x: i32, row: &mut [u8]) {
        self.each_part(y, x, row, |part, amount| match amount {
            0 => {}
            255 => part.fill(0),
            c => part.iter_mut().for_each(|v| *v = of(*v, 255 - c)),
        });
    }
    /// Calls for every part of a row that is covered alike, also where that
    /// is not at all.
    fn each_part(&self, y: i32, x: i32, row: &mut [u8], mut f: impl FnMut(&mut [u8], u8)) {
        let len = row.len() as i32;
        let at = usize::try_from(y - self.top).unwrap_or(usize::MAX);
        let spans = match (self.rows.get(at), self.rows.get(at.saturating_add(1))) {
            (Some(&a), Some(&b)) => &self.spans[a as usize..b as usize],
            _ => &[],
        };
        let mut done = 0;
        for &(from, count, amount) in spans {
            let a = (from - x).clamp(done, len);
            let b = (from + count - x).clamp(a, len);
            f(&mut row[done as usize..a as usize], 0);
            f(&mut row[a as usize..b as usize], amount);
            done = b;
        }
        f(&mut row[done as usize..], 0);
    }
}

/// `a` of `b`, where 255 is all.
#[inline]
pub fn of(a: u8, b: u8) -> u8 {
    let t = u16::from(a) * u16::from(b) + 128;
    ((t + (t >> 8)) >> 8) as u8
}

/// Takes the outline of a shape.
pub struct Cover {
    area: Area,
    cells: Vec<Cell>,
    first: [f32; 2],
    at: [f32; 2],
    /// What is gone around twice is not covered.
    is_odd: bool,
    /// With so many cells those of the same pixel are added up.
    full: usize,
}
impl Cover {
    /// Nothing outside of `area` is looked at.
    pub fn new(area: Area) -> Self {
        Cover {
            area,
            cells: Vec::new(),
            first: [0.0; 2],
            at: [0.0; 2],
            is_odd: false,
            full: 1 << 18,
        }
    }
    pub fn area(&self) -> Area {
        self.area
    }
    /// Leaves out what an even number of its lines goes around.
    pub fn count_rounds(&mut self) {
        self.is_odd = true;
    }
    /// About how many pixels its outline goes through.
    pub fn length(&self) -> usize {
        self.cells.len()
    }
    pub fn move_to(&mut self, p: [f32; 2]) {
        self.close();
        self.first = p;
        self.at = p;
    }
    pub fn close(&mut self) {
        self.line_to(self.first);
    }
    pub fn line_to(&mut self, p: [f32; 2]) {
        self.edge(self.at, p);
        self.at = p;
        if self.cells.len() > self.full {
            self.squeeze();
        }
    }
    /// Lines that go to and fro over the same pixels take no more room than
    /// there are pixels.
    fn squeeze(&mut self) {
        self.cells.sort_unstable_by_key(|c| (c.y, c.x));
        self.cells.dedup_by(|c, into| {
            let same = (c.y, c.x) == (into.y, into.x);
            if same {
                into.down += c.down;
                into.here += c.here;
            }
            same
        });
        self.full = self.full.max(self.cells.len() * 2);
    }
    pub fn quad_to(&mut self, c: [f32; 2], p: [f32; 2]) {
        let a = self.at;
        let bend = far(a, c, p);
        let n = steps(0.25 * bend);
        for i in 1..n {
            let t = i as f32 / n as f32;
            let s = 1.0 - t;
            let at = |k: usize| s * s * a[k] + 2.0 * s * t * c[k] + t * t * p[k];
            self.line_to([at(0), at(1)]);
        }
        self.line_to(p);
    }
    pub fn cubic_to(&mut self, c: [f32; 2], d: [f32; 2], p: [f32; 2]) {
        let a = self.at;
        let bend = far(a, c, d).max(far(c, d, p));
        let n = steps(0.75 * bend);
        for i in 1..n {
            let t = i as f32 / n as f32;
            let s = 1.0 - t;
            let at = |k: usize| {
                s * s * s * a[k]
                    + 3.0 * s * s * t * c[k]
                    + 3.0 * s * t * t * d[k]
                    + t * t * t * p[k]
            };
            self.line_to([at(0), at(1)]);
        }
        self.line_to(p);
    }
    pub fn polygon(&mut self, points: &[[f32; 2]]) {
        let Some((&first, rest)) = points.split_first() else {
            return;
        };
        self.move_to(first);
        rest.iter().for_each(|&p| self.line_to(p));
        self.close();
    }

    fn edge(&mut self, a: [f32; 2], b: [f32; 2]) {
        let sum = a[0] + a[1] + b[0] + b[1];
        if a[1] == b[1] || !sum.is_finite() || self.area.is_empty() {
            return;
        }
        let (way, a, b) = if a[1] < b[1] {
            (1.0, a, b)
        } else {
            (-1.0, b, a)
        };
        let area = self.area;
        let top = a[1].max(area.top as f32);
        let bottom = b[1].min(area.bottom as f32);
        if top >= bottom {
            return;
        }
        let slope = (b[0] - a[0]) / (b[1] - a[1]);
        let at = |y: f32| {
            let x = a[0] + (y - a[1]) * slope;
            x.max(a[0].min(b[0])).min(a[0].max(b[0]))
        };
        let (left, right) = (area.left as f32, area.right as f32);
        let ends = [at(top), at(bottom)];
        if ends[0] >= right && ends[1] >= right {
            return;
        }
        if ends[0] >= left && ends[0] <= right && ends[1] >= left && ends[1] <= right {
            return self.inside(top, bottom, way, at);
        }
        // What is left of the area counts as if it were at its edge, since
        // everything to the right of it is still covered. What is beyond the
        // right edge covers nothing that is seen.
        let cut = |x: f32| (a[1] + (x - a[0]) / slope).max(top).min(bottom);
        let mut cuts = [top, cut(left), cut(right), bottom];
        if cuts[1] > cuts[2] {
            cuts.swap(1, 2);
        }
        for pair in cuts.windows(2) {
            if pair[0] >= pair[1] {
                continue;
            }
            let middle = at((pair[0] + pair[1]) / 2.0);
            if middle <= left {
                self.inside(pair[0], pair[1], way, |_| left);
            } else if middle < right {
                self.inside(pair[0], pair[1], way, |y| at(y).max(left).min(right));
            }
        }
    }
    /// An edge that is within the area.
    fn inside(&mut self, top: f32, bottom: f32, way: f32, at: impl Fn(f32) -> f32) {
        let mut y = top;
        let mut x = at(y);
        while y < bottom {
            let row = y.floor();
            let next = (row + 1.0).min(bottom);
            let to = at(next);
            self.within(row as i32, x, to, (next - y) * way);
            (x, y) = (to, next);
        }
    }
    /// The part of an edge that is in one row.
    fn within(&mut self, y: i32, from: f32, to: f32, down: f32) {
        let (low, high) = (from.min(to), from.max(to));
        let first = low.floor();
        if high <= first + 1.0 {
            let here = down * (1.0 - ((low + high) / 2.0 - first));
            self.cells.push(Cell {
                y,
                x: first as i32,
                down,
                here,
            });
            return;
        }
        let each = down / (high - low);
        let mut x = low;
        while x < high {
            let cell = x.floor();
            let next = (cell + 1.0).min(high);
            let down = (next - x) * each;
            let here = down * (1.0 - ((x + next) / 2.0 - cell));
            self.cells.push(Cell {
                y,
                x: cell as i32,
                down,
                here,
            });
            x = next;
        }
    }

    /// Calls with a row, the first pixel, how many follow that are covered
    /// alike and how far, 255 being all. Rows come from the top and stretches
    /// from the left.
    pub fn each(mut self, mut f: impl FnMut(i32, i32, i32, u8)) {
        self.close();
        self.cells.sort_unstable_by_key(|c| (c.y, c.x));
        let is_odd = self.is_odd;
        let part = |v: f32| {
            let v = match is_odd {
                true => 1.0 - (v.abs() % 2.0 - 1.0).abs(),
                false => v.abs().min(1.0),
            };
            (v * 255.0 + 0.5) as u8
        };
        let mut cells = &self.cells[..];
        while let Some(first) = cells.first() {
            let y = first.y;
            let mut sum = 0.0;
            while let Some(c) = cells.first().filter(|c| c.y == y) {
                let x = c.x;
                let (mut here, mut down) = (0.0, 0.0);
                while let Some(c) = cells.first().filter(|c| c.y == y && c.x == x) {
                    here += c.here;
                    down += c.down;
                    cells = &cells[1..];
                }
                if x >= self.area.right {
                    continue;
                }
                let amount = part(sum + here);
                if amount > 0 {
                    f(y, x, 1, amount);
                }
                sum += down;
                let next = cells.first().filter(|c| c.y == y);
                let end = next.map_or(self.area.right, |c| c.x.min(self.area.right));
                let amount = part(sum);
                if amount > 0 && end > x + 1 {
                    f(y, x + 1, end - x - 1, amount);
                }
            }
        }
    }
    pub fn spans(self) -> Spans {
        let mut out = Spans {
            top: self.area.top,
            ..Spans::default()
        };
        self.each(|y, x, count, amount| {
            while out.top + out.rows.len() as i32 <= y {
                out.rows.push(out.spans.len() as u32);
            }
            out.spans.push((x, count, amount));
        });
        out.rows.push(out.spans.len() as u32);
        out
    }
}
/// How far the middle one of three points is from halfway between the others,
/// twice.
fn far(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (a[0] - 2.0 * b[0] + c[0]).hypot(a[1] - 2.0 * b[1] + c[1])
}
/// Into how many straight parts a curve is cut, so that none is more than a
/// tenth of a pixel off.
fn steps(off: f32) -> usize {
    ((off * 10.0).sqrt().ceil() as usize).clamp(1, 200)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(c: Cover) -> Vec<Vec<u8>> {
        let a = c.area;
        let mut out = vec![vec![0; a.width()]; a.height()];
        c.each(|y, x, n, v| {
            for i in x..x + n {
                out[(y - a.top) as usize][(i - a.left) as usize] = v;
            }
        });
        out
    }
    #[test]
    fn a_pixel_is_covered_as_far_as_the_shape_is_in_it() {
        let mut c = Cover::new(Area::new(0, 0, 4, 3));
        c.polygon(&[[0.5, 0.25], [3.0, 0.25], [3.0, 2.0], [0.5, 2.0]]);
        assert_eq!(
            picture(c),
            [[96, 191, 191, 0], [128, 255, 255, 0], [0, 0, 0, 0]]
        );
    }
    #[test]
    fn a_shape_that_is_larger_than_the_area_covers_all_of_it() {
        let mut c = Cover::new(Area::new(2, 2, 5, 4));
        c.polygon(&[[-9.0, -9.0], [90.0, -9.0], [90.0, 90.0], [-9.0, 90.0]]);
        assert_eq!(picture(c), [[255; 3]; 2]);
    }
    #[test]
    fn a_slanted_edge_halves_the_pixels_it_goes_through() {
        let mut c = Cover::new(Area::new(0, 0, 3, 3));
        c.polygon(&[[-3.0, -3.0], [6.0, 6.0], [-3.0, 6.0]]);
        assert_eq!(picture(c), [[128, 0, 0], [255, 128, 0], [255, 255, 128]]);
    }
    #[test]
    fn a_hole_that_goes_the_other_way_round_stays_open() {
        let mut c = Cover::new(Area::new(0, 0, 3, 3));
        c.polygon(&[[0.0, 0.0], [3.0, 0.0], [3.0, 3.0], [0.0, 3.0]]);
        c.polygon(&[[1.0, 1.0], [1.0, 2.0], [2.0, 2.0], [2.0, 1.0]]);
        assert_eq!(picture(c), [[255; 3], [255, 0, 255], [255; 3]]);
    }
    #[test]
    fn what_is_gone_around_twice_is_left_out_when_rounds_count() {
        let line = [
            [0.0, 0.0],
            [3.0, 0.0],
            [3.0, 3.0],
            [0.0, 3.0],
            [0.0, 1.0],
            [2.0, 1.0],
            [2.0, 2.0],
            [1.0, 2.0],
            [1.0, 1.0],
            [0.0, 1.0],
        ];
        let mut c = Cover::new(Area::new(0, 0, 3, 3));
        c.polygon(&line);
        assert_eq!(picture(c), [[255; 3]; 3]);
        let mut c = Cover::new(Area::new(0, 0, 3, 3));
        c.count_rounds();
        c.polygon(&line);
        assert_eq!(picture(c), [[255; 3], [255, 0, 255], [255; 3]]);
    }
    #[test]
    fn spans_cut_a_row_and_leave_the_rest_of_it() {
        let mut c = Cover::new(Area::new(0, 0, 9, 3));
        c.polygon(&[[2.0, 1.0], [5.5, 1.0], [5.5, 2.0], [2.0, 2.0]]);
        let s = c.spans();
        let mut row = [255; 6];
        s.cut(1, 1, &mut row);
        assert_eq!(row, [0, 255, 255, 255, 128, 0]);
        let mut row = [200; 6];
        s.leave(1, 1, &mut row);
        assert_eq!(row, [200, 0, 0, 0, 100, 200]);
        let mut row = [255; 6];
        s.cut(0, 1, &mut row);
        assert_eq!(row, [0; 6]);
    }
}
