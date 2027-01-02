//! Local sky calculations. NOAA's fractional-year approximation is accurate
//! to a few minutes for an unobstructed horizon. Coordinates east positive.
//! <https://gml.noaa.gov/grad/solcalc/solareqns.PDF>
#![allow(
    clippy::cast_precision_loss,
    clippy::many_single_char_names,
    reason = "Conventional x, y, t coordinates. An arcminute is smaller than a pixel."
)]
use super::desk::{Page, Place, INK, PAPER, RUST, TEAL};
use super::scene::{day_number, day_of, SleepMoment};
use crate::TimeFormat;
use std::f64::consts::TAU;

pub(super) fn sun(at: SleepMoment, place: &Place) -> (i32, i32) {
    let year = day_of(at.day_number()).year;
    let first = day_number(year, 1, 1);
    let a = TAU * (at.day_number() - first) as f64 / (day_number(year + 1, 1, 1) - first) as f64;
    let eq = 229.18
        * (0.000_075 + 0.001_868 * a.cos()
            - 0.032_077 * a.sin()
            - 0.014_615 * (2. * a).cos()
            - 0.040_849 * (2. * a).sin());
    let dec = 0.006_918 - 0.399_912 * a.cos() + 0.070_257 * a.sin() - 0.006_758 * (2. * a).cos()
        + 0.000_907 * (2. * a).sin()
        - 0.002_697 * (3. * a).cos()
        + 0.001_48 * (3. * a).sin();
    let lat = place.latitude.to_radians();
    let arc = ((90.833_f64.to_radians().cos() - lat.sin() * dec.sin()) / (lat.cos() * dec.cos()))
        .clamp(-1., 1.)
        .acos()
        .to_degrees()
        * 4.;
    let noon = 720. - place.longitude * 4. - eq + f64::from(at.offset_minutes);
    ((noon - arc).round() as i32, (noon + arc).round() as i32)
}

pub(super) fn clock(minutes: i32, format: TimeFormat) -> String {
    let t = minutes.rem_euclid(1440);
    format.time(
        u8::try_from(t / 60).unwrap_or(0),
        u8::try_from(t % 60).unwrap_or(0),
    )
}

pub(super) fn daylight(p: &mut Page<'_>, at: SleepMoment, date: &str, place: Option<&Place>) {
    p.pair(date, place.map_or("", |city| &city.name), 93, INK);
    let (rise, set) = place.map_or((360, 1080), |v| sun(at, v));
    let span = set - rise;
    let (h, m) = at.clock();
    let minute = i32::from(h) * 60 + i32::from(m);
    let pos = (f64::from(minute - rise) / f64::from(span.max(1))).clamp(0., 1.);
    let title = match (place, span) {
        (None, _) => "Daylight".into(),
        (_, 0) => "Polar night".into(),
        (_, 1440) => "Midnight sun".into(),
        _ => clock(set, at.time_format),
    };
    p.center(&title, 334, 151, INK);
    if span > 0 && span < 1440 {
        p.center("Sunset", 426, 46, TEAL);
    }
    let point = |t: f64| {
        (
            (65. + 870. * t) as i32,
            (939. - 1510. * t * (1. - t)) as i32,
        )
    };
    for i in 0..=74 {
        let (x, y) = point(f64::from(i) / 74.);
        p.dot(x, y, 3, TEAL);
    }
    let (x, y) = point(if place.is_none() { 0.71 } else { pos });
    if span > 0 {
        p.dot(x, y, 81, PAPER);
        p.dot(x, y, 75, RUST);
    }
    hills(p);
    if place.is_some() && span > 0 && span < 1440 {
        p.pair(
            &format!("Sunrise  {}", clock(rise, at.time_format)),
            &format!("{}h {:02}m daylight", span / 60, span % 60),
            1285,
            PAPER,
        );
    }
}

// Successive ridgelines become darker and more detailed towards the
// foreground. The stable grain keeps the horizon still as the sun moves.
fn hills(p: &mut Page<'_>) {
    let mut seed = 23_u32;
    let mut grain = |n: i32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((seed >> 16) as i32) % n
    };
    for (layer, (base, amp, phase, tone)) in [
        (806., 72., 0.9, [221, 204, 170]),
        (895., 100., 4.2, [153, 187, 170]),
        (964., 74., 5.2, [85, 136, 136]),
        (1060., 85., 2.0, [51, 85, 102]),
        (1156., 65., 4.7, INK),
    ]
    .into_iter()
    .enumerate()
    {
        for x in 0..1000 {
            let t = f64::from(x) / 1000.;
            let y = (base
                + amp * (t * 5. + phase).sin()
                + 22. * (t * 14. + phase).cos()
                + 10. * (t * 31. + phase).sin()
                + 5. * (t * 69. + phase).cos()
                + 2. * (t * 135. + phase).sin()) as i32
                + grain(4);
            p.rect(x, y, 1, 1350 - y, tone);
            if layer >= 2 && grain(7) == 0 {
                let height = match layer {
                    2 => 9 + grain(16),
                    3 => 15 + grain(34),
                    _ => 25 + grain(88),
                };
                p.rect(x, y - height, 2, height + 5, tone);
                for row in 2..height {
                    let branch = (row + (row * 6 % height) / 2) / 6;
                    let half = grain(branch.max(1)) + branch / 2;
                    p.rect(x - half, y - height + row, 2 * half + 1, 1, tone);
                }
            }
        }
    }
}

// Bright naked-eye stars (right ascension in hours, declination in degrees,
// visual magnitude). A sparse chart leaves room for the constellation lines.
const STARS: &[(f64, f64, f64)] = &[
    (5.92, 7.41, 0.5),
    (5.42, 6.35, 1.6),
    (5.53, -0.30, 2.2),
    (5.60, -1.20, 1.7),
    (5.68, -1.94, 1.7),
    (5.24, -8.20, 0.1),
    (5.80, -9.67, 2.1),
    (6.75, -16.72, -1.46),
    (7.65, 5.22, 0.4),
    (4.60, 16.51, 0.9),
    (5.28, 46., 0.1),
    (7.76, 28., 1.2),
    (7.58, 31.89, 1.6),
    (11.06, 61.75, 1.8),
    (11.03, 56.38, 2.4),
    (11.90, 53.69, 2.4),
    (12.26, 57.03, 3.3),
    (12.90, 55.96, 1.8),
    (13.40, 54.92, 2.2),
    (13.79, 49.3, 1.9),
    (18.62, 38.78, 0.),
    (20.69, 45.28, 1.3),
    (19.85, 8.87, 0.8),
    (14.26, 19.18, -0.1),
    (13.42, -11.16, 1.),
    (16.49, -26.43, 1.1),
    (0.15, 59.15, 2.3),
    (0.68, 56.54, 2.2),
    (0.95, 60.72, 2.4),
    (1.43, 60.24, 2.7),
    (1.91, 63.67, 3.4),
    (12.44, -63.1, 0.8),
    (12.80, -59.69, 1.3),
    (12.52, -57.1, 1.6),
    (12.25, -58.75, 2.8),
    (14.66, -60.83, -0.3),
    (14.06, -60.37, 0.6),
    (6.40, -52.70, -0.7),
    (1.63, -57.24, 0.5),
    (22.96, -29.62, 1.2),
    (10.14, 11.97, 1.4),
    (2.53, 89.26, 2.0),
    (0.14, 29.1, 2.1),
    (23.06, 28.08, 2.4),
    (23.08, 15.2, 2.5),
    (0.22, 15.18, 2.8),
    (2.12, 23.46, 2.),
    (3.41, 49.86, 1.8),
    (3.79, 24.1, 2.9),
];
fn project(ra: f64, dec: f64, days: f64, place: &Place) -> Option<(i32, i32)> {
    // Orthographic projection of the hemisphere above the local horizon.
    let ha = (280.460_618_37 + 360.985_647_366_29 * days + place.longitude - 15. * ra).to_radians();
    let lat = place.latitude.to_radians();
    let d = dec.to_radians();
    let up = lat.sin() * d.sin() + lat.cos() * d.cos() * ha.cos();
    let west = d.cos() * ha.sin();
    let north = lat.cos() * d.sin() - lat.sin() * d.cos() * ha.cos();
    (up >= 0.).then(|| (500 + (west * 401.) as i32, 663 - (north * 401.) as i32))
}

// Low-precision orbital elements after Paul Schlyter.
// https://stjarnhimlen.se/comp/ppcomp.html
// Epoch 2000 Jan 0 UT, angles in degrees. This is a finder chart.
fn orbit(node: f64, tilt: f64, peri: f64, axis: f64, e: f64, mean: f64) -> [f64; 3] {
    let m = mean.to_radians();
    let mut anomaly = m;
    for _ in 0..5 {
        anomaly -= (anomaly - e * anomaly.sin() - m) / (1. - e * anomaly.cos());
    }
    let x = axis * (anomaly.cos() - e);
    let y = axis * (1. - e * e).sqrt() * anomaly.sin();
    let r = x.hypot(y);
    let (s, c) = (y.atan2(x) + peri.to_radians()).sin_cos();
    let (sn, cn) = node.to_radians().sin_cos();
    let (si, ci) = tilt.to_radians().sin_cos();
    [
        r * (cn * c - sn * s * ci),
        r * (sn * c + cn * s * ci),
        r * s * si,
    ]
}

fn equatorial([x, y, z]: [f64; 3]) -> (f64, f64) {
    let (s, c) = 23.439_f64.to_radians().sin_cos();
    let (y, z) = (y * c - z * s, y * s + z * c);
    (
        y.atan2(x).to_degrees() / 15.,
        z.atan2(x.hypot(y)).to_degrees(),
    )
}

fn planets(p: &mut Page<'_>, days: f64, place: &Place) {
    let t = days + 1.5;
    let sun = orbit(
        0.,
        0.,
        282.9404 + 0.000_047_093_5 * t,
        1.,
        0.016_709,
        356.047 + 0.985_600_258_5 * t,
    );
    let mut names = Vec::new();
    for (name, body) in [
        (
            "Venus",
            orbit(
                76.68 + 0.000_024_66 * t,
                3.3946,
                54.89 + 0.000_013_84 * t,
                0.72333,
                0.00677,
                48.005 + 1.602_130_224 * t,
            ),
        ),
        (
            "Mars",
            orbit(
                49.56 + 0.000_021_11 * t,
                1.8497,
                286.5 + 0.000_029_3 * t,
                1.52369,
                0.0934,
                18.6021 + 0.524_020_777 * t,
            ),
        ),
        (
            "Jupiter",
            orbit(
                100.45 + 0.000_027_68 * t,
                1.303,
                273.877 + 0.000_016_45 * t,
                5.20256,
                0.0485,
                19.895 + 0.083_085_3 * t,
            ),
        ),
        (
            "Saturn",
            orbit(
                113.66 + 0.000_023_898 * t,
                2.489,
                339.394 + 0.000_029_77 * t,
                9.55475,
                0.05555,
                316.967 + 0.033_444_228 * t,
            ),
        ),
    ] {
        let (ra, dec) = equatorial(std::array::from_fn(|i| body[i] + sun[i]));
        if let Some((x, y)) = project(ra, dec, days, place) {
            p.dot(x, y, 17, PAPER);
            p.dot(x, y, 11, INK);
            p.dot(x, y, 7, [255, 153, 85]);
            names.push(name);
        }
    }
    if !names.is_empty() {
        p.label(
            &format!("Planets    {}", names.join("   ·   ")),
            1230,
            21,
            PAPER,
        );
    }
}

// Look for a rising crossing, allowing for parallax, radius and refraction.
// A high-latitude day, or even an ordinary long lunar day, may have none.
fn moonrise(midnight: f64, place: &Place) -> Option<i32> {
    let above = |minute: i32| {
        let days = midnight + f64::from(minute) / 1440.;
        let t = days + 1.5;
        let node = 125.1228 - 0.052_953_808_3 * t;
        let peri = 318.0634 + 0.164_357_322_3 * t;
        let mean = 115.3654 + 13.064_992_950_9 * t;
        let [x, y, z] = orbit(node, 5.1454, peri, 60.2666, 0.0549, mean);
        let elongation = mean + peri + node - (278.9874 + 0.985_647_352 * t);
        let correction = -1.274 * (mean - 2. * elongation).to_radians().sin()
            + 0.658 * (2. * elongation).to_radians().sin()
            - 0.186 * (356.047 + 0.985_600_258_5 * t).to_radians().sin();
        let (s, c) = correction.to_radians().sin_cos();
        let (ra, dec) = equatorial([x * c - y * s, y * c + x * s, z]);
        let ha =
            (280.460_618_37 + 360.985_647_366_29 * days + place.longitude - 15. * ra).to_radians();
        let lat = place.latitude.to_radians();
        let d = dec.to_radians();
        lat.sin() * d.sin() + lat.cos() * d.cos() * ha.cos() >= 0.125_f64.to_radians().sin()
    };
    let mut up = above(-5);
    for minute in (0..1440).step_by(5) {
        let next = above(minute);
        if next && !up {
            return Some(minute);
        }
        up = next;
    }
    None
}

pub(super) fn stars(p: &mut Page<'_>, at: SleepMoment, date: &str, place: Option<&Place>) {
    let gold = [255, 204, 102];
    p.pair(date, &at.time_format.time(21, 0), 82, PAPER);
    p.center("Tonight’s sky", 177, 53, PAPER);
    p.dot(500, 663, 411, [136, 170, 187]);
    p.dot(500, 663, 408, INK);
    p.dot(500, 663, 287, [68, 102, 119]);
    p.dot(500, 663, 285, INK);
    p.rect(97, 663, 806, 2, [68, 102, 119]);
    p.rect(500, 260, 2, 807, [68, 102, 119]);
    // Each long tick marks 15° in azimuth. East is on the left
    // when holding the chart above your head, facing north.
    for tick in 0..120 {
        let angle = TAU * f64::from(tick) / 120.;
        let (sin, cos) = angle.sin_cos();
        let mark = |r: f64| {
            (
                500 + (r * sin).round() as i32,
                663 - (r * cos).round() as i32,
            )
        };
        let long = tick % 5 == 0;
        p.line(
            mark(416.),
            mark(if long { 432. } else { 421. }),
            if long { gold } else { [136, 170, 187] },
        );
    }
    for (key, x, y) in [
        ("N", 500, 219),
        ("E", 45, 675),
        ("W", 955, 675),
        ("S", 500, 1137),
    ] {
        p.type_at(key, (x - 30, 60), y, 22, crate::Face::Text, gold);
    }
    let unix = at.instant(at.day_number(), 21);
    let days = unix as f64 / 86400. - 10957.5;
    if let Some(place) = place {
        let coords: Vec<_> = STARS
            .iter()
            .map(|&(ra, dec, _)| project(ra, dec, days, place))
            .collect();
        for pair in [
            &[0, 1, 2, 3, 4, 0][..],
            &[2, 5, 6, 4],
            &[13, 14, 15, 16, 13],
            &[16, 17, 18, 19],
            &[26, 27, 28, 29, 30],
            &[31, 33],
            &[32, 34],
            &[42, 43, 44, 45, 42],
            &[11, 12],
        ] {
            for edge in pair.windows(2) {
                if let (Some(a), Some(b)) = (coords[edge[0]], coords[edge[1]]) {
                    p.line(a, b, [102, 170, 204]);
                }
            }
        }
        for (i, point) in coords.iter().enumerate() {
            if let Some((x, y)) = *point {
                let r = (11. - STARS[i].2 * 2.).round() as i32;
                p.dot(x, y, r, if r >= 11 { gold } else { PAPER });
            }
        }
        planets(p, days, place);
        p.center(&place.name, 1189, 27, PAPER);
    } else {
        p.center("Choose a location", 634, 69, PAPER);
        p.label("kobo wallpaper location", 746, 28, gold);
    }
    let rise = place
        .and_then(|city| moonrise(days - 21. / 24., city))
        .map_or_else(String::new, |minutes| {
            format!("     Moonrise ≈ {}", clock(minutes, at.time_format))
        });
    let lit = super::moon::lit_at(unix);
    p.label(
        &format!(
            "{} moon, {:.0}% lit{rise}",
            if lit.waxing { "Waxing" } else { "Waning" },
            100. * lit.fraction
        ),
        1302,
        23,
        gold,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn winter_at_the_poles_and_an_indian_sunset() {
        let at = SleepMoment {
            unix: 1_797_400_800,
            offset_minutes: 330,
            time_format: crate::TimeFormat::Hours24,
        };
        let (rise, set) = sun(at, &Place::parse("12.97,77.59,Bengaluru").unwrap());
        assert!((385..405).contains(&rise) && (1065..1090).contains(&set));
        for (lat, minutes) in [(89, 0), (-89, 1440)] {
            let (r, s) = sun(at, &Place::parse(&format!("{lat},0,Pole")).unwrap());
            assert_eq!(s - r, minutes);
        }
    }
}
