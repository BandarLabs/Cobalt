//! A page of ink the charts are drawn on.
//!
//! Every mark is given as an amount of ink, 0 for the bare ground and 255 for
//! the strongest mark, and the ground is chosen only when the page is
//! finished. That is what lets one drawing be printed white on black for use
//! under the sky and black on white for a table.

/// An area of the page, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Area {
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn holds(&self, x: f32, y: f32) -> bool {
        x > self.left && x < self.right && y > self.top && y < self.bottom
    }

    /// The same area brought in by `by` on every side.
    pub fn inside(&self, by: f32) -> Self {
        Self::new(
            self.left + by,
            self.top + by,
            self.right - by,
            self.bottom - by,
        )
    }

    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    pub fn height(&self) -> f32 {
        self.bottom - self.top
    }
}

pub struct Canvas {
    pub width: usize,
    pub height: usize,
    pub ink: Vec<u8>,
    /// Lines are cut at this area's edges. Nothing else reaches past it.
    pub clip: Area,
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            ink: vec![0; width * height],
            clip: Area::new(0.0, 0.0, width as f32, height as f32),
        }
    }

    pub fn whole(&self) -> Area {
        Area::new(0.0, 0.0, self.width as f32, self.height as f32)
    }

    /// Lays `ink` over what is there, as thickly as `cover` says.
    fn lay(&mut self, x: usize, y: usize, ink: u8, cover: f32) {
        if cover <= 0.0 {
            return;
        }
        if let Some(pixel) = self.ink.get_mut(y * self.width + x) {
            let cover = cover.min(1.0);
            *pixel = (f32::from(*pixel) * (1.0 - cover) + f32::from(ink) * cover).round() as u8;
        }
    }

    /// The whole pixels an area touches, cut to the page.
    fn span(&self, area: Area) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let cut = |low: f32, high: f32, most: usize| {
            let low = low.floor().clamp(0.0, most as f32) as usize;
            let high = (high.ceil() + 1.0).clamp(0.0, most as f32) as usize;
            low..high.max(low)
        };
        (
            cut(area.left, area.right, self.width),
            cut(area.top, area.bottom, self.height),
        )
    }

    /// Lays ink wherever `cover` answers more than nothing within `area`.
    pub fn shade(&mut self, area: Area, ink: u8, cover: impl Fn(f32, f32) -> f32) {
        let (across, down) = self.span(area);
        for y in down {
            for x in across.clone() {
                self.lay(x, y, ink, cover(x as f32, y as f32));
            }
        }
    }

    pub fn disc(&mut self, x: f32, y: f32, radius: f32, ink: u8) {
        let area = Area::new(x, y, x, y).inside(-radius - 1.0);
        self.shade(area, ink, |across, down| {
            radius + 0.5 - (across - x).hypot(down - y)
        });
    }

    pub fn ring(&mut self, x: f32, y: f32, radius: f32, thick: f32, ink: u8) {
        let area = Area::new(x, y, x, y).inside(-radius - thick);
        self.shade(area, ink, |across, down| {
            thick / 2.0 + 0.5 - ((across - x).hypot(down - y) - radius).abs()
        });
    }

    pub fn line(&mut self, from: (f32, f32), to: (f32, f32), thick: f32, ink: u8) {
        let clip = self.clip;
        let area = Area::new(
            (from.0.min(to.0) - thick).max(clip.left),
            (from.1.min(to.1) - thick).max(clip.top),
            (from.0.max(to.0) + thick).min(clip.right - 1.0),
            (from.1.max(to.1) + thick).min(clip.bottom - 1.0),
        );
        if area.left >= area.right || area.top >= area.bottom {
            return;
        }
        let (run, rise) = (to.0 - from.0, to.1 - from.1);
        let square = (run * run + rise * rise).max(1e-6);
        let half = thick / 2.0 + 0.5;
        let (across, down) = self.span(area);
        for y in down {
            let near = |x: usize| {
                let (dx, dy) = (x as f32 - from.0, y as f32 - from.1);
                let along = ((dx * run + dy * rise) / square).clamp(0.0, 1.0);
                half - (dx - along * run).hypot(dy - along * rise)
            };
            for x in row_reach(from, to, half, y as f32, across.clone()) {
                self.lay(x, y, ink, near(x));
            }
        }
    }

    /// The four sides of an area.
    pub fn frame(&mut self, area: Area, thick: f32, ink: u8) {
        let corners = [
            (area.left, area.top),
            (area.right, area.top),
            (area.right, area.bottom),
            (area.left, area.bottom),
        ];
        for (from, to) in corners.iter().zip(corners.iter().cycle().skip(1)) {
            self.line(*from, *to, thick, ink);
        }
    }

    /// Finishes the page in the panel's sixteen greys.
    ///
    /// The panel would round for itself, but it rounds after the runtime has
    /// stored the picture, and a picture already in steps of seventeen is one
    /// a test can compare.
    pub fn finish(mut self, dark: bool) -> Vec<u8> {
        for pixel in &mut self.ink {
            let step = (u16::from(*pixel) + 8) / 17 * 17;
            let step = u8::try_from(step).unwrap_or(u8::MAX);
            *pixel = if dark { step } else { u8::MAX - step };
        }
        self.ink
    }
}

/// The pixels of one row a line could touch.
///
/// Only a few pixels of any row are near a line. Measuring the whole box
/// around a long slanted one would cost a hundred times as many.
fn row_reach(
    from: (f32, f32),
    to: (f32, f32),
    half: f32,
    y: f32,
    across: std::ops::Range<usize>,
) -> std::ops::Range<usize> {
    let rise = to.1 - from.1;
    if rise.abs() < 1.0 {
        return across;
    }
    let slope = (to.0 - from.0) / rise;
    let middle = from.0 + (y - from.1) * slope;
    // How far along the row the band around the line reaches.
    let reach = half * (1.0 + slope * slope).sqrt() + 1.0;
    let low = (middle - reach).max(across.start as f32) as usize;
    let high = (middle + reach + 1.0).clamp(0.0, across.end as f32) as usize;
    low..high.max(low)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_drawing_prints_both_ways_round() {
        let mut page = Canvas::new(40, 40);
        page.disc(20.0, 20.0, 6.0, 255);
        let mut other = Canvas::new(40, 40);
        other.disc(20.0, 20.0, 6.0, 255);
        let (dark, light) = (page.finish(true), other.finish(false));
        assert_eq!((dark[0], light[0]), (0, 255));
        assert_eq!((dark[20 * 40 + 20], light[20 * 40 + 20]), (255, 0));
        assert!(dark.iter().zip(&light).all(|(a, b)| a + b == 255));
        assert!(dark.iter().all(|grey| grey % 17 == 0));
    }

    #[test]
    fn a_line_stops_at_the_edge_of_the_area_it_is_kept_to() {
        let mut page = Canvas::new(60, 60);
        page.clip = Area::new(20.0, 20.0, 40.0, 40.0);
        page.line((0.0, 5.0), (60.0, 55.0), 3.0, 255);
        for y in 0..60 {
            for x in 0..60 {
                let inside = (20..40).contains(&x) && (20..40).contains(&y);
                assert!(inside || page.ink[y * 60 + x] == 0, "ink at {x}, {y}");
            }
        }
        assert!(page.ink.iter().any(|ink| *ink > 200));
    }

    #[test]
    fn a_line_is_whole_at_every_slant() {
        for turn in 0..36 {
            let (rise, run) = (f32::from(turn as u8) * 10.0).to_radians().sin_cos();
            let mut page = Canvas::new(100, 100);
            page.line(
                (50.0 - run * 30.0, 50.0 - rise * 30.0),
                (50.0 + run * 30.0, 50.0 + rise * 30.0),
                3.0,
                255,
            );
            for step in -28..=28 {
                let along = step as f32;
                let (x, y) = (50.0 + run * along, 50.0 + rise * along);
                let ink = page.ink[y.round() as usize * 100 + x.round() as usize];
                assert!(ink > 200, "a gap at {x}, {y} when turned {turn}0 degrees");
            }
        }
    }

    #[test]
    fn marks_off_the_page_are_left_out_quietly() {
        let mut page = Canvas::new(30, 30);
        page.disc(-50.0, 10.0, 5.0, 255);
        page.ring(500.0, 10.0, 5.0, 2.0, 255);
        page.line((-900.0, -900.0), (-20.0, -30.0), 2.0, 255);
        assert!(page.ink.iter().all(|ink| *ink == 0));
        page.disc(0.0, 0.0, 5.0, 255);
        assert_eq!(page.ink[0], 255);
    }
}
