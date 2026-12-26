//! The sky against sources that had no hand in it.
//!
//! `fixtures/positions.tsv` is the United States Naval Observatory's celestial
//! navigation service for 24 dates and places from 1999 to 2049,
//! `fixtures/planets.tsv` the Jet Propulsion Laboratory's Horizons for eight
//! of them, and `fixtures/rises.tsv` the Observatory's rise and set tables
//! for ten more. `make/fixtures.py` asks for all three.

use super::*;
use crate::catalogue::Catalogue;
use crate::moment::{Civil, Moment, DAY};

static POSITIONS: &str = include_str!("../fixtures/positions.tsv");
static PLANETS: &str = include_str!("../fixtures/planets.tsv");
static RISES: &str = include_str!("../fixtures/rises.tsv");

const ALL: [Body; 7] = [
    Body::Sun,
    Body::Moon,
    Body::Mercury,
    Body::Venus,
    Body::Mars,
    Body::Jupiter,
    Body::Saturn,
];

fn body_named(name: &str) -> Option<Body> {
    ALL.into_iter().find(|body| body.name() == name)
}

fn number(cell: &str) -> f64 {
    cell.parse()
        .unwrap_or_else(|_| panic!("{cell:?} is not a number"))
}

fn moment(date: &str, time: &str) -> Moment {
    let whole = |cell: &str| -> i64 { cell.parse().expect("a whole number") };
    let date: Vec<i64> = date.split('-').map(whole).collect();
    let time: Vec<i64> = time.split(':').map(whole).collect();
    Moment::from_civil(Civil {
        year: date[0],
        month: date[1],
        day: date[2],
        hour: time[0],
        minute: time[1],
    })
}

/// Degrees between a direction and a height and bearing.
fn apart(over: Vector, height: f64, bearing: f64) -> f64 {
    let (sine, cosine) = height.to_radians().sin_cos();
    let bearing = bearing.to_radians();
    let there = [cosine * bearing.sin(), cosine * bearing.cos(), sine];
    dot(unit(over), there).clamp(-1.0, 1.0).acos().to_degrees()
}

#[test]
fn stars_the_sun_the_moon_and_planets_stand_where_the_naval_observatory_has_them() {
    let sky = Catalogue::load();
    let mut places = std::collections::BTreeSet::new();
    let (mut stars, mut wanderers) = (0, 0);
    for line in POSITIONS.lines() {
        let cells: Vec<&str> = line.split('\t').collect();
        let [date, time, latitude, longitude, what, height, bearing] = cells.as_slice() else {
            panic!("{line:?} is not a whole line");
        };
        places.insert((*date, *time, *latitude, *longitude));
        let observer = Observer::new(
            moment(date, time).julian_day(0),
            number(latitude),
            number(longitude),
        );
        let (height, bearing) = (number(height), number(bearing));
        if let Some(body) = body_named(what) {
            // The service gives the direction from the middle of the Earth,
            // before the Moon's parallax is taken off.
            let place = turned(&observer.from_date, from_earth(body, observer.julian_day));
            let error = apart(place, height, bearing);
            let most = if body == Body::Saturn { 0.17 } else { 0.09 };
            assert!(error < most, "{what} is {error:.3} degrees out on {date}");
            wanderers += 1;
        } else {
            let star = &sky.stars[what.parse::<usize>().expect("a star's number")];
            let error = apart(observer.star(star.place), height, bearing);
            assert!(
                error < 0.08,
                "star {what} is {error:.3} degrees out on {date}"
            );
            stars += 1;
        }
    }
    assert!(places.len() >= 20, "only {} places", places.len());
    assert!(stars > 200 && wanderers > 30);
}

#[test]
fn planets_stand_and_shine_as_the_jet_propulsion_laboratory_has_them() {
    let mut count = 0;
    for line in PLANETS.lines() {
        let cells: Vec<&str> = line.split('\t').collect();
        let [date, time, latitude, longitude, name, height, bearing, bright] = cells.as_slice()
        else {
            panic!("{line:?} is not a whole line");
        };
        let day = moment(date, time).julian_day(0);
        let observer = Observer::new(day, number(latitude), number(longitude));
        let planet = body_named(name).expect("a planet");
        let error = apart(observer.body(planet), number(height), number(bearing));
        assert!(error < 0.17, "{name} is {error:.3} degrees out on {date}");
        let shine = magnitude(planet, day);
        assert!(
            (shine - number(bright)).abs() < 0.2,
            "{name} is given {shine:.2} on {date}, not {bright}"
        );
        count += 1;
    }
    assert_eq!(count, 40);
}

#[test]
fn the_sun_and_moon_rise_and_set_when_the_almanac_says() {
    for line in RISES.lines() {
        let cells: Vec<&str> = line.split('\t').collect();
        let [date, latitude, longitude, ahead, name, rise, set, lit] = cells.as_slice() else {
            panic!("{line:?} is not a whole line");
        };
        let ahead = ahead.parse().expect("minutes ahead of Greenwich");
        let start = moment(date, "00:00").julian_day(ahead);
        let body = body_named(name).expect("the Sun or the Moon");
        let found = crossings(body, DISC_RISES, start, number(latitude), number(longitude));
        for (times, told) in [(&found.up, rise), (&found.down, set)] {
            if *told == "-" {
                assert!(times.is_empty(), "{name} on {date} should not");
                continue;
            }
            let time = times.first().expect("a time") * DAY as f64;
            let told = moment(date, told).minutes().rem_euclid(DAY) as f64;
            assert!(
                (time - told).abs() < 1.6,
                "{name} on {date}: {time:.1} minutes, not {told}"
            );
        }
        if body == Body::Moon {
            let share = moon_lit(start + 0.5) * 100.0;
            assert!((share - number(lit)).abs() < 1.1, "{share:.1}% on {date}");
        }
    }
}

#[test]
fn turning_a_direction_and_turning_it_back_changes_nothing() {
    let observer = Observer::new(2_461_400.0, -33.87, 151.21);
    for (ascension, declination) in [(0.0, 0.0), (83.8, -5.4), (310.4, 45.3), (200.0, -88.0)] {
        let place = direction(ascension, declination);
        let back = observer.catalogue(observer.star(place));
        assert!(length([back[0] - place[0], back[1] - place[1], back[2] - place[2]]) < 1e-9);
        let (a, d) = ascension_declination(place);
        assert!((a - ascension).abs() < 1e-6 && (d - declination).abs() < 1e-6);
    }
}

#[test]
fn a_bearing_has_a_word_all_the_way_round() {
    assert_eq!(compass_word(0.0), "north");
    assert_eq!(compass_word(359.0), "north");
    assert_eq!(compass_word(22.6), "northeast");
    assert_eq!(compass_word(180.0), "south");
    assert_eq!(compass_word(292.0), "west");
    assert!((bearing([1.0, 0.0, 0.0]) - 90.0).abs() < 1e-9);
    assert!((bearing([0.0, -1.0, 0.0]) - 180.0).abs() < 1e-9);
}
