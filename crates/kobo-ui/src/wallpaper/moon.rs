//! Where the moon is in its month, worked out from the clock alone.
//!
//! A sleeping reader has no network and may have had none for weeks, so
//! nothing here is looked up. The moon's phase is the same wherever on Earth
//! it is seen from, which is what lets a reader that knows only the time say
//! something true about the sky.
//!
//! Two questions are answered, each by the standard series for it. When the
//! four named phases fall is the sum of a mean lunation and the periodic
//! terms of the sun's and moon's orbits, good to well under a minute across
//! the centuries a reader will see. How much of the disc is lit at an instant
//! comes from the shorter series for the angle between sun and moon, good to
//! a fraction of a percent of the disc, which is finer than sixteen greys
//! can show.

/// One of the four moments a lunar month is counted by.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Phase {
    New,
    FirstQuarter,
    Full,
    LastQuarter,
}

/// How the moon's disc is lit at one instant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Lit {
    /// The share of the disc that is lit, from 0 at new to 1 at full.
    pub fraction: f32,
    /// Whether the lit share is growing, which is what says which side of
    /// the disc it is on.
    pub waxing: bool,
}

/// The Julian day of the first second of 1970.
const UNIX_EPOCH: f64 = 2_440_587.5;

/// How far the uniform time the series are written in runs ahead of the
/// clock, in days. Seventy seconds through the 2020s and drifting by less
/// than a second a year, where the phases are told to the minute.
const AHEAD_OF_CLOCK: f64 = 70.0 / 86_400.0;

/// The mean length of a lunation in days.
const LUNATION: f64 = 29.530_588_861;

/// The Julian day of the mean new moon lunations are numbered from, the
/// first of the year 2000.
const FIRST_LUNATION: f64 = 2_451_550.097_66;

/// The planets' pull on the instant of a phase: for each term the angle it
/// starts from in degrees, how far that moves in a lunation, and its size in
/// days.
const PLANETS: [(f64, f64, f64); 14] = [
    (299.77, 0.107_408, 0.000_325),
    (251.88, 0.016_321, 0.000_165),
    (251.83, 26.651_886, 0.000_164),
    (349.42, 36.412_478, 0.000_126),
    (84.66, 18.206_239, 0.000_110),
    (141.74, 53.303_771, 0.000_062),
    (207.14, 2.453_732, 0.000_060),
    (154.84, 7.306_860, 0.000_056),
    (34.52, 27.261_239, 0.000_047),
    (207.19, 0.121_824, 0.000_042),
    (291.34, 1.844_379, 0.000_040),
    (161.72, 24.198_154, 0.000_037),
    (239.56, 25.513_099, 0.000_035),
    (331.55, 3.592_518, 0.000_023),
];

#[allow(
    clippy::cast_precision_loss,
    reason = "seconds since 1970 are far inside what a double holds exactly"
)]
fn julian_day(unix: i64) -> f64 {
    unix as f64 / 86_400.0 + UNIX_EPOCH
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "a Julian day of this era is a few billion seconds from 1970"
)]
fn unix(julian_day: f64) -> i64 {
    ((julian_day - UNIX_EPOCH) * 86_400.0).round() as i64
}

fn sin(degrees: f64) -> f64 {
    degrees.to_radians().sin()
}

fn cos(degrees: f64) -> f64 {
    degrees.to_radians().cos()
}

/// The named phases that fall from `from` up to `until`, both in seconds
/// since 1970, in the order they happen.
pub(super) fn phases_between(from: i64, until: i64) -> Vec<(Phase, i64)> {
    // Quarters are numbered from the first new moon of 2000. Starting a
    // whole lunation early costs four evaluations and makes the periodic
    // terms, which move a phase by up to fourteen hours, unable to hide one.
    #[allow(
        clippy::cast_possible_truncation,
        reason = "a count of quarter lunations in this era is a few thousand"
    )]
    let first = (((julian_day(from) - FIRST_LUNATION) / LUNATION).floor() as i64 - 1) * 4;
    let mut found = Vec::new();
    for quarter in first.. {
        let at = unix(phase_instant(quarter));
        if at >= until {
            break;
        }
        if at >= from {
            found.push((phase_of(quarter), at));
        }
    }
    found
}

fn phase_of(quarter: i64) -> Phase {
    match quarter.rem_euclid(4) {
        0 => Phase::New,
        1 => Phase::FirstQuarter,
        2 => Phase::Full,
        _ => Phase::LastQuarter,
    }
}

/// The Julian day, by the clock, of the phase `quarter` quarter lunations
/// after the first new moon of 2000.
#[allow(
    clippy::cast_precision_loss,
    reason = "a count of quarter lunations in this era is a few thousand"
)]
fn phase_instant(quarter: i64) -> f64 {
    dynamical_phase_instant(quarter) - AHEAD_OF_CLOCK
}

/// The same in the uniform time the series are written in, which is what
/// published worked examples are given in.
#[allow(
    clippy::cast_precision_loss,
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines,
    reason = "the series is a table, set out in the order it is published"
)]
fn dynamical_phase_instant(quarter: i64) -> f64 {
    let k = quarter as f64 / 4.0;
    let t = k / 1236.85;
    let (t2, t3, t4) = (t * t, t * t * t, t * t * t * t);
    let mean = FIRST_LUNATION + LUNATION * k + 0.000_154_37 * t2 - 0.000_000_150 * t3
        + 0.000_000_000_73 * t4;
    // The eccentricity of the Earth's orbit, which is slowly shrinking and
    // scales every term the sun's anomaly appears in.
    let e = 1.0 - 0.002_516 * t - 0.000_007_4 * t2;
    // The sun's mean anomaly, the moon's, the moon's argument of latitude
    // and the longitude of the ascending node of its orbit.
    let m = 2.5534 + 29.105_356_70 * k - 0.000_001_4 * t2 - 0.000_000_11 * t3;
    let mp =
        201.5643 + 385.816_935_28 * k + 0.010_758_2 * t2 + 0.000_012_38 * t3 - 0.000_000_058 * t4;
    let f =
        160.7108 + 390.670_502_84 * k - 0.001_611_8 * t2 - 0.000_002_27 * t3 + 0.000_000_011 * t4;
    let node = 124.7746 - 1.563_755_88 * k + 0.002_067_2 * t2 + 0.000_002_15 * t3;
    let phase = phase_of(quarter);
    let periodic = match phase {
        Phase::New | Phase::Full => {
            let full = phase == Phase::Full;
            let lead = if full {
                [
                    -0.40614, 0.17302, 0.01614, 0.01043, 0.00734, -0.00515, 0.00209,
                ]
            } else {
                [
                    -0.40720, 0.17241, 0.01608, 0.01039, 0.00739, -0.00514, 0.00208,
                ]
            };
            lead[0] * sin(mp)
                + lead[1] * e * sin(m)
                + lead[2] * sin(2.0 * mp)
                + lead[3] * sin(2.0 * f)
                + lead[4] * e * sin(mp - m)
                + lead[5] * e * sin(mp + m)
                + lead[6] * e * e * sin(2.0 * m)
                - 0.00111 * sin(mp - 2.0 * f)
                - 0.00057 * sin(mp + 2.0 * f)
                + 0.00056 * e * sin(2.0 * mp + m)
                - 0.00042 * sin(3.0 * mp)
                + 0.00042 * e * sin(m + 2.0 * f)
                + 0.00038 * e * sin(m - 2.0 * f)
                - 0.00024 * e * sin(2.0 * mp - m)
                - 0.00017 * sin(node)
                - 0.00007 * sin(mp + 2.0 * m)
                + 0.00004 * sin(2.0 * mp - 2.0 * f)
                + 0.00004 * sin(3.0 * m)
                + 0.00003 * sin(mp + m - 2.0 * f)
                + 0.00003 * sin(2.0 * mp + 2.0 * f)
                - 0.00003 * sin(mp + m + 2.0 * f)
                + 0.00003 * sin(mp - m + 2.0 * f)
                - 0.00002 * sin(mp - m - 2.0 * f)
                - 0.00002 * sin(3.0 * mp + m)
                + 0.00002 * sin(4.0 * mp)
        }
        Phase::FirstQuarter | Phase::LastQuarter => {
            let sum = -0.62801 * sin(mp) + 0.17172 * e * sin(m) - 0.01183 * e * sin(mp + m)
                + 0.00862 * sin(2.0 * mp)
                + 0.00804 * sin(2.0 * f)
                + 0.00454 * e * sin(mp - m)
                + 0.00204 * e * e * sin(2.0 * m)
                - 0.00180 * sin(mp - 2.0 * f)
                - 0.00070 * sin(mp + 2.0 * f)
                - 0.00040 * sin(3.0 * mp)
                - 0.00034 * e * sin(2.0 * mp - m)
                + 0.00032 * e * sin(m + 2.0 * f)
                + 0.00032 * e * sin(m - 2.0 * f)
                - 0.00028 * e * e * sin(mp + 2.0 * m)
                + 0.00027 * e * sin(2.0 * mp + m)
                - 0.00017 * sin(node)
                - 0.00005 * sin(mp - m - 2.0 * f)
                + 0.00004 * sin(2.0 * mp + 2.0 * f)
                - 0.00004 * sin(mp + m + 2.0 * f)
                + 0.00004 * sin(mp - 2.0 * m)
                + 0.00003 * sin(mp + m - 2.0 * f)
                + 0.00003 * sin(3.0 * m)
                + 0.00002 * sin(2.0 * mp - 2.0 * f)
                + 0.00002 * sin(mp - m + 2.0 * f)
                - 0.00002 * sin(3.0 * mp + m);
            // A quarter is not half way between new and full in time, because
            // the moon is nearer the sun's side of its orbit at one of them.
            let skew = 0.00306 - 0.00038 * e * cos(m) + 0.00026 * cos(mp) - 0.00002 * cos(mp - m)
                + 0.00002 * cos(mp + m)
                + 0.00002 * cos(2.0 * f);
            if phase == Phase::FirstQuarter {
                sum + skew
            } else {
                sum - skew
            }
        }
    };
    // The pull of the planets, fourteen small terms of the same form.
    let planets: f64 = PLANETS
        .iter()
        .enumerate()
        .map(|(index, (start, rate, size))| {
            let slowing = if index == 0 { -0.009_173 * t2 } else { 0.0 };
            size * sin(start + rate * k + slowing)
        })
        .sum();
    mean + periodic + planets
}

/// How the disc is lit at `unix` seconds since 1970.
#[allow(
    clippy::cast_possible_truncation,
    reason = "a share between 0 and 1 loses nothing that sixteen greys show"
)]
pub(super) fn lit_at(unix: i64) -> Lit {
    let t = (julian_day(unix) + AHEAD_OF_CLOCK - 2_451_545.0) / 36_525.0;
    let (t2, t3, t4) = (t * t, t * t * t, t * t * t * t);
    // The moon's mean elongation from the sun, then the two mean anomalies.
    let d = 297.850_192_1 + 445_267.111_403_4 * t - 0.001_881_9 * t2 + t3 / 545_868.0
        - t4 / 113_065_000.0;
    let m = 357.529_109_2 + 35_999.050_290_9 * t - 0.000_153_6 * t2 + t3 / 24_490_000.0;
    let mp = 134.963_396_4 + 477_198.867_505_5 * t + 0.008_741_4 * t2 + t3 / 69_699.0
        - t4 / 14_712_000.0;
    // The angle at the moon between the sun and the Earth: nothing at full,
    // half a turn at new.
    let angle = 180.0 - d - 6.289 * sin(mp) + 2.100 * sin(m)
        - 1.274 * sin(2.0 * d - mp)
        - 0.658 * sin(2.0 * d)
        - 0.214 * sin(2.0 * mp)
        - 0.110 * sin(d);
    Lit {
        fraction: ((1.0 + cos(angle)) / 2.0) as f32,
        waxing: angle.rem_euclid(360.0) < 180.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Quarter lunations from the first new moon of 2000, for a lunation
    /// number as almanacs print it.
    fn quarter(lunation: f64) -> i64 {
        #[allow(clippy::cast_possible_truncation, reason = "a small whole number")]
        let quarters = (lunation * 4.0).round() as i64;
        quarters
    }

    #[test]
    fn a_new_moon_falls_where_the_published_worked_example_puts_it() {
        // The new moon of February 1977, in the uniform time the example is
        // given in.
        let found = dynamical_phase_instant(quarter(-283.0));
        assert!((found - 2_443_192.651_18).abs() < 0.000_05, "{found}");
    }

    #[test]
    fn a_last_quarter_falls_where_the_published_worked_example_puts_it() {
        // The last quarter of January 2044.
        let found = dynamical_phase_instant(quarter(544.75));
        assert!((found - 2_467_636.491_86).abs() < 0.000_05, "{found}");
    }

    #[test]
    fn the_phases_of_a_month_come_in_order_about_a_week_apart() {
        // December 2026, by the clock in Greenwich.
        let from = 1_796_083_200;
        let found = phases_between(from, from + 31 * 86_400);
        let named: Vec<Phase> = found.iter().map(|(phase, _)| *phase).collect();
        assert_eq!(
            named,
            [
                Phase::LastQuarter,
                Phase::New,
                Phase::FirstQuarter,
                Phase::Full,
                Phase::LastQuarter
            ]
        );
        for pair in found.windows(2) {
            let apart = pair[1].1 - pair[0].1;
            assert!((6 * 86_400..9 * 86_400).contains(&apart), "{apart}");
        }
    }

    #[test]
    fn the_disc_is_lit_as_the_published_worked_example_finds() {
        // Midnight on 12 April 1992: a waxing moon a little over two thirds
        // lit.
        let lit = lit_at(703_036_800);
        assert!((lit.fraction - 0.68).abs() < 0.01, "{}", lit.fraction);
        assert!(lit.waxing);
    }

    #[test]
    fn the_disc_is_dark_at_new_full_at_full_and_half_at_the_quarters() {
        let from = 1_796_083_200;
        for (phase, at) in phases_between(from, from + 31 * 86_400) {
            let lit = lit_at(at).fraction;
            let wanted = match phase {
                Phase::New => 0.0,
                Phase::Full => 1.0,
                Phase::FirstQuarter | Phase::LastQuarter => 0.5,
            };
            assert!((lit - wanted).abs() < 0.01, "{phase:?} was {lit}");
        }
    }

    #[test]
    fn the_lit_side_grows_until_full_and_shrinks_after_it() {
        let from = 1_796_083_200;
        let phases = phases_between(from, from + 31 * 86_400);
        let full = phases
            .iter()
            .find(|(phase, _)| *phase == Phase::Full)
            .unwrap()
            .1;
        assert!(lit_at(full - 3 * 86_400).waxing);
        assert!(!lit_at(full + 3 * 86_400).waxing);
    }
}
