//! The whole sky at once: a circle with the horizon for its rim and the point
//! overhead at its middle, as on a paper star wheel.

use crate::canvas::Area;
use crate::catalogue::Catalogue;
use crate::lettering::{Cut, Hold, Lettering, Size};
use crate::marks::{scale_of, Chart, FIGURE, FULL, RULE};
use crate::settings::Shown;
use crate::sky::{moon_lit, towards_the_sun, Body, Observer, Vector};

/// Where the parts of the page are, for drawing them and for knowing which
/// one was tapped.
#[derive(Clone, Copy, Debug)]
pub struct Dome {
    pub middle: (f32, f32),
    pub radius: f32,
    /// The bearing at the foot, in degrees.
    pub facing: u16,
}

impl Dome {
    pub fn new(size: (usize, usize), facing: u16) -> Self {
        let scale = scale_of(size);
        let (width, height) = (size.0 as f32, size.1 as f32);
        // The compass letters stand outside the rim, the place and the hour
        // above it and the controls below. The margin holds the widest
        // letter, the W, in the largest type between the ticks and the edge.
        let (margin, top, foot) = (70.0 * scale, 76.0 * scale, 280.0 * scale);
        let radius = (width / 2.0 - margin).min((height - top - foot) / 2.0 - margin);
        Self {
            middle: (width / 2.0, top + margin + radius),
            radius,
            facing,
        }
    }

    /// Where a direction falls on the page. Below the horizon it falls
    /// outside the rim.
    ///
    /// The projection is the stereographic one star wheels and astrolabes
    /// use: it keeps every constellation the right shape, and only its size
    /// grows towards the rim.
    pub fn project(&self, over: Vector) -> (f32, f32) {
        let far = f64::from(self.radius) / (1.0 + over[2]).max(0.02);
        let (sine, cosine) = f64::from(self.facing).to_radians().sin_cos();
        (
            self.middle.0 + (far * (over[0] * cosine - over[1] * sine)) as f32,
            self.middle.1 + (far * (over[1] * cosine + over[0] * sine)) as f32,
        )
    }

    /// The direction drawn at a point of the page, or `None` off the sky.
    pub fn over(&self, x: f32, y: f32) -> Option<Vector> {
        let across = f64::from((x - self.middle.0) / self.radius);
        let down = f64::from((y - self.middle.1) / self.radius);
        let square = across * across + down * down;
        if square >= 1.0 {
            return None;
        }
        let (sine, cosine) = f64::from(self.facing).to_radians().sin_cos();
        let shrink = 2.0 / (1.0 + square);
        let (across, down) = (across * shrink, down * shrink);
        Some([
            across * cosine + down * sine,
            -across * sine + down * cosine,
            (1.0 - square) / (1.0 + square),
        ])
    }

    /// Whether a whole area is on the sky, a little inside the rim.
    fn covers(&self, area: Area) -> bool {
        let rim = self.radius * 0.99;
        [area.left, area.right].into_iter().all(|x| {
            [area.top, area.bottom]
                .into_iter()
                .all(|y| (x - self.middle.0).hypot(y - self.middle.1) < rim)
        })
    }

    /// The middle of the letter for a compass point, eighths of a turn from
    /// north through east.
    fn compass(&self, eighth: u16, scale: f32) -> (f32, f32) {
        let angle = (f32::from(eighth * 45) - f32::from(self.facing)).to_radians();
        let far = self.radius + 41.0 * scale;
        (
            self.middle.0 + far * angle.sin(),
            self.middle.1 + far * angle.cos(),
        )
    }
}

/// The names under the compass letters' taps, clockwise as the sky has them.
pub const COMPASS: [(&str, &str); 8] = [
    ("face-n", "N"),
    ("face-ne", "NE"),
    ("face-e", "E"),
    ("face-se", "SE"),
    ("face-s", "S"),
    ("face-sw", "SW"),
    ("face-w", "W"),
    ("face-nw", "NW"),
];

/// Everything on the page that answers a tap, with the area it answers in.
///
/// The sky itself is not here: a tap on it is asked where it fell.
pub fn controls(size: (usize, usize), facing: u16) -> Vec<(&'static str, Area)> {
    let scale = scale_of(size);
    let (width, height) = (size.0 as f32, size.1 as f32);
    let dome = Dome::new(size, facing);
    let half = 44.0 * scale;
    let mut found: Vec<_> = COMPASS
        .iter()
        .zip(0_u16..)
        .map(|((name, _), eighth)| {
            let (x, y) = dome.compass(eighth, scale);
            (*name, Area::new(x - half, y - half, x + half, y + half))
        })
        .collect();
    let row = Rows::new(size);
    let (left, right) = (48.0 * scale, width - 48.0 * scale);
    let button = 112.0 * scale;
    let step = |low: f32, high: f32| {
        [
            Area::new(low, row.steps.top, low + button, row.steps.bottom),
            Area::new(low + button, row.steps.top, high - button, row.steps.bottom),
            Area::new(high - button, row.steps.top, high, row.steps.bottom),
        ]
    };
    let hours = step(0.0, 434.0 * scale);
    let days = step(482.0 * scale - left, width);
    found.extend([
        ("hour-back", hours[0]),
        ("set-time", hours[1]),
        ("hour-on", hours[2]),
        ("day-back", days[0]),
        ("set-date", days[1]),
        ("day-on", days[2]),
    ]);
    let quarter = (right - left) / 4.0;
    for (place, name) in ["now", "tonight", "place", "options"]
        .into_iter()
        .enumerate()
    {
        let from = left + quarter * place as f32;
        found.push((name, Area::new(from, row.words.top, from + quarter, height)));
    }
    found
}

/// The two rows of controls under the circle.
struct Rows {
    steps: Area,
    words: Area,
}

impl Rows {
    fn new(size: (usize, usize)) -> Self {
        let scale = scale_of(size);
        let (width, height) = (size.0 as f32, size.1 as f32);
        let top = height - 266.0 * scale;
        Self {
            steps: Area::new(0.0, top, width, top + 116.0 * scale),
            words: Area::new(0.0, top + 122.0 * scale, width, height),
        }
    }
}

/// The words around the circle.
pub struct Captions<'a> {
    pub place: &'a str,
    /// What the Sun is doing: "Dark until 05:23".
    pub light: &'a str,
    pub time: &'a str,
    pub date: &'a str,
}

pub fn radius_of(magnitude: f32) -> f32 {
    if magnitude > 0.0 {
        (6.9 - 1.12 * magnitude).max(1.15)
    } else {
        (6.9 - 1.3 * magnitude).min(9.5)
    }
}

pub fn draw(
    size: (usize, usize),
    letters: &Lettering,
    sky: &Catalogue,
    observer: &Observer,
    dome: Dome,
    shown: Shown,
    captions: &Captions,
) -> Vec<u8> {
    let mut chart = Chart::new(size, letters, shown.dark);
    let scale = chart.scale;
    let ((cx, cy), radius) = (dome.middle, dome.radius);
    if shown.milky_way {
        let around = Area::new(cx - radius, cy - radius, cx + radius, cy + radius);
        chart.milky_way(around, &|x, y| {
            dome.over(x, y).map(|over| observer.catalogue(over))
        });
    }
    let placed: Vec<Placed> = sky
        .stars
        .iter()
        .map(|star| {
            let over = observer.star(star.place);
            Placed {
                at: dome.project(over),
                up: over[2] > 0.0,
                radius: radius_of(star.magnitude) * scale,
            }
        })
        .collect();
    if shown.figures {
        for run in sky.constellations.iter().flat_map(|entry| &entry.runs) {
            for pair in run.windows(2) {
                join(&mut chart, &dome, &placed[pair[0]], &placed[pair[1]]);
            }
        }
    }
    for (star, placed) in sky.stars.iter().zip(&placed) {
        if star.magnitude > shown.faintest.magnitude() {
            break;
        }
        if placed.up {
            chart.star(placed.at, placed.radius, star.magnitude < 4.0);
        }
    }
    wanderers(&mut chart, observer, &dome);
    names(&mut chart, sky, observer, &dome, &placed, shown);
    rim(&mut chart, &dome);
    words(&mut chart, captions);
    chart.page.finish(shown.dark)
}

/// A star on the page.
struct Placed {
    at: (f32, f32),
    up: bool,
    radius: f32,
}

/// Joins two stars, cutting the line at the rim when one of them has set.
fn join(chart: &mut Chart, dome: &Dome, a: &Placed, b: &Placed) {
    let gap = 4.0 * chart.scale;
    let (from, to) = match (a.up, b.up) {
        (true, true) => {
            chart.joined(
                (a.at, a.radius + gap),
                (b.at, b.radius + gap),
                1.7 * chart.scale,
                FIGURE,
            );
            return;
        }
        (true, false) => (a, b),
        (false, true) => (b, a),
        (false, false) => return,
    };
    let part = |share: f32| {
        (
            from.at.0 + (to.at.0 - from.at.0) * share,
            from.at.1 + (to.at.1 - from.at.1) * share,
        )
    };
    let (mut inside, mut outside) = (0.0, 1.0);
    for _ in 0..12 {
        let middle = (inside + outside) / 2.0;
        let (x, y) = part(middle);
        if (x - dome.middle.0).hypot(y - dome.middle.1) < dome.radius {
            inside = middle;
        } else {
            outside = middle;
        }
    }
    chart.joined(
        (from.at, from.radius + gap),
        (part(inside), 0.0),
        1.7 * chart.scale,
        FIGURE,
    );
}

fn wanderers(chart: &mut Chart, observer: &Observer, dome: &Dome) {
    let inside = |area: Area| dome.covers(area);
    let place = |body: Body| {
        let over = observer.body(body);
        (over[2] > 0.0).then(|| dome.project(over))
    };
    let all = [Body::Sun, Body::Moon].into_iter().chain(Body::PLANETS);
    chart.expect(all.filter_map(place));
    if let Some(at) = place(Body::Sun) {
        chart.sun(at, 1.0, &inside);
    }
    // The faintest first, so that where two stand together the brighter one
    // is the one drawn whole.
    for planet in Body::PLANETS.into_iter().rev() {
        if let Some(at) = place(planet) {
            chart.planet(at, planet.name(), 1.0, &inside);
        }
    }
    if let Some(at) = place(Body::Moon) {
        let (moon, near) = towards_the_sun(observer);
        let (from, to) = (dome.project(moon), dome.project(near));
        let lit = moon_lit(observer.julian_day) as f32;
        chart.moon(at, lit, (to.1 - from.1).atan2(to.0 - from.0), 1.0, &inside);
    }
}

fn names(
    chart: &mut Chart,
    sky: &Catalogue,
    observer: &Observer,
    dome: &Dome,
    placed: &[Placed],
    shown: Shown,
) {
    let inside = |area: Area| dome.covers(area);
    if shown.star_names {
        for name in &sky.names {
            let star = &placed[name.star];
            if sky.stars[name.star].magnitude > 1.6 {
                break;
            }
            if star.up && !name.proper.is_empty() {
                let look = (Cut::Italic, Size::Small, 221);
                chart.beside(name.proper, star.at, star.radius, look, 90.0, &inside);
            }
        }
    }
    if shown.names {
        // The best known figures claim their room first.
        for rank in 1..=2 {
            for entry in sky.constellations.iter().filter(|entry| entry.rank == rank) {
                let over = observer.star(entry.label);
                if over[2] > 0.05 {
                    let most = if rank == 1 { 300.0 } else { 90.0 };
                    let at = dome.project(over);
                    let figure = extent(entry.runs.iter().flatten().map(|star| &placed[*star]));
                    chart.constellation_name(entry.name, at, figure, (187, most), &inside);
                }
            }
        }
    }
}

/// The part of the page a figure covers, leaving out the stars that have set.
fn extent<'a>(stars: impl Iterator<Item = &'a Placed>) -> Option<Area> {
    stars
        .filter(|star| star.up)
        .map(|star| Area::new(star.at.0, star.at.1, star.at.0, star.at.1))
        .reduce(|all, star| {
            Area::new(
                all.left.min(star.left),
                all.top.min(star.top),
                all.right.max(star.right),
                all.bottom.max(star.bottom),
            )
        })
}

/// The horizon, its degrees and its compass letters.
fn rim(chart: &mut Chart, dome: &Dome) {
    let scale = chart.scale;
    let (cx, cy) = dome.middle;
    chart.page.ring(cx, cy, dome.radius, 2.5 * scale, 221);
    for tick in 0..72_u16 {
        let (long, ink) = match tick {
            tick if tick % 9 == 0 => (14.0, 221),
            tick if tick % 3 == 0 => (10.0, 221),
            _ => (6.0, FIGURE),
        };
        let angle = (f32::from(tick * 5) - f32::from(dome.facing)).to_radians();
        let (sine, cosine) = angle.sin_cos();
        let end = dome.radius + long * scale;
        chart.page.line(
            (cx + dome.radius * sine, cy + dome.radius * cosine),
            (cx + end * sine, cy + end * cosine),
            2.0 * scale,
            ink,
        );
    }
    for ((_, letter), eighth) in COMPASS.iter().zip(0_u16..) {
        let (x, y) = dome.compass(eighth, scale);
        let (look, drop) = if letter.len() == 1 {
            ((Cut::Strong, Size::Normal, FULL), 12.0)
        } else {
            ((Cut::Regular, Size::Small, 187), 8.0)
        };
        chart.letters.write(
            &mut chart.page,
            letter,
            (x, y + drop * scale),
            look,
            Hold::Middle,
        );
    }
}

fn words(chart: &mut Chart, captions: &Captions) {
    let scale = chart.scale;
    let width = chart.page.width as f32;
    let (left, right) = (48.0 * scale, width - 48.0 * scale);
    let plain = (Cut::Regular, Size::Normal, 221);
    let letters = chart.letters;
    let light = letters.width(captions.light, plain.0, plain.1);
    let room = right - left - light - 40.0 * scale;
    let place = letters.fitted(captions.place, plain.0, plain.1, room);
    let line = 58.0 * scale;
    letters.write(&mut chart.page, &place, (left, line), plain, Hold::Left);
    letters.write(
        &mut chart.page,
        captions.light,
        (right, line),
        plain,
        Hold::Right,
    );
    let rows = Rows::new((chart.page.width, chart.page.height));
    let level = (rows.steps.top + rows.steps.bottom) / 2.0;
    let strong = (Cut::Strong, Size::Normal, FULL);
    for (from, to, text) in [
        (left, 430.0 * scale, captions.time),
        (482.0 * scale, right, captions.date),
    ] {
        chart.chevron(from + 34.0 * scale, level, false);
        chart.chevron(to - 34.0 * scale, level, true);
        let middle = ((from + to) / 2.0, level + 13.0 * scale);
        letters.write(&mut chart.page, text, middle, strong, Hold::Middle);
    }
    let rule = rows.steps.bottom + 3.0 * scale;
    chart
        .page
        .line((left, rule), (right, rule), 2.0 * scale, RULE);
    let level = (rows.words.top + rows.words.bottom) / 2.0 + 10.0 * scale;
    let quarter = (right - left) / 4.0;
    let look = (Cut::Regular, Size::Normal, FULL);
    let words = ["Now", "Tonight", "Place", "Options"];
    for (place, word) in words.into_iter().enumerate() {
        // The first and last stand on the margins, so the row lines up with
        // the rule above it.
        let (x, hold) = match place {
            0 => (left, Hold::Left),
            3 => (right, Hold::Right),
            _ => (left + quarter * (place as f32 + 0.5), Hold::Middle),
        };
        letters.write(&mut chart.page, word, (x, level), look, hold);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLARA: (usize, usize) = (1072, 1448);
    const NIA: (usize, usize) = (758, 1024);

    #[test]
    fn a_point_of_the_page_and_the_direction_over_it_agree() {
        for facing in [0, 90, 135, 180] {
            let dome = Dome::new(CLARA, facing);
            for (x, y) in [(536.0, 400.0), (300.0, 700.0), (800.0, 610.0)] {
                let over = dome.over(x, y).expect("on the sky");
                let back = dome.project(over);
                assert!((back.0 - x).abs() < 0.1 && (back.1 - y).abs() < 0.1);
                assert!((crate::sky::length(over) - 1.0).abs() < 1e-9);
            }
            assert!(dome.over(5.0, 5.0).is_none());
        }
    }

    #[test]
    fn every_compass_letter_stays_between_the_ticks_and_the_edge_in_the_largest_type() {
        for size in [CLARA, NIA] {
            let scale = scale_of(size);
            let letters = Lettering::new(scale * 1.2);
            for facing in [0, 90, 180, 270] {
                let dome = Dome::new(size, facing);
                for ((_, letter), eighth) in COMPASS.iter().zip(0_u16..).step_by(2) {
                    let (x, _) = dome.compass(eighth, scale);
                    let half = letters.width(letter, Cut::Strong, Size::Normal) / 2.0;
                    assert!(
                        x - half >= 0.0 && x + half <= size.0 as f32,
                        "{letter} runs off a page {} wide",
                        size.0
                    );
                    let out = (x - dome.middle.0).abs();
                    // The letters at the sides are the ones beside a tick.
                    if out > dome.radius {
                        assert!(out - half >= dome.radius + 14.0 * scale - 1.0, "{letter}");
                    }
                }
            }
        }
    }

    #[test]
    fn facing_south_puts_east_on_the_left_as_the_sky_does() {
        // Held overhead, a chart of the sky has east and west the other way
        // round from a map of the ground.
        let dome = Dome::new(CLARA, 180);
        let east = dome.project([1.0, 0.0, 0.0]);
        let south = dome.project([0.0, -1.0, 0.0]);
        assert!(east.0 < dome.middle.0 - 400.0);
        assert!(south.1 > dome.middle.1 + 400.0);
        let north = Dome::new(CLARA, 0).project([1.0, 0.0, 0.0]);
        assert!(north.0 > dome.middle.0 + 400.0);
    }

    #[test]
    fn every_control_is_on_the_page_clear_of_the_others_and_big_enough() {
        for (size, inch) in [(CLARA, 300.0), (NIA, 212.0), ((1404, 1872), 227.0)] {
            let all = controls(size, 180);
            let feet = &all[COMPASS.len()..];
            for (name, area) in feet {
                assert!(
                    area.left >= 0.0 && area.right <= size.0 as f32 + 0.5,
                    "{name}"
                );
                assert!(area.bottom <= size.1 as f32 + 0.5, "{name}");
                let millimetres = |pixels: f32| pixels / inch * 25.4;
                assert!(millimetres(area.width()) >= 9.0, "{name} is narrow");
                assert!(millimetres(area.height()) >= 9.0, "{name} is low");
            }
            for (index, (name, area)) in feet.iter().enumerate() {
                for (other, beside) in &feet[index + 1..] {
                    let apart = area.right <= beside.left + 0.5
                        || beside.right <= area.left + 0.5
                        || area.bottom <= beside.top + 0.5
                        || beside.bottom <= area.top + 0.5;
                    assert!(apart, "{name} is under {other}");
                }
            }
        }
    }

    #[test]
    fn the_whole_sky_draws_at_every_size_and_both_ways_round() {
        let sky = Catalogue::load();
        let observer = Observer::new(2_461_400.146, 12.97, 77.59);
        for size in [CLARA, NIA] {
            let letters = Lettering::new(scale_of(size));
            for dark in [true, false] {
                let shown = Shown {
                    dark,
                    ..Shown::default()
                };
                let page = draw(
                    size,
                    &letters,
                    &sky,
                    &observer,
                    Dome::new(size, 180),
                    shown,
                    &Captions {
                        place: "Bengaluru",
                        light: "Dark until 05:23",
                        time: "21:00",
                        date: "25 Dec 2026",
                    },
                );
                assert_eq!(page.len(), size.0 * size.1);
                let ground = if dark { 0 } else { 255 };
                let bare: usize = page.iter().map(|grey| usize::from(*grey == ground)).sum();
                // Mostly sky, with something on it.
                assert!(bare * 10 > page.len() * 7 && bare * 100 < page.len() * 97);
            }
        }
    }
}
