//! A date and a time of day at the place on the chart.
//!
//! Kept as minutes since the start of 1970 on the wall clock there, because
//! that is what the owner sets and reads. The clock's distance from Greenwich
//! is applied only when the sky is worked out.

/// Minutes in a day.
pub const DAY: i64 = 1_440;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The first and last years offered. The planets' elements are published for
/// 1800 to 2050, and a chart that kept going would be quietly wrong.
pub const YEARS: (i64, i64) = (1900, 2050);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Moment(i64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Civil {
    pub year: i64,
    pub month: i64,
    pub day: i64,
    pub hour: i64,
    pub minute: i64,
}

impl Moment {
    pub fn from_minutes(minutes: i64) -> Self {
        let first = days_since_1970(YEARS.0, 1, 1) * DAY;
        let last = days_since_1970(YEARS.1 + 1, 1, 1) * DAY - 1;
        Self(minutes.clamp(first, last))
    }

    pub fn from_civil(civil: Civil) -> Self {
        let month = civil.month.clamp(1, 12);
        let day = civil.day.clamp(1, month_length(civil.year, month));
        Self::from_minutes(
            days_since_1970(civil.year, month, day) * DAY + civil.hour * 60 + civil.minute,
        )
    }

    pub const fn minutes(self) -> i64 {
        self.0
    }

    pub fn moved(self, minutes: i64) -> Self {
        Self::from_minutes(self.0.saturating_add(minutes))
    }

    /// The same time of day some months on, on the last day of a month too
    /// short to hold it.
    pub fn moved_months(self, months: i64) -> Self {
        let civil = self.civil();
        let count = civil.year * 12 + civil.month - 1 + months;
        if !(YEARS.0 * 12..(YEARS.1 + 1) * 12).contains(&count) {
            return self;
        }
        Self::from_civil(Civil {
            year: count.div_euclid(12),
            month: count.rem_euclid(12) + 1,
            ..civil
        })
    }

    pub fn civil(self) -> Civil {
        let (year, month, day) = civil_day(self.0.div_euclid(DAY));
        let within = self.0.rem_euclid(DAY);
        Civil {
            year,
            month,
            day,
            hour: within / 60,
            minute: within % 60,
        }
    }

    /// "21:00", or "9:00 PM".
    pub fn time(self) -> String {
        clock_time(self.0)
    }

    /// "25 Dec 2026".
    pub fn date(self) -> String {
        let civil = self.civil();
        format!("{} {} {}", civil.day, month_name(civil.month), civil.year)
    }

    /// Noon before the night this moment belongs to: the same day's from noon
    /// on, and the day before's until then.
    pub fn noon_before(self) -> Self {
        Self((self.0 - DAY / 2).div_euclid(DAY) * DAY + DAY / 2)
    }

    /// The astronomers' running count of days, given how many minutes the
    /// clock there is ahead of Greenwich.
    pub fn julian_day(self, ahead: i16) -> f64 {
        2_440_587.5 + (self.0 - i64::from(ahead)) as f64 / DAY as f64
    }
}

/// The time of day of a count of minutes, as the owner has times written.
pub fn clock_time(minutes: i64) -> String {
    let within = minutes.rem_euclid(DAY);
    let part = |value: i64| u8::try_from(value).unwrap_or(0);
    kobo_sdk::clock::reader_time_format().time(part(within / 60), part(within % 60))
}

pub fn month_name(month: i64) -> &'static str {
    let slot = usize::try_from(month - 1).unwrap_or(0).min(11);
    MONTHS[slot]
}

pub fn month_length(year: i64, month: i64) -> i64 {
    let next = if month >= 12 {
        days_since_1970(year + 1, 1, 1)
    } else {
        days_since_1970(year, month + 1, 1)
    };
    next - days_since_1970(year, month, 1)
}

/// Days from 1 January 1970 to a date of the Gregorian calendar.
///
/// Counts from March, so that the leap day is the last of its year and the
/// months before it all have their usual lengths.
fn days_since_1970(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let from_march = (month + 9) % 12;
    let day_of_year = (153 * from_march + 2) / 5 + day - 1;
    year * 365 + year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400) + day_of_year
        - 719_468
}

fn civil_day(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let from_march = (5 * of_year + 2) / 153;
    let day = of_year - (153 * from_march + 2) / 5 + 1;
    let month = (from_march + 2) % 12 + 1;
    let year = era * 400 + year_of_era + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> Moment {
        Moment::from_civil(Civil {
            year,
            month,
            day,
            hour,
            minute,
        })
    }

    #[test]
    fn every_day_offered_survives_being_counted_and_read_back() {
        let first = at(1900, 1, 1, 0, 0);
        let last = at(2050, 12, 31, 0, 0);
        let mut day = first;
        let mut before = 0;
        while day < last {
            let civil = day.civil();
            assert_eq!(Moment::from_civil(civil), day);
            let stamp = civil.year * 10_000 + civil.month * 100 + civil.day;
            assert!(stamp > before, "{} came after {before}", day.date());
            before = stamp;
            day = day.moved(DAY);
        }
        assert_eq!(before, 20_501_230);
        assert_eq!(at(1970, 1, 1, 0, 0).minutes(), 0);
        assert_eq!(at(2000, 2, 29, 0, 0).minutes(), 11_016 * DAY);
    }

    #[test]
    fn a_month_too_short_for_the_day_ends_on_its_last_day() {
        let end = at(2027, 1, 31, 21, 0);
        assert_eq!(end.moved_months(1).date(), "28 Feb 2027");
        assert_eq!(end.moved_months(13).date(), "29 Feb 2028");
        assert_eq!(end.moved_months(-1).date(), "31 Dec 2026");
        assert_eq!(end.moved_months(1).time(), "21:00");
    }

    #[test]
    fn the_years_stop_where_the_planets_elements_do() {
        assert_eq!(at(2050, 12, 31, 23, 30).moved(60).date(), "31 Dec 2050");
        assert_eq!(at(1900, 1, 1, 0, 30).moved(-60).date(), "1 Jan 1900");
        assert_eq!(at(2050, 6, 1, 0, 0).moved_months(12).date(), "1 Jun 2050");
    }

    #[test]
    fn a_time_is_written_the_way_the_owner_chose() {
        use kobo_sdk::clock::{learn_time_format, TimeFormat};
        learn_time_format(TimeFormat::Hours12);
        assert_eq!(clock_time(21 * 60), "9:00 PM");
        learn_time_format(TimeFormat::Hours24);
        assert_eq!(clock_time(21 * 60), "21:00");
    }

    #[test]
    fn the_small_hours_belong_to_the_night_before() {
        assert_eq!(
            at(2026, 12, 26, 3, 0).noon_before(),
            at(2026, 12, 25, 12, 0)
        );
        assert_eq!(
            at(2026, 12, 25, 21, 0).noon_before(),
            at(2026, 12, 25, 12, 0)
        );
        assert_eq!(
            at(2026, 12, 25, 12, 0).noon_before(),
            at(2026, 12, 25, 12, 0)
        );
    }

    #[test]
    fn the_julian_day_takes_the_clocks_offset_away() {
        // Noon at Greenwich on 1 January 2000 is the epoch itself.
        assert!((at(2000, 1, 1, 17, 30).julian_day(330) - 2_451_545.0).abs() < 1e-9);
    }
}
