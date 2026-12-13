//! When the sun sets and rises where the owner is, near enough.
//!
//! A reader has no way to know where it is. What it has is the city the
//! owner picked for the time zone, and a city is a place: the sun's times
//! there are the sun's times for most of the people who pick it, and wrong by
//! the same few minutes every day for the rest. That is good enough to turn a
//! screen dark in the evening, which is all this is for, and nothing here
//! should be used for anything that needs the minute to be right.
//!
//! The times come from the textbook series for the sun's position: its mean
//! anomaly, the equation of the centre, the ecliptic longitude, and from
//! those the declination and the moment the sun crosses the meridian. They
//! agree with a published almanac to within two or three minutes at any
//! latitude people live at.

use crate::zones::Zone;

/// A place on the Earth, in tenths of a degree: north and east are positive.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Place {
    /// Tenths of a degree north of the equator.
    pub latitude: i16,
    /// Tenths of a degree east of Greenwich.
    pub longitude: i16,
}

/// Where each city on the zone list is. A tenth of a degree is seven miles at
/// most, which moves a sunset by under half a minute.
const PLACES: &[(&str, i16, i16)] = &[
    ("Africa/Abidjan", 53, -40),
    ("Africa/Accra", 56, -2),
    ("Africa/Addis_Ababa", 90, 387),
    ("Australia/Adelaide", -349, 1386),
    ("Africa/Algiers", 368, 31),
    ("Asia/Almaty", 432, 769),
    ("Europe/Amsterdam", 524, 49),
    ("America/Anchorage", 612, -1499),
    ("Europe/Athens", 380, 237),
    ("Pacific/Auckland", -368, 1748),
    ("Atlantic/Azores", 377, -257),
    ("Asia/Baghdad", 333, 444),
    ("Asia/Baku", 404, 499),
    ("Asia/Bangkok", 138, 1005),
    ("Asia/Beirut", 339, 355),
    ("Europe/Belgrade", 448, 205),
    ("Europe/Berlin", 525, 134),
    ("America/Bogota", 47, -741),
    ("Australia/Brisbane", -275, 1530),
    ("Europe/Brussels", 508, 44),
    ("Europe/Bucharest", 444, 261),
    ("Europe/Budapest", 475, 190),
    ("America/Argentina/Buenos_Aires", -346, -584),
    ("Africa/Cairo", 300, 312),
    ("America/Caracas", 105, -669),
    ("Africa/Casablanca", 336, -76),
    ("America/Chicago", 419, -876),
    ("Asia/Colombo", 69, 799),
    ("Europe/Copenhagen", 557, 126),
    ("Australia/Darwin", -125, 1308),
    ("America/Denver", 397, -1050),
    ("Asia/Dhaka", 238, 904),
    ("Asia/Qatar", 253, 515),
    ("Asia/Dubai", 252, 553),
    ("Europe/Dublin", 533, -63),
    ("America/Edmonton", 535, -1135),
    ("Pacific/Fiji", -181, 1784),
    ("America/Guatemala", 146, -905),
    ("America/Halifax", 446, -636),
    ("America/Havana", 231, -824),
    ("Europe/Helsinki", 602, 249),
    ("Asia/Ho_Chi_Minh", 108, 1067),
    ("Australia/Hobart", -429, 1473),
    ("Asia/Hong_Kong", 223, 1142),
    ("Pacific/Honolulu", 213, -1579),
    ("Europe/Istanbul", 410, 290),
    ("Asia/Jakarta", -62, 1068),
    ("Asia/Jerusalem", 318, 352),
    ("Africa/Johannesburg", -262, 280),
    ("Asia/Kabul", 345, 692),
    ("Asia/Karachi", 249, 670),
    ("Asia/Kathmandu", 277, 853),
    ("Pacific/Kiritimati", 19, -1574),
    ("Asia/Kolkata", 226, 884),
    ("Asia/Kuala_Lumpur", 31, 1017),
    ("Europe/Kyiv", 505, 305),
    ("America/La_Paz", -165, -681),
    ("Africa/Lagos", 65, 34),
    ("America/Lima", -120, -770),
    ("Europe/Lisbon", 387, -91),
    ("Europe/London", 515, -1),
    ("America/Los_Angeles", 341, -1182),
    ("Europe/Madrid", 404, -37),
    ("Asia/Manila", 146, 1210),
    ("Australia/Melbourne", -378, 1450),
    ("America/Mexico_City", 194, -991),
    ("Europe/Minsk", 539, 276),
    ("America/Montevideo", -349, -562),
    ("Europe/Moscow", 558, 376),
    ("Africa/Nairobi", -13, 368),
    ("America/New_York", 407, -740),
    ("Pacific/Noumea", -223, 1665),
    ("Asia/Novosibirsk", 550, 829),
    ("Europe/Oslo", 599, 108),
    ("America/Panama", 90, -795),
    ("Europe/Paris", 489, 24),
    ("Australia/Perth", -320, 1159),
    ("America/Phoenix", 334, -1121),
    ("Pacific/Port_Moresby", -94, 1472),
    ("Europe/Prague", 501, 144),
    ("America/Puerto_Rico", 185, -661),
    ("America/Regina", 504, -1046),
    ("Atlantic/Reykjavik", 641, -219),
    ("Europe/Riga", 569, 241),
    ("Asia/Riyadh", 247, 467),
    ("Europe/Rome", 419, 125),
    ("America/Santiago", -334, -707),
    ("America/Santo_Domingo", 185, -699),
    ("America/Sao_Paulo", -236, -466),
    ("Asia/Seoul", 376, 1270),
    ("Asia/Shanghai", 312, 1215),
    ("Asia/Singapore", 14, 1038),
    ("Europe/Sofia", 427, 233),
    ("America/St_Johns", 476, -527),
    ("Europe/Stockholm", 593, 181),
    ("Australia/Sydney", -339, 1512),
    ("Asia/Taipei", 250, 1216),
    ("Europe/Tallinn", 594, 248),
    ("Asia/Tashkent", 413, 693),
    ("Asia/Tbilisi", 417, 448),
    ("Asia/Tehran", 357, 514),
    ("Asia/Tokyo", 357, 1397),
    ("Pacific/Tongatapu", -211, -1752),
    ("America/Toronto", 437, -794),
    ("Africa/Tunis", 368, 102),
    ("Asia/Ulaanbaatar", 479, 1069),
    ("America/Vancouver", 493, -1231),
    ("Europe/Vienna", 482, 164),
    ("Europe/Vilnius", 547, 253),
    ("Asia/Vladivostok", 431, 1319),
    ("Europe/Warsaw", 522, 210),
    ("America/Winnipeg", 499, -971),
    ("Asia/Yangon", 168, 962),
    ("Asia/Yekaterinburg", 568, 606),
    ("Asia/Yerevan", 402, 445),
    ("Europe/Zurich", 474, 85),
];

/// Where the city of `zone` is.
#[must_use]
pub fn place_of(zone: &Zone) -> Option<Place> {
    PLACES
        .iter()
        .find(|(id, ..)| *id == zone.id)
        .map(|&(_, latitude, longitude)| Place {
            latitude,
            longitude,
        })
}

/// What the sun does at a place over the day round one moment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Daylight {
    /// It rises and sets, at these moments in Unix seconds.
    Between {
        /// Sunrise.
        rise: i64,
        /// Sunset.
        set: i64,
    },
    /// It never sets: a summer day inside the polar circle.
    AllDay,
    /// It never rises: a winter one.
    AllNight,
}

/// How far below the horizon the sun's centre is when its upper edge
/// touches it, in degrees: its own half width and the bending of its light
/// through the air.
const HORIZON: f64 = -0.833;

/// The tilt of the Earth's axis, in degrees.
const TILT: f64 = 23.4397;

/// The sunrise and sunset either side of the local noon nearest `unix`.
///
/// The nearest noon rather than the calendar day's, so the answer needs no
/// time zone and a moment in the small hours is measured against the sunrise
/// it is waiting for rather than the one it has already had.
#[must_use]
pub fn daylight(unix: i64, place: Place) -> Daylight {
    let latitude = f64::from(place.latitude) / 10.0;
    let longitude = f64::from(place.longitude) / 10.0;
    // Days since noon on the first of January 2000 at Greenwich, which is
    // where the series is counted from.
    #[allow(
        clippy::cast_precision_loss,
        reason = "seconds since 1970 fit a double exactly for the next hundred million years"
    )]
    let days = unix as f64 / 86_400.0 - 10_957.5;
    let noon = (days + longitude / 360.0).round() - longitude / 360.0;
    let anomaly = (357.5291 + 0.985_600_28 * noon)
        .rem_euclid(360.0)
        .to_radians();
    let centre =
        1.9148 * anomaly.sin() + 0.02 * (2.0 * anomaly).sin() + 0.0003 * (3.0 * anomaly).sin();
    let ecliptic = (anomaly.to_degrees() + centre + 180.0 + 102.9372)
        .rem_euclid(360.0)
        .to_radians();
    let transit = noon + 0.0053 * anomaly.sin() - 0.0069 * (2.0 * ecliptic).sin();
    let declination = (ecliptic.sin() * TILT.to_radians().sin()).asin();
    let latitude = latitude.to_radians();
    let cosine = (HORIZON.to_radians().sin() - latitude.sin() * declination.sin())
        / (latitude.cos() * declination.cos());
    if cosine >= 1.0 {
        return Daylight::AllNight;
    }
    if cosine <= -1.0 {
        return Daylight::AllDay;
    }
    let half_day = cosine.acos().to_degrees() / 360.0;
    #[allow(
        clippy::cast_possible_truncation,
        reason = "a moment within a day of the one passed in"
    )]
    let moment = |day: f64| ((day + 10_957.5) * 86_400.0).round() as i64;
    Daylight::Between {
        rise: moment(transit - half_day),
        set: moment(transit + half_day),
    }
}

/// A night, as minutes into the local day: dark from one to the other.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Night {
    /// The minute it turns dark.
    pub from: u16,
    /// The minute it turns light again.
    pub until: u16,
}

/// The hour of the evening a night kept by the clock begins, and the hour of
/// the morning it ends.
///
/// A reader with no city picked has only a clock to go by. Seven to seven is
/// dark for the whole of the night at any latitude people read at in winter
/// and errs toward dark on a summer evening, which is the mild way to be
/// wrong: paper on ink in a lit room reads perfectly well, and a white page
/// at midnight is what the owner asked to be spared.
pub const EVENING_HOUR: u16 = 19;
/// See [`EVENING_HOUR`].
pub const MORNING_HOUR: u16 = 7;

const DAY_MINUTES: u16 = 24 * 60;

impl Night {
    /// The night by the clock alone.
    pub const BY_THE_CLOCK: Self = Self {
        from: EVENING_HOUR * 60,
        until: MORNING_HOUR * 60,
    };

    /// A night that lasts the whole day round.
    pub const ALWAYS: Self = Self {
        from: 0,
        until: DAY_MINUTES,
    };

    /// No night at all.
    pub const NEVER: Self = Self { from: 0, until: 0 };

    /// Whether `minute` of the local day falls in this night.
    #[must_use]
    pub const fn holds(self, minute: u16) -> bool {
        if self.from <= self.until {
            // Both ends on the same side of midnight, as a far northern
            // summer's are: dark for the stretch between them and no longer.
            minute >= self.from && minute < self.until
        } else {
            minute >= self.from || minute < self.until
        }
    }

    /// Whether this night is the sun's, as opposed to one kept by the clock
    /// because no city was picked.
    #[must_use]
    pub fn is_the_suns(self) -> bool {
        self != Self::BY_THE_CLOCK
    }
}

/// The night at `unix` for a reader whose clock is `offset_minutes` ahead of
/// Greenwich: sunset to sunrise in the city of `zone`, or seven to seven when
/// no city was picked.
#[must_use]
pub fn night(zone: Option<&Zone>, unix: i64, offset_minutes: i16) -> Night {
    let Some(place) = zone.and_then(place_of) else {
        return Night::BY_THE_CLOCK;
    };
    let local_minute = |moment: i64| {
        let local = moment + i64::from(offset_minutes) * 60;
        u16::try_from(local.rem_euclid(86_400) / 60).unwrap_or(0)
    };
    match daylight(unix, place) {
        Daylight::AllDay => Night::NEVER,
        Daylight::AllNight => Night::ALWAYS,
        Daylight::Between { rise, set } => Night {
            from: local_minute(set),
            until: local_minute(rise),
        },
    }
}

/// The minute of the local day at `unix`.
#[must_use]
pub fn minute_of_day(unix: i64, offset_minutes: i16) -> u16 {
    let local = unix + i64::from(offset_minutes) * 60;
    u16::try_from(local.rem_euclid(86_400) / 60).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zones::{find, ZONES};

    /// Midnight at Greenwich on a day of 2026, in Unix seconds.
    fn day_2026(month: i64, day: i64) -> i64 {
        const BEFORE: [i64; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
        // 2026-01-01T00:00:00Z.
        1_767_225_600 + (BEFORE[usize::try_from(month - 1).unwrap()] + day - 1) * 86_400
    }

    fn within(found: i64, expected: i64, minutes: i64) -> bool {
        (found - expected).abs() <= minutes * 60
    }

    fn sun_at(zone: &str, noon_utc: i64) -> (i64, i64) {
        let place = place_of(find(zone).unwrap()).unwrap();
        match daylight(noon_utc, place) {
            Daylight::Between { rise, set } => (rise, set),
            other => panic!("{zone}: {other:?}"),
        }
    }

    #[test]
    fn every_city_on_the_zone_list_has_a_place_on_the_earth() {
        for zone in ZONES {
            let place = place_of(zone).unwrap_or_else(|| panic!("{} has no place", zone.id));
            assert!((-900..=900).contains(&place.latitude), "{}", zone.id);
            assert!((-1800..=1800).contains(&place.longitude), "{}", zone.id);
        }
        assert_eq!(
            PLACES.len(),
            ZONES.len(),
            "a place for a city that is not on the list"
        );
    }

    #[test]
    fn the_longest_day_in_london_runs_from_a_quarter_to_five_to_twenty_past_nine() {
        // Published for 21 June 2026: sunrise 04:43, sunset 21:21, British
        // Summer Time, which is an hour ahead of Greenwich.
        let midnight = day_2026(6, 21);
        let (rise, set) = sun_at("Europe/London", midnight + 12 * 3600);
        assert!(
            within(rise, midnight + 3 * 3600 + 43 * 60, 4),
            "rise {}",
            (rise - midnight) / 60
        );
        assert!(
            within(set, midnight + 20 * 3600 + 21 * 60, 4),
            "set {}",
            (set - midnight) / 60
        );
    }

    #[test]
    fn day_and_night_are_equal_in_new_york_at_the_march_equinox() {
        // Published for 20 March 2026: sunrise 06:59, sunset 19:08, Eastern
        // Daylight Time, four hours behind Greenwich.
        let midnight = day_2026(3, 20);
        let (rise, set) = sun_at("America/New_York", midnight + 17 * 3600);
        assert!(
            within(rise, midnight + 10 * 3600 + 59 * 60, 4),
            "rise {}",
            (rise - midnight) / 60
        );
        assert!(
            within(set, midnight + 23 * 3600 + 8 * 60, 4),
            "set {}",
            (set - midnight) / 60
        );
    }

    #[test]
    fn the_southern_summer_is_long_where_the_northern_winter_is_short() {
        // Published for 21 December 2026 in Sydney: sunrise 05:41, sunset
        // 20:05, eleven hours ahead of Greenwich.
        let midnight = day_2026(12, 21);
        let (rise, set) = sun_at("Australia/Sydney", midnight + 3600);
        assert!(
            within(rise, midnight - 24 * 3600 + 18 * 3600 + 41 * 60, 4),
            "rise {}",
            (rise - midnight) / 60
        );
        assert!(
            within(set, midnight + 9 * 3600 + 5 * 60, 4),
            "set {}",
            (set - midnight) / 60
        );

        let (rise, set) = sun_at("Europe/Stockholm", midnight + 11 * 3600);
        assert!(
            set - rise < 7 * 3600,
            "a Stockholm midwinter day is about six hours"
        );
    }

    #[test]
    fn inside_the_polar_circle_the_sun_stays_up_all_summer_and_down_all_winter() {
        let far_north = Place {
            latitude: 780,
            longitude: 150,
        };
        assert_eq!(daylight(day_2026(6, 21), far_north), Daylight::AllDay);
        assert_eq!(daylight(day_2026(12, 21), far_north), Daylight::AllNight);
        assert_eq!(night(None, 0, 0), Night::BY_THE_CLOCK);
    }

    #[test]
    fn a_night_holds_from_its_evening_through_midnight_to_its_morning() {
        let night = Night::BY_THE_CLOCK;
        assert!(!night.holds(18 * 60 + 59));
        assert!(night.holds(19 * 60));
        assert!(night.holds(0));
        assert!(night.holds(6 * 60 + 59));
        assert!(!night.holds(7 * 60));
        assert!(Night::ALWAYS.holds(12 * 60));
        assert!(!Night::NEVER.holds(0));
        let after_midnight = Night {
            from: 30,
            until: 150,
        };
        assert!(!after_midnight.holds(23 * 60));
        assert!(after_midnight.holds(60));
    }

    #[test]
    fn the_night_in_a_picked_city_is_told_on_the_reader_s_own_clock() {
        // Kolkata, five and a half hours ahead, in the middle of December:
        // the sun sets a little before five and rises a little after six.
        let kolkata = find("Asia/Kolkata").unwrap();
        let now = day_2026(12, 13) + 14 * 3600;
        let night = night(Some(kolkata), now, 330);
        assert!(
            (16 * 60 + 40..=17 * 60 + 5).contains(&night.from),
            "from {}",
            night.from
        );
        assert!(
            (6 * 60..=6 * 60 + 25).contains(&night.until),
            "until {}",
            night.until
        );
        assert!(night.is_the_suns());
        assert!(
            night.holds(minute_of_day(now, 330)),
            "19:30 in Kolkata is after sunset"
        );
    }
}
