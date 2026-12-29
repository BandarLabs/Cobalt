//! The four sides of a box.

use super::area::{whole, Area, Space};
use super::cover::Cover;
use super::outline::Round;
use crate::scene::{Color, LineStyle, Rect, Shape};

/// What of a border is painted at once with one color.
pub struct Part {
    pub color: Color,
    pub what: What,
}
pub enum What {
    Areas(Vec<Area>),
    Cover(Cover),
}

/// How thick the lines at the sides of a box are in pixels. What is there at
/// all takes at least one.
///
/// One that is no whole number of pixels, as in a layer that is made larger,
/// ends at the pixel that [`Space::snap`] has what is within it begin at.
/// Nothing of what is behind is seen between the two then.
pub fn thick(rect: &Rect, widths: &[f32; 4], space: &Space) -> [i32; 4] {
    let ([x, y], [wide, high]) = (rect.at, rect.size);
    let ends = [y, x + wide, y + high, x];
    std::array::from_fn(|i| {
        let k = 1 - i % 2;
        let w = widths[i] * space.scale[k];
        if w <= 0.0 || w.is_nan() {
            return 0;
        }
        let near = w.round();
        if w <= 1.0 || (w - near).abs() < 0.02 {
            return whole(near).max(1);
        }
        if space.scale[k] == 1.0 {
            // Told in parts of a pixel, it gets no thicker than that.
            return whole(w.floor());
        }
        let pixel = |v: f32| (v * space.scale[k] + space.moved[k]).round();
        let inner = match i {
            1 | 2 => ends[i] - widths[i],
            _ => ends[i] + widths[i],
        };
        whole((pixel(inner) - pixel(ends[i])).abs()).max(1)
    })
}

/// The darker and the lighter shade of a side that looks raised or sunken. As
/// far apart as pages expect them: a third of all there is to either side.
fn shades(c: Color) -> [Color; 2] {
    const STEP: u16 = 84;
    let [r, g, b, a] = c.0;
    let most = u16::from(r.max(g).max(b));
    // Black has nothing darker, so there both are lighter.
    if most < 32 {
        let up = |by: u16| [r, g, b].map(|v| (u16::from(v) + by) as u8).with(a);
        return [Color(up(STEP)), Color(up(2 * STEP))];
    }
    let to = |new: u16| {
        let part = |v: u8| (u16::from(v) * new / most) as u8;
        Color([r, g, b].map(part).with(a))
    };
    let light = if most >= 230 {
        most
    } else {
        (most + STEP).min(255)
    };
    [to(most.saturating_sub(STEP)), to(light)]
}
trait With {
    fn with(self, alpha: u8) -> [u8; 4];
}
impl With for [u8; 3] {
    fn with(self, alpha: u8) -> [u8; 4] {
        [self[0], self[1], self[2], alpha]
    }
}

/// How wide each side is in pixels.
fn wide(rect: &Rect, space: &Space, widths: &[f32; 4], styles: &[LineStyle; 4]) -> [i32; 4] {
    let all = thick(rect, widths, space);
    std::array::from_fn(|i| match styles[i] {
        LineStyle::None => 0,
        _ => all[i],
    })
}
/// The four sides, where they are plain ones of one color around a box with
/// straight corners.
fn straight(
    round: &Round,
    wide: [i32; 4],
    styles: &[LineStyle; 4],
    colors: &[Color; 4],
) -> Option<[Area; 4]> {
    let any = (0..4).find(|&i| wide[i] > 0 && colors[i].0[3] > 0)?;
    let alike = |i: usize| styles[i] == LineStyle::Solid && colors[i] == colors[any];
    if !round.is_square() || !(0..4).all(|i| wide[i] == 0 || alike(i)) {
        return None;
    }
    let Area {
        left,
        top,
        right,
        bottom,
    } = round.area;
    let upper = (top + wide[0]).min(bottom);
    let lower = (bottom - wide[2]).max(upper);
    Some([
        Area::new(left, top, right, upper),
        Area::new(right - wide[1], upper, right, lower),
        Area::new(left, lower, right, bottom),
        Area::new(left, upper, left + wide[3], lower),
    ])
}
/// The same for whoever wants to know where they are and paints nothing.
pub fn lines(
    shape: &Shape,
    space: &Space,
    widths: &[f32; 4],
    styles: &[LineStyle; 4],
    colors: &[Color; 4],
) -> Option<[Area; 4]> {
    let round = Round::new(shape, space);
    let wide = wide(&shape.rect, space, widths, styles);
    straight(&round, wide, styles, colors)
}

pub fn parts(
    shape: &Shape,
    space: &Space,
    widths: &[f32; 4],
    styles: &[LineStyle; 4],
    colors: &[Color; 4],
    within: Area,
) -> Vec<Part> {
    let round = Round::new(shape, space);
    let area = round.area;
    let within = within.and(&area);
    let mut out = Vec::new();
    if within.is_empty() {
        return out;
    }
    let wide = wide(&shape.rect, space, widths, styles);
    let seen = |i: usize| wide[i] > 0 && colors[i].0[3] > 0;
    let square = round.is_square();
    let mut sides: Vec<usize> = (0..4).filter(|&i| seen(i)).collect();
    let Some(&any) = sides.first() else {
        return out;
    };
    if let Some(areas) = straight(&round, wide, styles, colors) {
        // By far the most frequent kind.
        out.push(Part {
            color: colors[any],
            what: What::Areas(areas.into()),
        });
        return out;
    }

    let w = wide.map(|w| w as f32);
    // Where one side ends and the next begins on each corner, by how wide the
    // two are.
    let parts: [f32; 4] = std::array::from_fn(|n| {
        let (before, after) = (w[(n + 3) % 4], w[n]);
        if before + after > 0.0 {
            before / (before + after)
        } else {
            0.5
        }
    });
    // A band along one side, between two parts of its width.
    let band = |c: &mut Cover, i: usize, from: f32, to: f32| {
        let mut points = round.inside(w.map(|w| w * from)).side(i, &parts);
        let mut back = round.inside(w.map(|w| w * to)).side(i, &parts);
        back.reverse();
        points.append(&mut back);
        c.polygon(&points);
    };
    // Two sides of different colors each cover a part of the pixels along their
    // slant, and the parts add up to less than all. So the first of them goes a
    // little way on under the other, if that hides it.
    let hides = |i: usize| {
        let is_full = matches!(
            styles[i],
            LineStyle::Solid
                | LineStyle::Inset
                | LineStyle::Outset
                | LineStyle::Groove
                | LineStyle::Ridge
        );
        is_full && colors[i].0[3] == 255
    };
    let lap = |c: &mut Cover, n: usize, on: bool, from: f32, to: f32| {
        let past = |by: f32| {
            let edge = round.inside(w.map(|w| w * by));
            edge.past(n, parts[n], on, LAP)
        };
        let mut points = past(from);
        points.extend(past(to).into_iter().rev());
        c.polygon(&points);
    };
    let is_broken = matches!(styles[any], LineStyle::Dashed | LineStyle::Dotted);
    let same = |i: usize| (styles[i], colors[i], wide[i]) == (styles[any], colors[any], wide[any]);
    if is_broken && !square && (0..4).all(same) {
        // All the way around in one go, so that corners are like the rest.
        let mut way = round.inside(w.map(|w| w / 2.0)).around();
        way.push(way[0]);
        let mut c = Cover::new(within);
        let dots = styles[any] == LineStyle::Dotted;
        broken(&mut c, &way, w[any], dots, Ends::Meet);
        out.push(Part {
            color: colors[any],
            what: What::Cover(c),
        });
        return out;
    }
    // Sides of one color are painted together, so that nothing is seen where
    // they meet.
    while let Some(&first) = sides.first() {
        let tones = |i: usize| -> [Color; 2] {
            let (c, light) = (colors[i], i == 1 || i == 2);
            let [near, far] = shades(c);
            match styles[i] {
                LineStyle::Inset => [if light { far } else { near }; 2],
                LineStyle::Outset => [if light { near } else { far }; 2],
                LineStyle::Groove if light => [far, near],
                LineStyle::Groove => [near, far],
                LineStyle::Ridge if light => [near, far],
                LineStyle::Ridge => [far, near],
                _ => [c; 2],
            }
        };
        let own = tones(first);
        let (now, later): (Vec<usize>, Vec<usize>) = sides.iter().partition(|&&i| tones(i) == own);
        let band = |c: &mut Cover, i: usize, from: f32, to: f32| {
            band(c, i, from, to);
            let next = (i + 1) % 4;
            if later.contains(&next) && hides(next) {
                lap(c, next, true, from, to);
            }
            let before = (i + 3) % 4;
            if later.contains(&before) && hides(before) {
                lap(c, i, false, from, to);
            }
        };
        for half in 0..2 {
            let mut c = Cover::new(within);
            for &i in &now {
                let line = (w[i] / 3.0).round().max(1.0) / w[i];
                match styles[i] {
                    LineStyle::Groove | LineStyle::Ridge if w[i] > 1.0 => {
                        let middle = (w[i] / 2.0).round() / w[i];
                        let ends = [0.0, middle, 1.0];
                        // The same where the two halves meet on a bow.
                        let on = match half == 0 && !square && hides(i) {
                            true => LAP / w[i],
                            false => 0.0,
                        };
                        band(&mut c, i, ends[half], (ends[half + 1] + on).min(1.0));
                    }
                    _ if half == 1 => {}
                    LineStyle::Double if w[i] > 2.0 => {
                        band(&mut c, i, 0.0, line);
                        band(&mut c, i, 1.0 - line, 1.0);
                    }
                    LineStyle::Dashed | LineStyle::Dotted => {
                        // A straight side goes from one end of the box to the
                        // other, a bent one ends in the middle of its corners.
                        let mut by = w.map(|w| w / 2.0);
                        if square {
                            by = std::array::from_fn(|k| if k == i { by[k] } else { 0.0 });
                        }
                        let way = round.inside(by).side(i, &parts);
                        let dots = styles[i] == LineStyle::Dotted;
                        let ends = if square { Ends::Whole } else { Ends::Free };
                        broken(&mut c, &way, w[i], dots, ends);
                    }
                    _ => band(&mut c, i, 0.0, 1.0),
                }
            }
            out.push(Part {
                color: own[half],
                what: What::Cover(c),
            });
        }
        sides = later;
    }
    out
}

/// So many pixels of a side are under the next one.
const LAP: f32 = 1.5;

/// How a way of dashes begins and ends.
#[derive(Clone, Copy, PartialEq)]
pub enum Ends {
    /// With a dash at each end.
    Free,
    /// The same, and since the way is straight each begins on a whole pixel.
    Whole,
    /// Where it began.
    Meet,
}
/// More dashes than this around one box are not told apart.
const MANY: usize = 20_000;
/// Dashes or dots along a way, spread so that they fit.
pub fn broken(c: &mut Cover, way: &[[f32; 2]], width: f32, dots: bool, ends: Ends) {
    let far = |a: [f32; 2], b: [f32; 2]| (b[0] - a[0]).hypot(b[1] - a[1]);
    let long: f32 = way.windows(2).map(|p| far(p[0], p[1])).sum();
    let (on, off) = match (dots, width >= 3.0) {
        (true, _) => (width, width),
        (false, true) => (width * 2.0, width),
        (false, false) => (width * 3.0, width * 2.0),
    };
    if long <= on * 1.5 {
        return stroke(c, way, width);
    }
    // As many as fit best, and at least one at either end.
    let (count, step) = if ends == Ends::Meet {
        let count = (long / (on + off)).round().max(1.0);
        (count, long / count)
    } else {
        let count = ((long + off) / (on + off)).round().max(2.0);
        (count, (long - on) / (count - 1.0))
    };
    let place = |v: f32| if ends == Ends::Whole { v.round() } else { v };
    let mut numbers = 0..count as usize;
    if let [a, b] = way {
        // Of a straight line only what is seen, as it may be of any length.
        let s = c.area();
        let k = usize::from((b[1] - a[1]).abs() > (b[0] - a[0]).abs());
        let (low, high) = [(s.left, s.right), (s.top, s.bottom)][k];
        let near = |v: i32| (v as f32 - a[k]) * (b[k] - a[k]).signum() / step;
        let (from, to) = (near(low).min(near(high)), near(low).max(near(high)));
        numbers.start = (from - 2.0).clamp(0.0, count) as usize;
        numbers.end = (to + 3.0).clamp(0.0, count) as usize;
    }
    if numbers.len() > MANY {
        return stroke(c, way, width);
    }
    let mut walk = Walk::new(way);
    for n in numbers {
        let from = place(n as f32 * step);
        if dots && width > 2.0 {
            let ([x, y], _) = walk.to(from + width / 2.0);
            circle(c, x, y, width / 2.0);
        } else {
            let piece = walk.piece(from, (from + on).min(long));
            stroke(c, &piece, width);
        }
    }
}
fn circle(c: &mut Cover, x: f32, y: f32, r: f32) {
    let steps = ((r * 25.0).sqrt() * 4.0).ceil().max(8.0);
    let points: Vec<[f32; 2]> = (0..steps as usize)
        .map(|i| {
            let a = i as f32 / steps * std::f32::consts::TAU;
            [x + r * a.cos(), y + r * a.sin()]
        })
        .collect();
    c.polygon(&points);
}
/// A line as wide as this along a way.
fn stroke(c: &mut Cover, way: &[[f32; 2]], width: f32) {
    let mut one = Vec::new();
    let mut other = Vec::new();
    for (i, p) in way.iter().enumerate() {
        let a = way[i.saturating_sub(1)];
        let b = way[(i + 1).min(way.len() - 1)];
        let long = (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-6);
        let side = [
            (b[1] - a[1]) / long * width / 2.0,
            -(b[0] - a[0]) / long * width / 2.0,
        ];
        one.push([p[0] + side[0], p[1] + side[1]]);
        other.push([p[0] - side[0], p[1] - side[1]]);
    }
    other.reverse();
    one.append(&mut other);
    c.polygon(&one);
}
/// Goes along a way, only ever onwards.
struct Walk<'a> {
    way: &'a [[f32; 2]],
    at: usize,
    /// How far it is to the start of the piece that it is on.
    done: f32,
}
impl<'a> Walk<'a> {
    fn new(way: &'a [[f32; 2]]) -> Self {
        Walk {
            way,
            at: 0,
            done: 0.0,
        }
    }
    /// The point so far along the way, and the number of the one before it.
    fn to(&mut self, far: f32) -> ([f32; 2], usize) {
        loop {
            let (a, b) = (self.way[self.at], self.way[self.at + 1]);
            let long = (b[0] - a[0]).hypot(b[1] - a[1]);
            if far <= self.done + long || self.at + 2 >= self.way.len() {
                let t = ((far - self.done) / long.max(1e-6)).clamp(0.0, 1.0);
                let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                return (p, self.at);
            }
            self.done += long;
            self.at += 1;
        }
    }
    fn piece(&mut self, from: f32, to: f32) -> Vec<[f32; 2]> {
        let (a, i) = self.to(from);
        let (b, j) = self.to(to);
        let mut out = vec![a];
        out.extend_from_slice(&self.way[i + 1..=j]);
        out.push(b);
        out
    }
}
