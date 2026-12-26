//! One constellation close up, turned the way it stands in the sky.

use crate::canvas::Area;
use crate::catalogue::{Catalogue, Constellation};
use crate::lettering::{Cut, Hold, Lettering, Size};
use crate::marks::{scale_of, Chart, FULL, QUIET, RULE};
use crate::settings::Shown;
use crate::sky::{
    bearing, compass_word, cross, dot, moon_lit, towards_the_sun, unit, Body, Observer, Vector,
};

/// The widest and narrowest views, as degrees from the middle to the nearer
/// edges. A narrower one would leave a small constellation alone on the page
/// with nothing around it to find it by.
const HALF_WIDTH: (f64, f64) = (11.0, 80.0);

/// The window on the sky and the way it is looked through.
struct View {
    area: Area,
    middle: (f32, f32),
    /// Pixels to a unit of the projection.
    stretch: f64,
    centre: Vector,
    right: Vector,
    up: Vector,
    /// The middle of the figure has risen, so anything under the horizon is
    /// left out and the ground is drawn.
    risen: bool,
    half_width: f64,
}

impl View {
    fn new(
        size: (usize, usize),
        sky: &Catalogue,
        observer: &Observer,
        entry: &Constellation,
    ) -> Self {
        let scale = scale_of(size);
        let (width, height) = (size.0 as f32, size.1 as f32);
        let area = Area::new(
            48.0 * scale,
            150.0 * scale,
            width - 48.0 * scale,
            height - 150.0 * scale,
        );
        let stars: Vec<Vector> = entry
            .runs
            .iter()
            .flatten()
            .map(|star| observer.star(sky.stars[*star].place))
            .collect();
        let mut centre = [0.0; 3];
        for star in &stars {
            for (sum, part) in centre.iter_mut().zip(star) {
                *sum += part;
            }
        }
        let centre = unit(centre);
        let reach = stars
            .iter()
            .map(|star| dot(*star, centre).clamp(-1.0, 1.0).acos().to_degrees())
            .fold(0.0, f64::max);
        let half_width = (reach * 1.18).clamp(HALF_WIDTH.0, HALF_WIDTH.1);
        // Up on the page is towards the point overhead, which is how a person
        // looking at the constellation holds their head.
        let above = [
            -centre[2] * centre[0],
            -centre[2] * centre[1],
            1.0 - centre[2] * centre[2],
        ];
        let up = if crate::sky::length(above) < 1e-6 {
            [0.0, 1.0, 0.0]
        } else {
            unit(above)
        };
        let narrow = f64::from(area.width().min(area.height()));
        Self {
            area,
            middle: (
                (area.left + area.right) / 2.0,
                (area.top + area.bottom) / 2.0,
            ),
            stretch: narrow / 2.0 / (2.0 * (half_width / 2.0).to_radians().tan()),
            centre,
            right: cross(centre, up),
            up,
            risen: centre[2] > 0.0,
            half_width,
        }
    }

    /// Where a direction falls on the page, or `None` when it is behind.
    fn project(&self, over: Vector) -> Option<(f32, f32)> {
        let ahead = dot(over, self.centre);
        if ahead < -0.5 {
            return None;
        }
        let far = self.stretch * 2.0 / (1.0 + ahead);
        Some((
            self.middle.0 + (far * dot(over, self.right)) as f32,
            self.middle.1 - (far * dot(over, self.up)) as f32,
        ))
    }

    /// The direction under a point of the page, unless the ground is there.
    fn over(&self, x: f32, y: f32) -> Option<Vector> {
        let across = f64::from(x - self.middle.0) / self.stretch / 2.0;
        let rise = f64::from(self.middle.1 - y) / self.stretch / 2.0;
        let square = across * across + rise * rise;
        let ahead = (1.0 - square) / (1.0 + square);
        let shrink = 2.0 / (1.0 + square);
        let mut over = [0.0; 3];
        for (axis, value) in over.iter_mut().enumerate() {
            *value = self.centre[axis] * ahead
                + shrink * (across * self.right[axis] + rise * self.up[axis]);
        }
        (!self.risen || over[2] > 0.0).then_some(over)
    }

    /// Where a direction falls, when it is in the window and above the
    /// ground, at least `margin` from the edges.
    fn seen(&self, over: Vector, margin: f32) -> Option<(f32, f32)> {
        if self.risen && over[2] <= 0.0 {
            return None;
        }
        let at = self.project(over)?;
        self.area.inside(margin).holds(at.0, at.1).then_some(at)
    }

    fn covers(&self, area: Area) -> bool {
        let room = self.area.inside(4.0);
        area.left > room.left
            && area.right < room.right
            && area.top > room.top
            && area.bottom < room.bottom
    }

    /// The faintest magnitude worth drawing at this scale: as many stars as
    /// the page holds without becoming a grey wash.
    fn faintest(&self) -> f32 {
        if self.half_width < 16.0 {
            6.5
        } else if self.half_width < 26.0 {
            6.0
        } else {
            5.5
        }
    }
}

pub fn controls(size: (usize, usize)) -> Vec<(&'static str, Area)> {
    let scale = scale_of(size);
    let (width, height) = (size.0 as f32, size.1 as f32);
    let top = height - 140.0 * scale;
    let button = 112.0 * scale;
    let from = width - 478.0 * scale;
    vec![
        ("whole-sky", Area::new(0.0, top, 400.0 * scale, height)),
        ("hour-back", Area::new(from, top, from + button, height)),
        ("hour-on", Area::new(width - button, top, width, height)),
    ]
}

fn radius_of(magnitude: f32) -> f32 {
    if magnitude > 0.0 {
        (8.6 - 1.18 * magnitude).max(1.3)
    } else {
        (8.6 - 1.3 * magnitude).min(11.0)
    }
}

pub fn draw(
    size: (usize, usize),
    letters: &Lettering,
    sky: &Catalogue,
    observer: &Observer,
    chosen: usize,
    shown: Shown,
    time: &str,
) -> Vec<u8> {
    let mut chart = Chart::new(size, letters, shown.dark);
    let Some(entry) = sky.constellations.get(chosen) else {
        return chart.page.finish(shown.dark);
    };
    let view = View::new(size, sky, observer, entry);
    if shown.milky_way {
        chart.milky_way(view.area, &|x, y| {
            view.over(x, y).map(|over| observer.catalogue(over))
        });
    }
    chart.page.clip = view.area;
    stars(&mut chart, sky, observer, &view, chosen, shown);
    wanderers(&mut chart, observer, &view);
    objects_and_names(&mut chart, sky, observer, &view, entry);
    if shown.names {
        for other in sky
            .constellations
            .iter()
            .filter(|other| !std::ptr::eq(*other, entry))
        {
            if let Some(at) = view.seen(observer.star(other.label), 20.0 * chart.scale) {
                chart.constellation_name(other.name, at, None, (153, 40.0), &|area| {
                    view.covers(area)
                });
            }
        }
    }
    if view.risen {
        horizon(&mut chart, &view);
    }
    chart.page.clip = chart.page.whole();
    chart.page.frame(view.area, 2.5 * chart.scale, 221);
    words(&mut chart, entry, &view, time);
    chart.page.finish(shown.dark)
}

fn stars(
    chart: &mut Chart,
    sky: &Catalogue,
    observer: &Observer,
    view: &View,
    chosen: usize,
    shown: Shown,
) {
    let scale = chart.scale;
    if shown.figures {
        for (index, entry) in sky.constellations.iter().enumerate() {
            let (thick, ink) = if index == chosen {
                (2.4 * scale, 170)
            } else {
                (1.6 * scale, RULE)
            };
            for run in &entry.runs {
                let ends: Vec<_> = run
                    .iter()
                    .map(|star| {
                        let star = &sky.stars[*star];
                        let over = observer.star(star.place);
                        let up = over[2] > 0.0 || !view.risen;
                        let gap = (radius_of(star.magnitude) + 5.0) * scale;
                        view.project(over).filter(|_| up).map(|at| (at, gap))
                    })
                    .collect();
                for pair in ends.windows(2) {
                    if let (Some(from), Some(to)) = (pair[0], pair[1]) {
                        if crosses(view.area, from.0, to.0) {
                            chart.joined(from, to, thick, ink);
                        }
                    }
                }
            }
        }
    }
    for star in &sky.stars {
        if star.magnitude > view.faintest() {
            break;
        }
        if let Some(at) = view.seen(observer.star(star.place), 0.0) {
            chart.star(at, radius_of(star.magnitude) * scale, star.magnitude < 4.5);
        }
    }
}

/// Whether a line between two points could touch an area.
fn crosses(area: Area, from: (f32, f32), to: (f32, f32)) -> bool {
    from.0.max(to.0) > area.left
        && from.0.min(to.0) < area.right
        && from.1.max(to.1) > area.top
        && from.1.min(to.1) < area.bottom
}

fn wanderers(chart: &mut Chart, observer: &Observer, view: &View) {
    let inside = |area: Area| view.covers(area);
    let margin = 24.0 * chart.scale;
    let all = [Body::Sun, Body::Moon].into_iter().chain(Body::PLANETS);
    chart.expect(all.filter_map(|body| view.seen(observer.body(body), margin)));
    if let Some(at) = view.seen(observer.body(Body::Sun), margin) {
        chart.sun(at, 1.3, &inside);
    }
    for planet in Body::PLANETS.into_iter().rev() {
        if let Some(at) = view.seen(observer.body(planet), margin) {
            chart.planet(at, planet.name(), 1.2, &inside);
        }
    }
    if let Some(at) = view.seen(observer.body(Body::Moon), margin) {
        let (moon, near) = towards_the_sun(observer);
        let ends = view.project(moon).zip(view.project(near));
        let towards = ends.map_or(0.0, |(from, to)| (to.1 - from.1).atan2(to.0 - from.0));
        let lit = moon_lit(observer.julian_day) as f32;
        chart.moon(at, lit, towards, 1.3, &inside);
    }
}

fn objects_and_names(
    chart: &mut Chart,
    sky: &Catalogue,
    observer: &Observer,
    view: &View,
    entry: &Constellation,
) {
    let scale = chart.scale;
    let inside = |area: Area| view.covers(area);
    for name in &sky.names {
        let star = &sky.stars[name.star];
        let own = name.constellation == entry.id;
        let faintest = if own { 3.6 } else { 2.6 };
        if name.proper.is_empty() || star.magnitude > faintest {
            continue;
        }
        if let Some(at) = view.seen(observer.star(star.place), 8.0 * scale) {
            let look = (Cut::Italic, Size::Small, 238);
            let radius = radius_of(star.magnitude) * scale;
            chart.beside(name.proper, at, radius, look, 40.0, &inside);
        }
    }
    for object in &sky.objects {
        if let Some(at) = view.seen(observer.star(object.place), 14.0 * scale) {
            chart.object(at, object.kind);
            if !object.name.is_empty() {
                let look = (Cut::Regular, Size::Small, 221);
                chart.beside(object.name, at, 13.0 * scale, look, 60.0, &inside);
            }
        }
    }
    // Bayer's letters last: a letter is the first thing to do without where
    // the page is crowded.
    for name in &sky.names {
        let star = &sky.stars[name.star];
        if name.letter.is_empty() || name.constellation != entry.id || star.magnitude > 5.0 {
            continue;
        }
        if let Some(at) = view.seen(observer.star(star.place), 8.0 * scale) {
            let look = (Cut::Greek, Size::Small, 187);
            let radius = (radius_of(star.magnitude) - 1.5) * scale;
            chart.beside(name.letter, at, radius, look, 12.0, &inside);
        }
    }
}

fn horizon(chart: &mut Chart, view: &View) {
    let scale = chart.scale;
    let ground = |bearing: f32| {
        let (sine, cosine) = f64::from(bearing).to_radians().sin_cos();
        view.project([sine, cosine, 0.0])
    };
    for step in 0..180_u16 {
        let from = f32::from(step * 2);
        if let (Some(a), Some(b)) = (ground(from), ground(from + 2.0)) {
            if crosses(view.area, a, b) {
                chart.page.line(a, b, 3.0 * scale, 221);
            }
        }
    }
    let letters = chart.letters;
    for (step, letter) in (0..8_u8).zip(["N", "NE", "E", "SE", "S", "SW", "W", "NW"]) {
        let Some((x, y)) = ground(f32::from(step) * 45.0) else {
            continue;
        };
        let room = view.area.inside(30.0 * scale);
        if x > room.left && x < room.right && y > view.area.top && y < room.bottom - 12.0 * scale {
            let look = (Cut::Strong, Size::Small, FULL);
            letters.write(
                &mut chart.page,
                letter,
                (x, y + 32.0 * scale),
                look,
                Hold::Middle,
            );
        }
    }
}

fn words(chart: &mut Chart, entry: &Constellation, view: &View, time: &str) {
    let scale = chart.scale;
    let letters = chart.letters;
    let width = chart.page.width as f32;
    let (left, right) = (48.0 * scale, width - 48.0 * scale);
    let plain = (Cut::Regular, Size::Normal, QUIET);
    letters.write(
        &mut chart.page,
        entry.name,
        (left, 78.0 * scale),
        (Cut::Strong, Size::Large, FULL),
        Hold::Left,
    );
    letters.write(
        &mut chart.page,
        entry.meaning,
        (left, 124.0 * scale),
        plain,
        Hold::Left,
    );
    letters.write(
        &mut chart.page,
        &standing(view.centre),
        (right, 124.0 * scale),
        plain,
        Hold::Right,
    );
    let level = chart.page.height as f32 - 70.0 * scale;
    letters.write(
        &mut chart.page,
        "Whole sky",
        (left, level + 10.0 * scale),
        (Cut::Regular, Size::Normal, FULL),
        Hold::Left,
    );
    let from = right - 382.0 * scale;
    chart.chevron(from + 34.0 * scale, level, false);
    chart.chevron(right - 34.0 * scale, level, true);
    letters.write(
        &mut chart.page,
        time,
        ((from + right) / 2.0, level + 13.0 * scale),
        (Cut::Strong, Size::Normal, FULL),
        Hold::Middle,
    );
}

/// Where to look for it: "53° up in the east".
pub fn standing(over: Vector) -> String {
    let height = over[2].clamp(-1.0, 1.0).asin().to_degrees();
    if height <= 0.0 {
        return "Below the horizon".to_owned();
    }
    if height >= 80.0 {
        return "Overhead".to_owned();
    }
    format!(
        "{height:.0}\u{b0} up in the {}",
        compass_word(bearing(over))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLARA: (usize, usize) = (1072, 1448);

    fn evening() -> Observer {
        Observer::new(2_461_400.146, 12.97, 77.59)
    }

    #[test]
    fn a_point_of_the_window_and_the_direction_under_it_agree() {
        let sky = Catalogue::load();
        let observer = evening();
        let orion = &sky.constellations[sky.named("Orion").unwrap()];
        let view = View::new(CLARA, &sky, &observer, orion);
        for (x, y) in [(536.0, 700.0), (120.0, 220.0), (900.0, 1_100.0)] {
            let over = view.over(x, y).expect("above the ground");
            let back = view.project(over).expect("in front");
            assert!((back.0 - x).abs() < 0.1 && (back.1 - y).abs() < 0.1);
        }
    }

    #[test]
    fn every_figure_fits_its_window() {
        let sky = Catalogue::load();
        let observer = evening();
        for entry in &sky.constellations {
            let view = View::new(CLARA, &sky, &observer, entry);
            for star in entry.runs.iter().flatten() {
                let at = view
                    .project(observer.star(sky.stars[*star].place))
                    .expect("in front");
                assert!(
                    view.area.inside(-2.0).holds(at.0, at.1),
                    "{} runs off its page at {at:?}",
                    entry.name
                );
            }
        }
    }

    #[test]
    fn every_constellation_draws_risen_or_not() {
        let sky = Catalogue::load();
        let observer = evening();
        let letters = Lettering::new(1.0);
        for name in ["Orion", "Crux", "Hydra", "Ursa Minor", "Serpens Cauda"] {
            let index = sky.named(name).unwrap_or_else(|| panic!("no {name}"));
            let page = draw(
                CLARA,
                &letters,
                &sky,
                &observer,
                index,
                Shown::default(),
                "21:00",
            );
            assert_eq!(page.len(), CLARA.0 * CLARA.1);
            // Nothing of the sky may spill into the margins beside it.
            for y in 160..1_290 {
                let row = &page[y * CLARA.0..(y + 1) * CLARA.0];
                assert!(row[..44].iter().chain(&row[1_028..]).all(|grey| *grey == 0));
            }
        }
    }

    #[test]
    fn the_words_say_where_to_look() {
        assert_eq!(standing([0.6, 0.0, 0.8]), "53\u{b0} up in the east");
        assert_eq!(standing([0.0, 0.0, 1.0]), "Overhead");
        assert_eq!(standing([0.0, 1.0, -0.1]), "Below the horizon");
    }
}
