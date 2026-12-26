//! What the two charts have in common: how big a star is drawn, how a planet
//! differs from one, the Moon at its phase, and how names keep out of each
//! other's way.

use crate::canvas::{Area, Canvas};
use crate::catalogue::{milky_way, Kind};
use crate::lettering::{Cut, Lettering, Size};
use crate::sky::Vector;

/// Strongest ink.
pub const FULL: u8 = 255;
/// Ink for things read after the first look.
pub const QUIET: u8 = 204;
/// Ink for the constellation figures.
pub const FIGURE: u8 = 136;
/// Ink for a rule between parts of a page.
pub const RULE: u8 = 102;
/// Ink the brightest cloud of the Milky Way gets.
const MILKY: f32 = 102.0;

/// The page's width that every measure in the drawings is written for.
pub const DRAWN_FOR: (f32, f32) = (1_072.0, 1_448.0);

/// Which parts of the page are spoken for, so a name can be put where it
/// covers least.
pub struct Room {
    cell: f32,
    columns: usize,
    rows: usize,
    taken: Vec<u16>,
}

/// A cell a name or a planet stands in. High enough that nothing written
/// later is ever put over it.
const SOLID: u16 = 100;

impl Room {
    pub fn new(width: usize, height: usize, scale: f32) -> Self {
        let cell = 6.0 * scale.max(0.2);
        let columns = (width as f32 / cell) as usize + 2;
        let rows = (height as f32 / cell) as usize + 2;
        Self {
            cell,
            columns,
            rows,
            taken: vec![0; columns * rows],
        }
    }

    fn cells(&self, area: Area) -> impl Iterator<Item = usize> {
        let slot = |value: f32, most: usize| ((value / self.cell).max(0.0) as usize).min(most - 1);
        let (left, right) = (
            slot(area.left, self.columns),
            slot(area.right, self.columns),
        );
        let (top, bottom) = (slot(area.top, self.rows), slot(area.bottom, self.rows));
        let columns = self.columns;
        (top..=bottom).flat_map(move |row| (left..=right).map(move |column| row * columns + column))
    }

    pub fn take(&mut self, area: Area, weight: u16) {
        for cell in self.cells(area) {
            self.taken[cell] = self.taken[cell].saturating_add(weight);
        }
    }

    pub fn fill(&mut self, area: Area) {
        self.take(area, SOLID);
    }

    /// How much would be covered by writing over an area.
    pub fn cost(&self, area: Area) -> f32 {
        self.cells(area)
            .map(|cell| f32::from(self.taken[cell]))
            .sum()
    }

    /// Notes a line, which a name may cross but would rather not.
    pub fn line(&mut self, from: (f32, f32), to: (f32, f32)) {
        let long = (to.0 - from.0).hypot(to.1 - from.1);
        let steps = (long / self.cell).ceil().max(1.0) as usize;
        for step in 0..=steps {
            let part = step as f32 / steps as f32;
            let (x, y) = (
                from.0 + (to.0 - from.0) * part,
                from.1 + (to.1 - from.1) * part,
            );
            if x < 0.0 || y < 0.0 {
                continue;
            }
            for cell in self.cells(Area::new(x, y, x, y)) {
                self.taken[cell] = self.taken[cell].max(1);
            }
        }
    }
}

/// A chart being drawn.
pub struct Chart<'a> {
    pub page: Canvas,
    pub room: Room,
    pub letters: &'a Lettering,
    /// The page's size over the size the measures are written for.
    pub scale: f32,
    pub dark: bool,
}

impl<'a> Chart<'a> {
    pub fn new(size: (usize, usize), letters: &'a Lettering, dark: bool) -> Self {
        let scale = scale_of(size);
        Self {
            page: Canvas::new(size.0, size.1),
            room: Room::new(size.0, size.1, scale),
            letters,
            scale,
            dark,
        }
    }

    pub fn star(&mut self, at: (f32, f32), radius: f32, bright: bool) {
        let scale = self.scale;
        // A little clear ground around a bright star is what keeps two close
        // ones apart, and lifts it off the Milky Way.
        if radius > 3.4 * scale {
            self.page.disc(at.0, at.1, radius + 2.0 * scale, 0);
        }
        self.page
            .disc(at.0, at.1, radius, if bright { FULL } else { 221 });
        // A name may cross a faint star and must not cross one of those that
        // make the figure.
        let weight = match (radius > 3.4 * scale, bright) {
            (true, _) => 8,
            (false, true) => 3,
            (false, false) => 2,
        };
        let around = Area::new(at.0, at.1, at.0, at.1).inside(-radius);
        self.room.take(around, weight);
    }

    /// A planet: a disc in a ring, so that it can never be taken for a star
    /// whatever its brightness.
    pub fn planet(&mut self, at: (f32, f32), name: &str, size: f32, inside: &dyn Fn(Area) -> bool) {
        let unit = self.scale * size;
        self.page.disc(at.0, at.1, 15.0 * unit, 0);
        self.page.disc(at.0, at.1, 7.0 * unit, FULL);
        self.page.ring(at.0, at.1, 11.5 * unit, 2.0 * unit, FULL);
        self.wanderer(at, name, 13.0 * unit, inside);
    }

    /// Keeps names off the places where the Sun, the Moon and the planets are
    /// about to be drawn. Two of them can stand side by side, and the name of
    /// the first would otherwise be written where the second goes. A little
    /// less than each mark is kept, so that its own name can stand close.
    pub fn expect(&mut self, places: impl IntoIterator<Item = (f32, f32)>) {
        for at in places {
            let around = Area::new(at.0, at.1, at.0, at.1).inside(-10.0 * self.scale);
            self.room.fill(around);
        }
    }

    pub fn sun(&mut self, at: (f32, f32), size: f32, inside: &dyn Fn(Area) -> bool) {
        let unit = self.scale * size;
        self.page.disc(at.0, at.1, 19.0 * unit, 0);
        self.page.ring(at.0, at.1, 14.0 * unit, 2.5 * unit, FULL);
        self.page.disc(at.0, at.1, 3.5 * unit, FULL);
        self.wanderer(at, "Sun", 16.0 * unit, inside);
    }

    /// `towards` is the way the Sun lies on the page, in radians.
    pub fn moon(
        &mut self,
        at: (f32, f32),
        lit: f32,
        towards: f32,
        size: f32,
        inside: &dyn Fn(Area) -> bool,
    ) {
        let radius = 20.0 * self.scale * size;
        self.page.disc(at.0, at.1, radius + 4.0 * self.scale, 0);
        self.moon_face(at, radius, lit, towards);
        self.wanderer(at, "Moon", radius, inside);
    }

    /// The Moon's disc with `lit` of it bright, the bright edge facing
    /// `towards`.
    pub fn moon_face(&mut self, at: (f32, f32), radius: f32, lit: f32, towards: f32) {
        let (sine, cosine) = towards.sin_cos();
        let dark = self.dark;
        // The edge between day and night on a ball is half an ellipse, whose
        // width follows from how much of the disc is lit.
        let shade = |x: f32, y: f32| {
            let (across, down) = ((x - at.0) / radius, (y - at.1) / radius);
            let along = across * cosine + down * sine;
            let beside = -across * sine + down * cosine;
            let edge = (1.0 - 2.0 * lit) * (1.0 - beside * beside).max(0.0).sqrt();
            ((along - edge) * radius + 0.5).clamp(0.0, 1.0)
        };
        let disc = |x: f32, y: f32| radius + 0.5 - (x - at.0).hypot(y - at.1);
        let area = Area::new(at.0, at.1, at.0, at.1).inside(-radius - 1.0);
        if dark {
            self.page.shade(area, 34, disc);
            self.page
                .shade(area, FULL, |x, y| disc(x, y).min(shade(x, y)));
        } else {
            // On white paper it is the night side that takes the ink, and a
            // ring has to say where the bright side ends.
            self.page
                .shade(area, 170, |x, y| disc(x, y).min(1.0 - shade(x, y)));
            self.page.ring(at.0, at.1, radius, 2.0 * self.scale, FULL);
        }
    }

    fn wanderer(&mut self, at: (f32, f32), name: &str, radius: f32, inside: &dyn Fn(Area) -> bool) {
        self.beside(
            name,
            at,
            radius,
            (Cut::Strong, Size::Small, FULL),
            f32::MAX,
            inside,
        );
        let around = Area::new(at.0, at.1, at.0, at.1).inside(-radius);
        self.room.fill(around);
    }

    /// Writes a name to one side of a mark: right, left, above or below,
    /// wherever it covers least. Leaves it out when every side would cover
    /// more than `most`.
    pub fn beside(
        &mut self,
        text: &str,
        at: (f32, f32),
        radius: f32,
        look: (Cut, Size, u8),
        most: f32,
        inside: &dyn Fn(Area) -> bool,
    ) -> bool {
        let wide = self.letters.width(text, look.0, look.1);
        let unit = self.scale;
        // Rough heights of the letters above and below their line.
        let tall = match look.0 {
            Cut::Strong => 22.0 * unit,
            _ => 19.0 * unit,
        };
        let deep = 6.0 * unit;
        let gap = radius + 6.0 * unit;
        let level = at.1 + tall * 0.42;
        let places = [
            (at.0 + gap, level),
            (at.0 - gap - wide, level),
            (at.0 - wide / 2.0, at.1 - gap - unit),
            (at.0 - wide / 2.0, at.1 + gap + tall - 2.0 * unit),
        ];
        let mut best: Option<(f32, (f32, f32), Area)> = None;
        for (order, (left, line)) in places.into_iter().enumerate() {
            let area = Area::new(left - 2.0, line - tall, left + wide + 2.0, line + deep);
            if !inside(area) {
                continue;
            }
            let cost = self.room.cost(area) + order as f32;
            if best.as_ref().is_none_or(|(least, ..)| cost < *least) {
                best = Some((cost, (left, line), area));
            }
        }
        let Some((cost, place, area)) = best else {
            return false;
        };
        if cost >= most {
            return false;
        }
        self.letters.name(&mut self.page, text, place, look);
        self.room.fill(area);
        true
    }

    /// A constellation's name in spaced capitals: near where the maps put it,
    /// or else just above or below its figure, which is the area given.
    ///
    /// A name far from its figure is a wrong name, so distance from the usual
    /// place costs more than crossing a line does.
    pub fn constellation_name(
        &mut self,
        name: &str,
        at: (f32, f32),
        figure: Option<Area>,
        look: (u8, f32),
        inside: &dyn Fn(Area) -> bool,
    ) {
        let unit = self.scale;
        let gap = 3.0 * unit;
        let text = name.to_uppercase();
        let (ink, most) = look;
        let look = (Cut::Regular, Size::Small, ink);
        let wide = self.letters.spaced_width(&text, gap, look.0, look.1);
        // The middle of the name, the line it stands on and what the place
        // costs before anything it would cover.
        let mut places: Vec<(f32, f32, f32)> = Vec::new();
        for down in [0.0, 12.0, -12.0, 24.0, -24.0, 36.0, -36.0, 48.0, -48.0_f32] {
            for across in [0.0, 30.0, -30.0_f32] {
                let away = (down.abs() + across.abs()) * 2.5;
                places.push((at.0 + across * unit, at.1 + (down + 8.0) * unit, away));
            }
        }
        if let Some(figure) = figure {
            let middle = (figure.left + figure.right) / 2.0;
            for line in [figure.top - 14.0 * unit, figure.bottom + 30.0 * unit] {
                for across in [0.0, 40.0, -40.0_f32] {
                    places.push((middle + across * unit, line, 40.0 + across.abs() / 2.0));
                }
            }
        }
        let mut best: Option<(f32, (f32, f32), Area)> = None;
        for (middle, line, away) in places {
            let left = middle - wide / 2.0;
            let area = Area::new(
                left - 3.0,
                line - 19.0 * unit,
                left + wide + 3.0,
                line + 4.0 * unit,
            );
            if !inside(area) {
                continue;
            }
            let cost = self.room.cost(area) * 1.5 + away;
            if best.as_ref().is_none_or(|(least, ..)| cost < *least) {
                best = Some((cost, (left, line), area));
            }
        }
        let Some((cost, place, area)) = best else {
            return;
        };
        if cost < most {
            self.letters
                .spaced_name(&mut self.page, &text, gap, place, look);
            self.room.fill(area);
        }
    }

    /// Joins two stars of a figure, stopping short of each.
    pub fn joined(&mut self, from: ((f32, f32), f32), to: ((f32, f32), f32), thick: f32, ink: u8) {
        let ((x0, y0), leave) = from;
        let ((x1, y1), arrive) = to;
        let long = (x1 - x0).hypot(y1 - y0);
        if long <= leave + arrive + 4.0 * self.scale {
            return;
        }
        let (run, rise) = ((x1 - x0) / long, (y1 - y0) / long);
        let start = (x0 + run * leave, y0 + rise * leave);
        let end = (x1 - run * arrive, y1 - rise * arrive);
        self.page.line(start, end, thick, ink);
        self.room.line(start, end);
    }

    /// Clusters are a ring of dots, globular clusters a crossed circle,
    /// nebulae a square and galaxies an oval, as printed atlases have them.
    pub fn object(&mut self, at: (f32, f32), kind: Kind) {
        let unit = self.scale;
        let (x, y) = at;
        self.page.disc(x, y, 11.0 * unit, 0);
        let around = |count: u8, wide: f32, tall: f32| -> Vec<(f32, f32)> {
            (0..=count)
                .map(|step| {
                    let turn = std::f32::consts::TAU * f32::from(step) / f32::from(count);
                    (x + wide * turn.cos(), y + tall * turn.sin())
                })
                .collect()
        };
        match kind {
            Kind::Cluster => {
                for (x, y) in around(8, 9.0 * unit, 9.0 * unit).into_iter().skip(1) {
                    self.page.disc(x, y, 1.8 * unit, 221);
                }
            }
            Kind::Globular => {
                let arm = 9.0 * unit;
                self.page.ring(x, y, arm, 2.0 * unit, 221);
                self.page.line((x - arm, y), (x + arm, y), 1.6 * unit, 221);
                self.page.line((x, y - arm), (x, y + arm), 1.6 * unit, 221);
            }
            Kind::Nebula => {
                let square = Area::new(x, y, x, y).inside(-8.0 * unit);
                self.page.frame(square, 2.0 * unit, 221);
            }
            Kind::Galaxy => {
                let oval = around(16, 12.0 * unit, 6.0 * unit);
                for pair in oval.windows(2) {
                    self.page.line(pair[0], pair[1], 2.0 * unit, 221);
                }
            }
        }
        self.room.take(Area::new(x, y, x, y).inside(-9.0 * unit), 3);
    }

    /// Shades the Milky Way in `area`. `under` answers which direction of the
    /// catalogue stands under a point of the page, or `None` where there is
    /// no sky.
    ///
    /// Working a direction out for every pixel would take seconds on the
    /// reader, and the cloud has no detail that fine, so it is worked out
    /// every eighth pixel and smoothed between.
    pub fn milky_way(&mut self, area: Area, under: &dyn Fn(f32, f32) -> Option<Vector>) {
        const STEP: usize = 8;
        // The panel has sixteen greys and the cloud fades through a few of
        // them. Without this scatter the steps show as contour lines.
        const SCATTER: [[f32; 4]; 4] = [
            [0.0, 8.0, 2.0, 10.0],
            [12.0, 4.0, 14.0, 6.0],
            [3.0, 11.0, 1.0, 9.0],
            [15.0, 7.0, 13.0, 5.0],
        ];
        let area = Area::new(
            area.left.max(0.0),
            area.top.max(0.0),
            area.right.min(self.page.width as f32),
            area.bottom.min(self.page.height as f32),
        );
        if area.width() < 1.0 || area.height() < 1.0 {
            return;
        }
        let (left, top) = (area.left as usize, area.top as usize);
        let (wide, tall) = (area.width() as usize, area.height() as usize);
        let columns = wide / STEP + 2;
        let rows = tall / STEP + 2;
        let mut sample = Vec::with_capacity(columns * rows);
        for row in 0..rows {
            for column in 0..columns {
                let (x, y) = (left + column * STEP, top + row * STEP);
                sample.push(under(x as f32, y as f32).map_or(-1.0, |place| {
                    let (ascension, declination) = crate::sky::ascension_declination(place);
                    milky_way(ascension, declination) * MILKY
                }));
            }
        }
        for y in 0..tall {
            let (row, down) = (y / STEP, (y % STEP) as f32 / STEP as f32);
            for x in 0..wide {
                let (column, across) = (x / STEP, (x % STEP) as f32 / STEP as f32);
                let corner = row * columns + column;
                let corners = [
                    sample[corner],
                    sample[corner + 1],
                    sample[corner + columns],
                    sample[corner + columns + 1],
                ];
                let mut value = (corners[0].max(0.0) * (1.0 - across)
                    + corners[1].max(0.0) * across)
                    * (1.0 - down)
                    + (corners[2].max(0.0) * (1.0 - across) + corners[3].max(0.0) * across) * down;
                // At the edge of the sky the shading must stop on the line,
                // not fade towards it.
                if corners.iter().any(|corner| *corner < 0.0) {
                    if under((left + x) as f32, (top + y) as f32).is_none() {
                        continue;
                    }
                    value = corners.iter().fold(value, |most, corner| most.max(*corner));
                }
                let scatter = SCATTER[(top + y) % 4][(left + x) % 4] / 16.0;
                let ink = ((value / 17.0 + scatter).floor() * 17.0) as u8;
                let pixel = &mut self.page.ink[(top + y) * self.page.width + left + x];
                *pixel = (*pixel).max(ink);
            }
        }
    }

    /// A mark that steps something on or back. Large, because it is tapped
    /// in the dark.
    pub fn chevron(&mut self, x: f32, y: f32, forward: bool) {
        let half = 17.0 * self.scale;
        let lean = if forward { half / 2.0 } else { -half / 2.0 };
        let thick = 4.0 * self.scale;
        self.page
            .line((x - lean, y - half), (x + lean, y), thick, FULL);
        self.page
            .line((x + lean, y), (x - lean, y + half), thick, FULL);
    }
}

/// A page's size over the size the drawings are written for.
pub fn scale_of(size: (usize, usize)) -> f32 {
    (size.0 as f32 / DRAWN_FOR.0).min(size.1 as f32 / DRAWN_FOR.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_goes_to_the_side_that_is_free() {
        let letters = Lettering::new(1.0);
        let mut chart = Chart::new((400, 200), &letters, true);
        // The right of the mark is taken, so the name goes to the left.
        chart.room.fill(Area::new(210.0, 60.0, 390.0, 140.0));
        let look = (Cut::Italic, Size::Small, FULL);
        assert!(chart.beside("Vega", (200.0, 100.0), 6.0, look, 60.0, &|_| true));
        let left = |x: usize| (0..200).any(|y| chart.page.ink[y * 400 + x] > 200);
        assert!((100..190).any(left));
        assert!(!(212..390).any(left));
    }

    #[test]
    fn a_name_with_no_room_is_left_out() {
        let letters = Lettering::new(1.0);
        let mut chart = Chart::new((400, 200), &letters, true);
        chart.room.fill(Area::new(0.0, 0.0, 399.0, 199.0));
        let look = (Cut::Italic, Size::Small, FULL);
        assert!(!chart.beside("Vega", (200.0, 100.0), 6.0, look, 60.0, &|_| true));
        assert!(chart.page.ink.iter().all(|ink| *ink == 0));
    }

    #[test]
    fn the_moon_is_lit_on_the_side_the_sun_is() {
        let letters = Lettering::new(1.0);
        let face = |lit: f32, towards: f32| {
            let mut chart = Chart::new((100, 100), &letters, true);
            chart.moon_face((50.0, 50.0), 30.0, lit, towards);
            chart.page.ink
        };
        let quarter = face(0.5, 0.0);
        assert!(quarter[50 * 100 + 70] > 240 && quarter[50 * 100 + 30] < 60);
        let turned = face(0.5, std::f32::consts::PI);
        assert!(turned[50 * 100 + 30] > 240 && turned[50 * 100 + 70] < 60);
        let bright = |page: Vec<u8>| page.iter().filter(|ink| **ink > 200).count();
        let (thin, full) = (bright(face(0.1, 0.0)), bright(face(1.0, 0.0)));
        // The lit area follows the lit share.
        assert!((thin as f32 / full as f32 - 0.1).abs() < 0.03);
    }

    #[test]
    fn the_milky_way_stops_where_the_sky_does() {
        let letters = Lettering::new(1.0);
        let mut chart = Chart::new((200, 200), &letters, true);
        let bright = crate::sky::direction(270.0, -29.0);
        chart.milky_way(Area::new(0.0, 0.0, 200.0, 200.0), &|x, _| {
            (x < 101.0).then_some(bright)
        });
        for y in 0..200 {
            assert!(chart.page.ink[y * 200..y * 200 + 100]
                .iter()
                .all(|ink| *ink > 0));
            assert!(chart.page.ink[y * 200 + 102..(y + 1) * 200]
                .iter()
                .all(|ink| *ink == 0));
        }
    }
}
