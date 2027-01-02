//! When the seasons turn, worked out from the clock alone.
//!
//! The instants of the equinoxes and solstices are a mean instant for the
//! year and the planets' pull on it, good to about a minute for the
//! centuries a reader will see. As with the moon, nothing is looked up.
//!
//! They are never called by the season they begin. "Spring" would be wrong
//! for half of the people who read it.

/// The mean instants from the year 2000 on, for March, June, September and
/// December, as a polynomial in thousands of years.
const MEAN: [(&str, [f64; 5]); 4] = [
    (
        "Equinox",
        [
            2_451_623.809_84,
            365_242.374_04,
            0.051_69,
            -0.004_11,
            -0.000_57,
        ],
    ),
    (
        "Solstice",
        [
            2_451_716.567_67,
            365_241.626_03,
            0.003_25,
            0.008_88,
            -0.000_30,
        ],
    ),
    (
        "Equinox",
        [
            2_451_810.217_15,
            365_242.017_67,
            -0.115_75,
            0.003_37,
            0.000_78,
        ],
    ),
    (
        "Solstice",
        [
            2_451_900.059_52,
            365_242.740_49,
            -0.062_23,
            -0.008_23,
            0.000_32,
        ],
    ),
];

/// The planets' pull: for each term its size, the angle it starts from in
/// degrees and how far that moves in a century.
const PLANETS: [(f64, f64, f64); 24] = [
    (485.0, 324.96, 1_934.136),
    (203.0, 337.23, 32_964.467),
    (199.0, 342.08, 20.186),
    (182.0, 27.85, 445_267.112),
    (156.0, 73.14, 45_036.886),
    (136.0, 171.52, 22_518.443),
    (77.0, 222.54, 65_928.934),
    (74.0, 296.72, 3_034.906),
    (70.0, 243.58, 9_037.513),
    (58.0, 119.81, 33_718.147),
    (52.0, 297.17, 150.678),
    (50.0, 21.02, 2_281.226),
    (45.0, 247.54, 29_929.562),
    (44.0, 325.15, 31_555.956),
    (29.0, 60.93, 4_443.417),
    (18.0, 155.12, 67_555.328),
    (17.0, 288.79, 4_562.452),
    (16.0, 198.04, 62_894.029),
    (14.0, 199.76, 31_436.921),
    (12.0, 95.39, 14_577.848),
    (12.0, 287.11, 31_931.756),
    (12.0, 320.81, 34_777.259),
    (9.0, 227.73, 1_222.114),
    (8.0, 15.45, 16_859.074),
];

/// The Julian day of the first second of 1970.
const UNIX_EPOCH: f64 = 2_440_587.5;

/// How far the uniform time the series is written in runs ahead of the
/// clock, in days.
const AHEAD_OF_CLOCK: f64 = 70.0 / 86_400.0;

/// The turn numbered `season` from March of the year 2000.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "a few hundred seasons, and seconds of this era"
)]
fn turn(season: i64) -> (&'static str, i64) {
    let (name, mean) = MEAN[usize::try_from(season.rem_euclid(4)).unwrap_or(0)];
    let years = season.div_euclid(4) as f64 / 1000.0;
    let day = mean.iter().rev().fold(0.0, |sum, term| sum * years + term);
    let century = (day - 2_451_545.0) / 36_525.0;
    let angle = (35_999.373 * century - 2.47).to_radians();
    let share = 1.0 + 0.0334 * angle.cos() + 0.0007 * (2.0 * angle).cos();
    let pull: f64 = PLANETS
        .iter()
        .map(|(size, start, rate)| size * (start + rate * century).to_radians().cos())
        .sum();
    let day = day + 0.000_01 * pull / share - AHEAD_OF_CLOCK;
    (name, ((day - UNIX_EPOCH) * 86_400.0).round() as i64)
}

/// The first turn of the seasons at or after `unix`, by name.
pub(super) fn next(unix: i64) -> (&'static str, i64) {
    // The first of 2000 was 946 684 800 seconds after the first of 1970, and
    // a season is never shorter than 88 days.
    let mut season = (unix - 946_684_800).div_euclid(8_000_000) - 2;
    season -= season.max(0) / 60;
    while turn(season).1 >= unix {
        season -= 1;
    }
    while turn(season).1 < unix {
        season += 1;
    }
    turn(season)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_seasons_turn_when_the_published_almanacs_say() {
        // 2026 and 2027 in Greenwich, to the minute an almanac prints.
        for (from, name, published) in [
            (1_767_225_600, "Equinox", 1_774_017_960),
            (1_774_100_000, "Solstice", 1_782_030_240),
            (1_782_100_000, "Equinox", 1_790_121_900),
            (1_790_200_000, "Solstice", 1_797_886_200),
            (1_798_220_000, "Equinox", 1_805_574_240),
        ] {
            let (found, unix) = next(from);
            assert_eq!(found, name);
            assert!((unix - published).abs() < 240, "{name}: {unix} {published}");
        }
    }

    #[test]
    fn the_next_turn_is_never_behind_and_never_more_than_a_season_off() {
        for day in (0..60_000).step_by(13) {
            let unix = day * 86_400;
            let (_, at) = next(unix);
            assert!((unix..unix + 95 * 86_400).contains(&at), "{day}");
        }
    }
}
