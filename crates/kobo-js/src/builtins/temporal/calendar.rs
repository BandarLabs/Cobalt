//! The calendars: how each counts the days, and what adding a month means in
//! it.
//!
//! All of them answer the same few questions about years and months; adding
//! and comparing are written once on top of that.

use super::iso::{month_len, Day};
use super::tables::{CHINESE, CHINESE_FROM, DANGI, UMALQURA, UMALQURA_FROM};
use std::cmp::Ordering;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Cal {
    Iso,
    Buddhist,
    Chinese,
    Coptic,
    Dangi,
    Ethioaa,
    Ethiopic,
    Gregory,
    Hebrew,
    Indian,
    Civil,
    Tbla,
    Umalqura,
    Japanese,
    Persian,
    Roc,
}
const ALL: [(&str, Cal); 18] = [
    ("iso8601", Cal::Iso),
    ("buddhist", Cal::Buddhist),
    ("chinese", Cal::Chinese),
    ("coptic", Cal::Coptic),
    ("dangi", Cal::Dangi),
    ("ethioaa", Cal::Ethioaa),
    ("ethiopic", Cal::Ethiopic),
    ("gregory", Cal::Gregory),
    ("hebrew", Cal::Hebrew),
    ("indian", Cal::Indian),
    ("islamic-civil", Cal::Civil),
    ("islamic-tbla", Cal::Tbla),
    ("islamic-umalqura", Cal::Umalqura),
    ("japanese", Cal::Japanese),
    ("persian", Cal::Persian),
    ("roc", Cal::Roc),
    // Other names of the same.
    ("ethiopic-amete-alem", Cal::Ethioaa),
    ("islamicc", Cal::Civil),
];

/// A month's name that stays the same whether or not a leap month comes
/// before it: its number, and whether it is the leap month after that one.
pub type Code = (i64, bool);

/// A day as a calendar counts it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Date {
    pub year: i64,
    pub month: i64,
    pub day: i64,
}

/// The mean time between two new moons, in millionths of a day, and one of
/// them, for the years no table covers.
const MOON: i64 = 29_530_589;
const NEW_MOON: i64 = 7_084_678;
/// The mean year, and the day in 1970 on which the sun enters the sign that
/// the first Chinese month holds.
const SUN_YEAR: i64 = 365_242_190;
const RAIN: i64 = 49_300_000;

impl Cal {
    /// `CanonicalizeCalendar`
    #[inline(never)]
    pub fn find(name: &str) -> Option<Cal> {
        let known = ALL.iter().find(|c| c.0.eq_ignore_ascii_case(name));
        known.map(|c| c.1)
    }
    #[inline(never)]
    pub fn id(self) -> &'static str {
        ALL[self as usize].0
    }
    pub fn has_eras(self) -> bool {
        !matches!(self, Cal::Iso | Cal::Chinese | Cal::Dangi)
    }
    /// What to add to a year of the common calendar, for the calendars that
    /// share its months.
    #[inline(never)]
    fn shift(self) -> Option<i64> {
        match self {
            Cal::Iso | Cal::Gregory | Cal::Japanese => Some(0),
            Cal::Buddhist => Some(543),
            Cal::Roc => Some(-1911),
            _ => None,
        }
    }

    // ---- What differs ----

    /// How many months were before this one, from any fixed point on.
    #[inline(never)]
    fn index(self, year: i64, month: i64) -> i64 {
        month - 1
            + match self {
                Cal::Coptic | Cal::Ethioaa | Cal::Ethiopic => year * 13,
                Cal::Hebrew => (235 * year - 234).div_euclid(19),
                Cal::Chinese | Cal::Dangi => moon_of(self.new_year(year)),
                _ => year * 12,
            }
    }
    /// The first day of a year.
    #[inline(never)]
    fn new_year(self, y: i64) -> i64 {
        match self {
            // Years of 365 days and a leap day at the end of each fourth.
            Cal::Coptic => -615_558 + 365 * (y - 1) + y.div_euclid(4),
            Cal::Ethiopic => Cal::Coptic.new_year(y - 276),
            Cal::Ethioaa => Cal::Coptic.new_year(y - 5776),
            Cal::Hebrew => hebrew_new_year(y),
            Cal::Indian => Day::new(y + 78, 3, 22 - leap_day(y)).number(),
            Cal::Civil => -492_148 + 354 * (y - 1) + (11 * y + 3).div_euclid(30),
            Cal::Tbla => Cal::Civil.new_year(y) - 1,
            Cal::Umalqura => {
                let own = umalqura(y).map_or(0, |bits| i64::from(bits >> 12) - 3);
                Cal::Civil.new_year(y) + own
            }
            Cal::Persian => persian_new_year(y),
            Cal::Chinese | Cal::Dangi => match self.known(y) {
                Some(bits) => Day::new(y, 1, 19).number() + i64::from(bits >> 17),
                None => new_moon(moon_of_spring(y)),
            },
            _ => Day::new(y - self.shift().unwrap_or(0), 1, 1).number(),
        }
    }
    /// The days of a year before a month.
    #[inline(never)]
    fn before(self, y: i64, month: i64) -> i64 {
        let n = month - 1;
        // Bits that say which months are long.
        let long = |bits: u32| {
            let own = bits & ((1 << n) - 1);
            29 * n + i64::from(own.count_ones())
        };
        match self {
            Cal::Coptic | Cal::Ethioaa | Cal::Ethiopic => 30 * n,
            Cal::Hebrew => {
                let len = hebrew_new_year(y + 1) - hebrew_new_year(y);
                let mut bits = 0b101_0101_0101;
                // The second and third month make the year fit.
                if len % 10 == 5 {
                    bits |= 0b10;
                } else if len % 10 == 3 {
                    bits &= !0b100;
                }
                if len > 360 {
                    bits = bits & 0b1_1111 | (bits & !0b1_1111) << 1 | 0b10_0000;
                }
                long(bits)
            }
            Cal::Indian if n == 0 => 0,
            Cal::Indian => 30 * n + leap_day(y) + (n - 1).min(5),
            Cal::Civil | Cal::Tbla => 29 * n + month / 2,
            Cal::Umalqura => match umalqura(y) {
                Some(bits) => long(u32::from(bits) & 0xFFF),
                None => 29 * n + month / 2,
            },
            Cal::Persian => 30 * n + n.min(6),
            Cal::Chinese | Cal::Dangi => match self.known(y) {
                Some(bits) => long(bits & 0x1FFF),
                None => {
                    let first = moon_of_spring(y);
                    new_moon(first + n) - new_moon(first)
                }
            },
            _ => (1..month)
                .map(|m| month_len(y - self.shift().unwrap_or(0), m))
                .sum(),
        }
    }
    /// The month that is the leap month of a year, if it has one.
    #[inline(never)]
    fn leap_month(self, y: i64) -> Option<i64> {
        match self {
            Cal::Hebrew => (self.months(y) == 13).then_some(6),
            Cal::Chinese | Cal::Dangi => match self.known(y) {
                Some(bits) => Some(i64::from(bits >> 13 & 15) + 1).filter(|m| *m > 1),
                None if self.months(y) == 13 => {
                    // The first in which the sun enters no sign.
                    let first = moon_of_spring(y);
                    let enters = |k: i64| {
                        (RAIN * 12 + (12 * (y - 1970) + k) * SUN_YEAR).div_euclid(12_000_000)
                    };
                    let found = (1..13).find(|k| new_moon(first + k + 1) <= enters(*k));
                    Some(found.unwrap_or(12) + 1)
                }
                None => None,
            },
            _ => None,
        }
    }
    /// What the table says about a Chinese or Korean year.
    #[inline(never)]
    fn known(self, y: i64) -> Option<u32> {
        let own = || DANGI.iter().find(|e| i64::from(e.0) == y).map(|e| e.1);
        let at = usize::try_from(y - CHINESE_FROM).ok()?;
        let usual = CHINESE.get(at).copied()?;
        Some(if self == Cal::Dangi {
            own().unwrap_or(usual)
        } else {
            usual
        })
    }

    // ---- What follows from it ----

    #[inline(never)]
    pub fn months(self, year: i64) -> i64 {
        self.index(year + 1, 1) - self.index(year, 1)
    }
    #[inline(never)]
    fn first_of(self, year: i64, month: i64) -> i64 {
        self.new_year(year) + self.before(year, month)
    }
    #[inline(never)]
    pub fn month_days(self, year: i64, month: i64) -> i64 {
        let next = if month < self.months(year) {
            self.first_of(year, month + 1)
        } else {
            self.new_year(year + 1)
        };
        next - self.first_of(year, month)
    }
    #[inline(never)]
    pub fn year_days(self, year: i64) -> i64 {
        self.new_year(year + 1) - self.new_year(year)
    }
    #[inline(never)]
    pub fn is_leap(self, year: i64) -> bool {
        match self {
            Cal::Chinese | Cal::Dangi | Cal::Hebrew => self.months(year) == 13,
            Cal::Civil | Cal::Tbla | Cal::Umalqura => self.year_days(year) == 355,
            _ => self.year_days(year) == 366,
        }
    }
    /// The month with an index.
    #[inline(never)]
    fn month_at(self, index: i64) -> (i64, i64) {
        let mut year = match self {
            Cal::Coptic | Cal::Ethioaa | Cal::Ethiopic => index.div_euclid(13),
            Cal::Hebrew => (index * 19 + 234).div_euclid(235),
            Cal::Chinese | Cal::Dangi => 1970 + (index * 19).div_euclid(235),
            _ => index.div_euclid(12),
        };
        while self.index(year, 1) > index {
            year -= 1;
        }
        while self.index(year + 1, 1) <= index {
            year += 1;
        }
        (year, index - self.index(year, 1) + 1)
    }
    #[inline(never)]
    pub fn split(self, day: &Day) -> Date {
        if let Some(shift) = self.shift() {
            return Date {
                year: day.y + shift,
                month: day.m,
                day: day.d,
            };
        }
        let n = day.number();
        // The mean length of a year in hundredths of a day is enough to come
        // near.
        let mean = match self {
            Cal::Civil | Cal::Tbla | Cal::Umalqura => 35_437,
            _ => 36_525,
        };
        let mut year = 1970 + ((n - self.new_year(1970)) * 100).div_euclid(mean);
        while self.new_year(year) > n {
            year -= 1;
        }
        while self.new_year(year + 1) <= n {
            year += 1;
        }
        let left = n - self.new_year(year);
        let months = 1..=self.months(year);
        let month = months.rev().find(|m| self.before(year, *m) <= left);
        let month = month.unwrap_or(1);
        Date {
            year,
            month,
            day: left - self.before(year, month) + 1,
        }
    }
    #[inline(never)]
    pub fn join(self, d: &Date) -> Day {
        match self.shift() {
            Some(shift) => Day::new(d.year - shift, d.month, d.day),
            None => Day::from_number(self.first_of(d.year, d.month) + d.day - 1),
        }
    }
    #[inline(never)]
    pub fn code(self, year: i64, month: i64) -> Code {
        match self.leap_month(year) {
            Some(leap) if month >= leap => (month - 1, month == leap),
            _ => (month, false),
        }
    }
    /// Whether any year has a month of this name.
    #[inline(never)]
    pub fn has_code(self, code: Code) -> bool {
        match self {
            Cal::Coptic | Cal::Ethioaa | Cal::Ethiopic => (1..=13).contains(&code.0) && !code.1,
            Cal::Hebrew if code.1 => code.0 == 5,
            Cal::Chinese | Cal::Dangi => (1..=12).contains(&code.0),
            _ => (1..=12).contains(&code.0) && !code.1,
        }
    }
    /// Which month of the year has this name.
    #[inline(never)]
    pub fn month_named(self, year: i64, code: Code) -> Option<i64> {
        match self.leap_month(year) {
            Some(leap) if code.1 => (code.0 + 1 == leap).then_some(leap),
            Some(leap) if code.0 >= leap => Some(code.0 + 1),
            _ => (!code.1).then_some(code.0),
        }
    }
    /// The same, or the month that stands in for a leap month the year lacks.
    #[inline(never)]
    pub fn month_near(self, year: i64, code: Code) -> i64 {
        // The Hebrew one is a part of the month after it, the Chinese ones of
        // the month before.
        let instead = code.0 + i64::from(self == Cal::Hebrew);
        self.month_named(year, code)
            .or_else(|| self.month_named(year, (instead, false)))
            .unwrap_or(1)
    }

    // ---- Adding and comparing ----

    /// `CalendarDateAdd`. Nothing if a day that is not there is refused.
    #[inline(never)]
    pub fn add(self, from: &Day, by: &[i64; 4], reject: bool) -> Option<Day> {
        let mut day = *from;
        // More than there are between the first date and the last.
        if by[0].unsigned_abs() > 1_000_000 || by[1].unsigned_abs() > 10_000_000 {
            return None;
        }
        if by[0] != 0 || by[1] != 0 {
            let d = self.split(from);
            let year = d.year + by[0];
            let code = self.code(d.year, d.month);
            let month = match self.month_named(year, code) {
                None if reject => return None,
                _ => self.month_near(year, code),
            };
            let (year, month) = self.month_at(self.index(year, month) + by[1]);
            let len = self.month_days(year, month);
            if reject && d.day > len {
                return None;
            }
            day = self.join(&Date {
                year,
                month,
                day: d.day.min(len),
            });
        }
        Some(day.plus(by[2] * 7 + by[3])).filter(Day::in_limits)
    }

    /// `CalendarDateUntil`: years, months, weeks and days, of which only those
    /// up to `largest` are used.
    #[inline(never)]
    pub fn until(self, from: &Day, to: &Day, largest: usize) -> [i64; 4] {
        let sign = match from.cmp(to) {
            Ordering::Equal => return [0; 4],
            Ordering::Less => 1,
            Ordering::Greater => -1,
        };
        let mut out = [0; 4];
        let mut start = *from;
        if largest < 2 {
            let (a, b) = (self.split(from), self.split(to));
            let code = self.code(a.year, a.month);
            let end = self.code(b.year, b.month);
            let past = |x: (i64, i64, i64), y: (i64, i64, i64)| {
                x.cmp(&y)
                    == (if sign > 0 {
                        Ordering::Greater
                    } else {
                        Ordering::Less
                    })
            };
            // Whether so many years and months go beyond the end.
            let beyond = |years: i64, months: i64| {
                let year = a.year + years;
                if year != b.year {
                    if (year > b.year) == (sign > 0) {
                        return true;
                    }
                } else if past(
                    (code.0, i64::from(code.1), a.day),
                    (end.0, i64::from(end.1), b.day),
                ) {
                    return true;
                }
                let index = self.index(year, self.month_near(year, code)) + months;
                let (y, m) = self.month_at(index);
                past((y, m, a.day), (b.year, b.month, b.day))
            };
            let mut step = |mut n: i64, test: &dyn Fn(i64) -> bool, place: usize| {
                // The first guess is never beyond, and hardly ever far away.
                n = if n * sign > 0 { n - sign } else { 0 };
                while n != 0 && test(n) {
                    n -= sign;
                }
                while !test(n + sign) {
                    n += sign;
                }
                out[place] = n;
                n
            };
            let mut years = 0;
            if largest == 0 {
                years = step(b.year - a.year, &|n| beyond(n, 0), 0);
            }
            let year = a.year + years;
            let index = self.index(year, self.month_near(year, code));
            step(
                self.index(b.year, b.month) - index,
                &|n| beyond(years, n),
                1,
            );
            start = self.add(from, &out, false).unwrap_or(*from);
        }
        let mut days = to.number() - start.number();
        if largest == 2 {
            out[2] = days / 7;
            days %= 7;
        }
        out[3] = days;
        out
    }

    // ---- Eras ----

    /// The era of a day and the year in it.
    #[inline(never)]
    pub fn era(self, day: &Day, year: i64) -> Option<(&'static str, i64)> {
        let both = |after, before| {
            if year > 0 {
                (after, year)
            } else {
                (before, 1 - year)
            }
        };
        Some(match self {
            Cal::Iso | Cal::Chinese | Cal::Dangi => return None,
            Cal::Gregory => both("ce", "bce"),
            Cal::Japanese => JAPAN
                .iter()
                .find(|e| (day.y, day.m, day.d) >= e.1)
                .map_or_else(|| both("ce", "bce"), |e| (e.0, year - e.1 .0 + e.2)),
            Cal::Roc => both("roc", "broc"),
            Cal::Buddhist => ("be", year),
            Cal::Ethiopic if year < 1 => ("aa", year + 5500),
            Cal::Ethioaa => ("aa", year),
            Cal::Coptic | Cal::Ethiopic | Cal::Hebrew => ("am", year),
            Cal::Indian => ("shaka", year),
            Cal::Persian => ("ap", year),
            Cal::Civil | Cal::Tbla | Cal::Umalqura => both("ah", "bh"),
        })
    }
    /// The year without an era.
    pub fn year_of_era(self, era: &str, n: i64) -> Option<i64> {
        Some(match (self, era) {
            (Cal::Gregory | Cal::Japanese, "ce" | "ad") => n,
            (Cal::Gregory | Cal::Japanese, "bce" | "bc") => 1 - n,
            (Cal::Japanese, _) => {
                let e = JAPAN.iter().find(|e| e.0 == era)?;
                n - e.2 + e.1 .0
            }
            (Cal::Roc, "roc") | (Cal::Buddhist, "be") => n,
            (Cal::Roc, "broc") => 1 - n,
            (Cal::Ethiopic, "aa") => n - 5500,
            (Cal::Ethioaa, "aa")
            | (Cal::Coptic | Cal::Ethiopic | Cal::Hebrew, "am")
            | (Cal::Indian, "shaka")
            | (Cal::Persian, "ap")
            | (Cal::Civil | Cal::Tbla | Cal::Umalqura, "ah") => n,
            (Cal::Civil | Cal::Tbla | Cal::Umalqura, "bh") => 1 - n,
            _ => return None,
        })
    }
}

/// The Japanese eras, the first day of each and the year it was then. Before
/// 1873 the months were others, so the years up to there have none.
const JAPAN: [(&str, (i64, i64, i64), i64); 5] = [
    ("reiwa", (2019, 5, 1), 1),
    ("heisei", (1989, 1, 8), 1),
    ("showa", (1926, 12, 25), 1),
    ("taisho", (1912, 7, 30), 1),
    ("meiji", (1873, 1, 1), 6),
];

/// One if the Indian year has a leap day.
#[inline(never)]
fn leap_day(y: i64) -> i64 {
    i64::from(super::iso::is_leap(y + 78))
}
#[inline(never)]
fn umalqura(y: i64) -> Option<u16> {
    let at = usize::try_from(y - UMALQURA_FROM).ok()?;
    UMALQURA.get(at).copied()
}

#[inline(never)]
fn hebrew_new_year(y: i64) -> i64 {
    // The first day by the moon alone, which is then moved so that no feast
    // falls on a day it may not.
    let by_moon = |y: i64| {
        let months = (235 * y - 234).div_euclid(19);
        let parts = 12_084 + 13_753 * months;
        let day = 29 * months + parts.div_euclid(25_920);
        day + i64::from((3 * (day + 1)).rem_euclid(7) < 3)
    };
    let (last, this, next) = (by_moon(y - 1), by_moon(y), by_moon(y + 1));
    let more = if next - this == 356 {
        2
    } else {
        i64::from(this - last == 382)
    };
    this + more - 2_092_590
}

/// Years that have a leap day by the rule of 33 years, and in the sky do not.
#[rustfmt::skip]
const NOT_LEAP: [u16; 78] = [
    1502, 1601, 1634, 1667, 1700, 1733, 1766, 1799, 1832, 1865, 1898, 1931, 1964, 1997,
    2030, 2059, 2063, 2096, 2129, 2158, 2162, 2191, 2195, 2224, 2228, 2257, 2261, 2290,
    2294, 2323, 2327, 2356, 2360, 2389, 2393, 2422, 2426, 2455, 2459, 2488, 2492, 2521,
    2525, 2554, 2558, 2587, 2591, 2620, 2624, 2653, 2657, 2686, 2690, 2719, 2723, 2748,
    2752, 2756, 2781, 2785, 2789, 2818, 2822, 2847, 2851, 2855, 2880, 2884, 2888, 2913,
    2917, 2921, 2946, 2950, 2954, 2979, 2983, 2987,
];

fn persian_new_year(y: i64) -> i64 {
    let early = NOT_LEAP.iter().any(|n| i64::from(*n) == y - 1);
    -492_268 + 365 * (y - 1) + (8 * y + 21).div_euclid(33) - i64::from(early)
}

/// The day of a new moon by its number, on the average.
#[inline(never)]
fn new_moon(k: i64) -> i64 {
    (NEW_MOON + k * MOON).div_euclid(1_000_000)
}
/// The new moon nearest to a day.
#[inline(never)]
fn moon_of(day: i64) -> i64 {
    (day * 1_000_000 + 500_000 - NEW_MOON + MOON / 2).div_euclid(MOON)
}
/// The number of the new moon a Chinese year begins with: the last before the
/// sun enters the first sign.
#[inline(never)]
fn moon_of_spring(y: i64) -> i64 {
    let rain = (RAIN + (y - 1970) * SUN_YEAR).div_euclid(1_000_000);
    let near = moon_of(rain);
    if new_moon(near) > rain {
        near - 1
    } else if new_moon(near + 1) <= rain {
        near + 1
    } else {
        near
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_calendar_finds_its_days_again() {
        for (_, cal) in ALL {
            for i in -400..400 {
                let day = Day::from_number(i * 24_917);
                let d = cal.split(&day);
                assert_eq!(cal.join(&d), day, "{cal:?} {day:?} {d:?}");
                assert!((1..=cal.month_days(d.year, d.month)).contains(&d.day));
                let code = cal.code(d.year, d.month);
                assert_eq!(
                    cal.month_named(d.year, code),
                    Some(d.month),
                    "{cal:?} {d:?}"
                );
                let index = cal.index(d.year, d.month);
                assert_eq!(cal.month_at(index), (d.year, d.month), "{cal:?}");
            }
        }
    }

    #[test]
    fn known_days_have_their_known_names() {
        let read = |cal: Cal, y, m, d| {
            let x = cal.split(&Day::new(y, m, d));
            (x.year, x.month, x.day)
        };
        assert_eq!(read(Cal::Hebrew, 2024, 10, 3), (5785, 1, 1));
        assert_eq!(read(Cal::Hebrew, 2024, 3, 24), (5784, 7, 14));
        assert_eq!(read(Cal::Chinese, 2024, 2, 10), (2024, 1, 1));
        assert_eq!(read(Cal::Chinese, 2023, 3, 22), (2023, 3, 1));
        assert_eq!(Cal::Chinese.code(2023, 3), (2, true));
        assert_eq!(read(Cal::Persian, 2024, 3, 20), (1403, 1, 1));
        assert_eq!(read(Cal::Coptic, 2023, 9, 12), (1740, 1, 1));
        assert_eq!(read(Cal::Ethiopic, 2023, 9, 12), (2016, 1, 1));
        assert_eq!(read(Cal::Indian, 2024, 3, 21), (1946, 1, 1));
        assert_eq!(read(Cal::Umalqura, 2024, 7, 7), (1446, 1, 1));
    }

    #[test]
    fn years_and_months_between_two_days() {
        let until = |a, b, largest| Cal::Iso.until(&a, &b, largest);
        let (a, b) = (Day::new(2020, 1, 31), Day::new(2021, 3, 1));
        assert_eq!(until(a, b, 0), [1, 1, 0, 1]);
        assert_eq!(until(a, b, 1), [0, 13, 0, 1]);
        assert_eq!(until(b, a, 0), [-1, -1, 0, -1]);
        assert_eq!(until(a, b, 2), [0, 0, 56, 3]);
        let leap = Day::new(2020, 2, 29);
        assert_eq!(
            Cal::Iso.add(&leap, &[1, 0, 0, 0], false),
            Some(Day::new(2021, 2, 28))
        );
        assert_eq!(Cal::Iso.add(&leap, &[1, 0, 0, 0], true), None);
    }
}
