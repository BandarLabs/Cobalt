//! Days and times of the common calendar, and rounding.

use crate::builtins::intl::Mode;
use std::cmp::Ordering;

/// Nanoseconds in a day.
pub const DAY: i64 = 86_400_000_000_000;
/// The furthest moment from 1970, on either side.
pub const LAST_MOMENT: i128 = 8_640_000_000_000_000_000_000;

/// A day of the common calendar. Months and days count from one.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Day {
    pub y: i64,
    pub m: i64,
    pub d: i64,
}

#[inline(never)]
pub fn is_leap(y: i64) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}
#[inline(never)]
pub fn month_len(y: i64, m: i64) -> i64 {
    match m {
        2 => 28 + i64::from(is_leap(y)),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// No year further away is worked with. Dates end long before.
const FURTHEST: i64 = 10_000_000;

impl Day {
    pub fn new(y: i64, m: i64, d: i64) -> Day {
        Day { y, m, d }
    }
    #[inline(never)]
    pub fn exists(&self) -> bool {
        (1..=12).contains(&self.m) && self.d >= 1 && self.d <= month_len(self.y, self.m)
    }
    /// Days since the first of 1970. A script may name any year; one that is
    /// past all limits counts as the furthest, which is past them as well.
    #[inline(never)]
    pub fn number(&self) -> i64 {
        // Years begin in March here, so that the leap day comes last.
        let y = self.y.clamp(-FURTHEST, FURTHEST) - i64::from(self.m <= 2);
        let era = y.div_euclid(400);
        let of_era = y - era * 400;
        let of_year = (153 * ((self.m + 9) % 12) + 2) / 5 + self.d - 1;
        era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
    }
    #[inline(never)]
    pub fn from_number(n: i64) -> Day {
        let n = n.clamp(-FURTHEST * 366, FURTHEST * 366) + 719_468;
        let era = n.div_euclid(146_097);
        let rest = n - era * 146_097;
        let of_era = (rest - rest / 1460 + rest / 36_524 - rest / 146_096) / 365;
        let of_year = rest - (365 * of_era + of_era / 4 - of_era / 100);
        let m = (5 * of_year + 2) / 153;
        let d = of_year - (153 * m + 2) / 5 + 1;
        let m = if m < 10 { m + 3 } else { m - 9 };
        Day::new(of_era + era * 400 + i64::from(m <= 2), m, d)
    }
    #[inline(never)]
    pub fn plus(&self, days: i64) -> Day {
        Day::from_number(self.number().saturating_add(days))
    }
    /// One for Monday to seven for Sunday.
    #[inline(never)]
    pub fn week_day(&self) -> i64 {
        (self.number() + 3).rem_euclid(7) + 1
    }
    pub fn of_year(&self) -> i64 {
        self.number() - Day::new(self.y, 1, 1).number() + 1
    }
    /// The week and the year it belongs to, which has most of its days.
    #[inline(never)]
    pub fn week(&self) -> (i64, i64) {
        // The Thursday of the week decides.
        let middle = self.plus(4 - self.week_day());
        ((middle.of_year() + 6) / 7, middle.y)
    }
    /// `ISODateWithinLimits`
    #[inline(never)]
    pub fn in_limits(&self) -> bool {
        self.y.abs() < 1_000_000 && (-100_000_001..=100_000_000).contains(&self.number())
    }
    /// `ISOYearMonthWithinLimits`
    pub fn month_in_limits(&self) -> bool {
        ((-271_821, 4)..=(275_760, 9)).contains(&(self.y, self.m))
    }
}

/// A day and the nanoseconds of it that have passed.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct DateTime {
    pub day: Day,
    pub time: i64,
}
impl DateTime {
    pub fn new(day: Day, time: i64) -> DateTime {
        DateTime { day, time }
    }
    /// The moment at which it is so late in UTC.
    #[inline(never)]
    pub fn nanos(&self) -> i128 {
        i128::from(self.day.number()) * i128::from(DAY) + i128::from(self.time)
    }
    #[inline(never)]
    pub fn from_nanos(n: i128) -> DateTime {
        let day = i128::from(DAY);
        DateTime {
            day: Day::from_number(n.div_euclid(day) as i64),
            time: n.rem_euclid(day) as i64,
        }
    }
    /// `ISODateTimeWithinLimits`
    #[inline(never)]
    pub fn in_limits(&self) -> bool {
        let limit = LAST_MOMENT + i128::from(DAY);
        self.nanos().abs() < limit
    }
}

/// A time of day from its hours, minutes, seconds and thousandths of each.
#[inline(never)]
pub fn time_of(parts: [i64; 6]) -> i64 {
    let sizes = [60, 60, 1000, 1000, 1000, 1];
    parts
        .iter()
        .zip(sizes)
        .fold(0, |sum, (n, size)| (sum + n) * size)
}
#[inline(never)]
pub fn parts_of(time: i64) -> [i64; 6] {
    let mut left = time;
    let mut out = [0; 6];
    for (i, size) in [1000, 1000, 1000, 60, 60, 24].into_iter().enumerate() {
        out[5 - i] = left % size;
        left /= size;
    }
    out
}

// ---- Rounding ----

/// Whether to go to the step further from nought: `past` compares the rest
/// with half a step, `even` says whether the nearer step is an even one.
#[inline(never)]
fn goes_up(mode: Mode, negative: bool, past: Ordering, even: bool) -> bool {
    let half = |tie: bool| past == Ordering::Greater || past == Ordering::Equal && tie;
    match mode {
        Mode::Ceil => !negative,
        Mode::Floor => negative,
        Mode::Expand => true,
        Mode::Trunc => false,
        Mode::HalfCeil => half(!negative),
        Mode::HalfFloor => half(negative),
        Mode::HalfExpand => half(true),
        Mode::HalfTrunc => half(false),
        Mode::HalfEven => half(!even),
    }
}

/// `RoundNumberToIncrement`, for a number given as `x` parts of a whole of
/// which `step` make one step. Gives the steps.
#[inline(never)]
pub fn steps(x: i128, step: i128, mode: Mode) -> i128 {
    let (n, step) = (x.unsigned_abs(), step.unsigned_abs());
    let (whole, rest) = (n / step, n % step);
    let up = rest != 0 && goes_up(mode, x < 0, (rest * 2).cmp(&step), whole % 2 == 0);
    let whole = (whole + u128::from(up)) as i128;
    if x < 0 {
        -whole
    } else {
        whole
    }
}
#[inline(never)]
pub fn round(x: i128, step: i128, mode: Mode) -> i128 {
    steps(x, step, mode) * step
}
/// `RoundNumberToIncrementAsIfPositive`: a moment before 1970 goes the same
/// way as one after it.
#[inline(never)]
pub fn round_moment(x: i128, step: i128, mode: Mode) -> i128 {
    let (whole, rest) = (x.div_euclid(step), x.rem_euclid(step));
    let even = whole.rem_euclid(2) == 0;
    let up = rest != 0 && goes_up(mode, false, (rest * 2).cmp(&step), even);
    (whole + i128::from(up)) * step
}
/// `NegateRoundingMode`
pub fn mirrored(mode: Mode) -> Mode {
    match mode {
        Mode::Ceil => Mode::Floor,
        Mode::Floor => Mode::Ceil,
        Mode::HalfCeil => Mode::HalfFloor,
        Mode::HalfFloor => Mode::HalfCeil,
        other => other,
    }
}

/// The number nearest to a fraction.
#[inline(never)]
pub fn ratio(over: i128, under: i128) -> f64 {
    let (n, d) = (over.unsigned_abs(), under.unsigned_abs());
    if n == 0 || d == 0 {
        return 0.0;
    }
    let (mut whole, mut rest) = (n / d, n % d);
    let mut scale = 1.0;
    // More digits than the result has, and whether there would be others.
    while whole < 1 << 60 && rest != 0 {
        rest *= 2;
        whole = whole * 2 + u128::from(rest >= d);
        if rest >= d {
            rest -= d;
        }
        scale *= 0.5;
    }
    let x = (whole | u128::from(rest != 0)) as f64 * scale;
    if (over < 0) == (under < 0) {
        x
    } else {
        -x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_counted_both_ways() {
        for n in [-100_000_001, -719_468, -1, 0, 59, 60, 11_016, 100_000_000] {
            assert_eq!(Day::from_number(n).number(), n);
        }
        assert_eq!(Day::from_number(0), Day::new(1970, 1, 1));
        assert_eq!(Day::new(2000, 2, 29).number(), 11_016);
        assert_eq!(Day::new(1970, 1, 1).week_day(), 4);
        assert_eq!(Day::new(2021, 1, 3).week(), (53, 2020));
        assert!(Day::new(-271_821, 4, 19).in_limits());
        assert!(!Day::new(-271_821, 4, 18).in_limits());
        assert!(Day::new(275_760, 9, 13).in_limits());
        assert!(!Day::new(275_760, 9, 14).in_limits());
    }

    #[test]
    fn years_past_all_limits_are_refused_in_every_calendar() {
        let mut vm = crate::Vm::new(crate::Limits::default());
        let script = "
            let made = 0;
            const refused = make => {
                try { make(); made++ } catch (e) { if (!(e instanceof RangeError)) throw e }
            };
            for (const far of [1e308, -1e308, 2 ** 63, 2 ** 53, 2 ** 31, 1e6, -1e6]) {
                refused(() => new Temporal.PlainDate(far, 1, 1));
                refused(() => new Temporal.PlainDateTime(far, 4, 2));
                refused(() => new Temporal.PlainYearMonth(far, 1));
                for (const calendar of ['gregory', 'hebrew', 'chinese', 'persian', 'coptic',
                    'indian', 'islamic-civil', 'islamic-umalqura', 'japanese']) {
                    const day = Temporal.PlainDate.from('2024-02-29').withCalendar(calendar);
                    refused(() => Temporal.PlainDate.from({ year: far, month: 1, day: 1, calendar }));
                    refused(() => day.with({ year: far }));
                    refused(() => day.add({ years: far }));
                    refused(() => day.add({ months: far * 20 }));
                    refused(() => day.add({ days: far * 1000 }));
                }
            }
            made";
        let made = vm.eval_script(script, "a").map(|v| v.as_num());
        assert_eq!(made.ok(), Some(Some(0.0)));
        // Of a day in any year only the month's length counts.
        let day = "Temporal.PlainMonthDay.from({ year: 1e15 + 5, month: 2, day: 29 }).day";
        let day = vm.eval_script(day, "a").map(|v| v.as_num());
        assert_eq!(day.ok(), Some(Some(28.0)));
    }

    #[test]
    fn rounding_knows_its_sides() {
        assert_eq!(round(-15, 10, Mode::HalfExpand), -20);
        assert_eq!(round(-15, 10, Mode::HalfCeil), -10);
        assert_eq!(round(25, 10, Mode::HalfEven), 20);
        assert_eq!(round_moment(-15, 10, Mode::HalfExpand), -10);
        assert_eq!(round_moment(-15, 10, Mode::Trunc), -20);
        assert_eq!(ratio(1, 3), 1.0 / 3.0);
        assert_eq!(ratio(-7, 2), -3.5);
        assert_eq!(
            ratio(816_000_000_000_001, 3_600_000_000_000),
            226.66666666666694
        );
    }
}
