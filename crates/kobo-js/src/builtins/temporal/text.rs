//! Dates and times as they are written: `2020-02-29T12:00+01:00[Europe/Oslo]`.

use super::iso::{parts_of, time_of, DateTime, Day};

/// What a text says.
#[derive(Clone, Debug, Default)]
pub struct Parsed {
    pub day: Option<Day>,
    pub time: Option<i64>,
    /// `Z`: a moment, and not a time in UTC.
    pub z: bool,
    /// The distance from UTC in nanoseconds, and whether seconds were given.
    pub offset: Option<(i64, bool)>,
    pub zone: Option<String>,
    pub calendar: Option<String>,
}
impl Parsed {
    #[inline(never)]
    pub fn at(&self) -> Option<DateTime> {
        Some(DateTime::new(self.day?, self.time.unwrap_or(0)))
    }
    #[inline(never)]
    pub fn calendar_or_iso(&self) -> &str {
        self.calendar.as_deref().unwrap_or("iso8601")
    }
}

struct Reader<'a> {
    text: &'a [u8],
}
impl Reader<'_> {
    #[inline(never)]
    fn eat(&mut self, any: &[u8]) -> Option<u8> {
        let b = *self.text.first().filter(|b| any.contains(b))?;
        self.text = &self.text[1..];
        Some(b)
    }
    #[inline(never)]
    fn digits(&mut self, n: usize) -> Option<i64> {
        let (head, rest) = self.text.split_at_checked(n)?;
        let mut sum = 0;
        for b in head {
            if !b.is_ascii_digit() {
                return None;
            }
            sum = sum * 10 + i64::from(b - b'0');
        }
        self.text = rest;
        Some(sum)
    }
    #[inline(never)]
    fn below(&mut self, limit: i64) -> Option<i64> {
        self.digits(2).filter(|n| *n < limit)
    }
    #[inline(never)]
    fn year(&mut self) -> Option<i64> {
        let Some(sign) = self.eat(b"+-") else {
            return self.digits(4);
        };
        let y = self.digits(6)?;
        match (sign, y) {
            (b'-', 0) => None,
            (b'-', _) => Some(-y),
            _ => Some(y),
        }
    }
    #[inline(never)]
    fn date(&mut self) -> Option<Day> {
        let y = self.year()?;
        let dash = self.eat(b"-").is_some();
        let m = self.digits(2)?;
        if dash != self.eat(b"-").is_some() {
            return None;
        }
        let day = Day::new(y, m, self.digits(2)?);
        day.exists().then_some(day)
    }
    /// Hours, minutes, seconds and a fraction; and whether there were seconds.
    #[inline(never)]
    fn time(&mut self) -> Option<(i64, bool)> {
        let hour = self.below(24)?;
        let colon = self.eat(b":").is_some();
        let more = |r: &Self| r.text.first().is_some_and(u8::is_ascii_digit);
        if !colon && !more(self) {
            return Some((time_of([hour, 0, 0, 0, 0, 0]), false));
        }
        let minute = self.below(60)?;
        let start = self.text;
        if self.eat(b":").is_some() != colon || !more(self) {
            self.text = start;
            return Some((time_of([hour, minute, 0, 0, 0, 0]), false));
        }
        // A leap second is read as the one before it.
        let second = self.below(61)?.min(59);
        let mut time = time_of([hour, minute, second, 0, 0, 0]);
        if self.eat(b".,").is_some() {
            let n = self.text.iter().take_while(|b| b.is_ascii_digit()).count();
            if n > 9 {
                return None;
            }
            time += self.digits(n).filter(|_| n > 0)? * 10_i64.pow(9 - n as u32);
        }
        Some((time, true))
    }
    #[inline(never)]
    fn offset(&mut self) -> Option<(i64, bool)> {
        let sign = self.eat(b"+-")?;
        let (n, seconds) = self.time()?;
        Some((if sign == b'-' { -n } else { n }, seconds))
    }
    /// A time with what may follow it.
    #[inline(never)]
    fn time_and_offset(&mut self, out: &mut Parsed) -> Option<()> {
        out.time = Some(self.time()?.0);
        if self.eat(b"Zz").is_some() {
            out.z = true;
        } else if matches!(self.text.first(), Some(b'+' | b'-')) {
            out.offset = Some(self.offset()?);
        }
        Some(())
    }
    /// `[Europe/Oslo][u-ca=iso8601]` and so on, up to the end.
    #[inline(never)]
    fn annotations(mut self, out: &mut Parsed) -> Option<()> {
        let mut first = true;
        let (mut calendars, mut strict) = (0, false);
        while !self.text.is_empty() {
            self.eat(b"[")?;
            let critical = self.eat(b"!").is_some();
            let end = self.text.iter().position(|b| *b == b']')?;
            let word = std::str::from_utf8(&self.text[..end]).ok()?;
            self.text = &self.text[end + 1..];
            if let Some((key, value)) = word.split_once('=') {
                if !is_key(key) || !value.split('-').all(is_plain) {
                    return None;
                }
                if key == "u-ca" {
                    calendars += 1;
                    strict |= critical;
                    out.calendar.get_or_insert_with(|| value.to_owned());
                } else if critical {
                    return None;
                }
            } else if first && is_zone(word) {
                out.zone = Some(word.to_owned());
            } else {
                return None;
            }
            first = false;
        }
        (calendars < 2 || !strict).then_some(())
    }
}

fn is_plain(word: &str) -> bool {
    !word.is_empty() && word.bytes().all(|b| b.is_ascii_alphanumeric())
}
#[inline(never)]
fn is_key(key: &str) -> bool {
    let low = |b: u8| b.is_ascii_lowercase() || b == b'_';
    key.bytes().next().is_some_and(low)
        && key
            .bytes()
            .all(|b| low(b) || b.is_ascii_digit() || b == b'-')
}
/// Whether a text has the form of a time zone's name or distance.
#[inline(never)]
pub fn is_zone(word: &str) -> bool {
    let first = |b: u8| b.is_ascii_alphabetic() || matches!(b, b'.' | b'_');
    let part = |part: &str| {
        part.bytes().next().is_some_and(first)
            && part
                .bytes()
                .all(|b| first(b) || b.is_ascii_digit() || matches!(b, b'-' | b'+'))
    };
    if word.starts_with(['+', '-']) {
        return offset(word).is_some_and(|o| !o.1);
    }
    word.split('/').all(part)
}

/// `ParseDateTimeUTCOffset`
#[inline(never)]
pub fn offset(text: &str) -> Option<(i64, bool)> {
    let mut r = Reader {
        text: text.as_bytes(),
    };
    let found = r.offset()?;
    r.text.is_empty().then_some(found)
}

/// A date, with or without a time.
#[inline(never)]
pub fn date_time(text: &str) -> Option<Parsed> {
    let mut r = Reader {
        text: text.as_bytes(),
    };
    let mut out = Parsed {
        day: Some(r.date()?),
        ..Parsed::default()
    };
    if r.eat(b"Tt ").is_some() {
        r.time_and_offset(&mut out)?;
    }
    r.annotations(&mut out)?;
    Some(out)
}
/// A time, alone or behind a date.
#[inline(never)]
pub fn time(text: &str) -> Option<Parsed> {
    if let Some(found) = date_time(text) {
        return found.time.is_some().then_some(found);
    }
    let mut r = Reader {
        text: text.as_bytes(),
    };
    let marked = r.eat(b"Tt").is_some();
    let mut out = Parsed::default();
    r.time_and_offset(&mut out)?;
    r.annotations(&mut out)?;
    // Without the letter it must not be a month as well.
    (marked || month(text).or_else(|| month_day(text)).is_none()).then_some(out)
}
#[inline(never)]
fn month(text: &str) -> Option<Parsed> {
    let mut r = Reader {
        text: text.as_bytes(),
    };
    let y = r.year()?;
    r.eat(b"-");
    let day = Day::new(y, r.digits(2)?, 1);
    let mut out = Parsed {
        day: Some(day).filter(Day::exists),
        ..Parsed::default()
    };
    r.annotations(&mut out)?;
    out.day.map(|_| out)
}
#[inline(never)]
fn month_day(text: &str) -> Option<Parsed> {
    let mut r = Reader {
        text: text.as_bytes(),
    };
    if r.eat(b"-").is_some() {
        r.eat(b"-")?;
    }
    let m = r.digits(2)?;
    r.eat(b"-");
    // A leap year, so that every day there is counts.
    let day = Day::new(1972, m, r.digits(2)?);
    let mut out = Parsed {
        day: Some(day).filter(Day::exists),
        ..Parsed::default()
    };
    r.annotations(&mut out)?;
    out.day.map(|_| out)
}
/// The short forms mean the common calendar and no other.
fn only_iso(p: Parsed) -> Option<Parsed> {
    p.calendar_or_iso()
        .eq_ignore_ascii_case("iso8601")
        .then_some(p)
}
#[inline(never)]
pub fn year_month(text: &str) -> Option<Parsed> {
    date_time(text).or_else(|| month(text).and_then(only_iso))
}
pub fn month_and_day(text: &str) -> Option<Parsed> {
    date_time(text).or_else(|| month_day(text).and_then(only_iso))
}
/// Any of these.
#[inline(never)]
pub fn any(text: &str) -> Option<Parsed> {
    date_time(text)
        .or_else(|| time(text))
        .or_else(|| month(text))
        .or_else(|| month_day(text))
}

// ---- Writing ----

/// How much of the seconds is written.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Precision {
    Minute,
    /// As many digits as there are.
    Auto,
    Digits(usize),
}

pub fn write_year(y: i64) -> String {
    if (0..=9999).contains(&y) {
        format!("{y:04}")
    } else {
        format!("{}{:06}", if y < 0 { '-' } else { '+' }, y.abs())
    }
}
#[inline(never)]
pub fn write_day(d: &Day) -> String {
    format!("{}-{:02}-{:02}", write_year(d.y), d.m, d.d)
}
/// The part of a second behind the point, with the point.
#[inline(never)]
pub fn write_fraction(nanos: i64, precision: Precision) -> String {
    let digits = format!("{nanos:09}");
    let shown = match precision {
        Precision::Digits(n) => &digits[..n],
        _ => digits.trim_end_matches('0'),
    };
    if shown.is_empty() {
        String::new()
    } else {
        format!(".{shown}")
    }
}
#[inline(never)]
pub fn write_time(time: i64, precision: Precision) -> String {
    let [hour, minute, second, ..] = parts_of(time);
    let mut out = format!("{hour:02}:{minute:02}");
    if precision != Precision::Minute {
        out += &format!(":{second:02}");
        out += &write_fraction(time % 1_000_000_000, precision);
    }
    out
}
#[inline(never)]
pub fn write_date_time(at: &DateTime, precision: Precision) -> String {
    format!("{}T{}", write_day(&at.day), write_time(at.time, precision))
}
/// `FormatUTCOffsetNanoseconds`
#[inline(never)]
pub fn write_offset(nanos: i64) -> String {
    let sign = if nanos < 0 { '-' } else { '+' };
    let n = nanos.abs();
    let precision = if n % 60_000_000_000 == 0 {
        Precision::Minute
    } else {
        Precision::Auto
    };
    format!("{sign}{}", write_time(n, precision))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_taken_apart() {
        let p = date_time("2020-02-29T12:30:01.5+01:00[!Europe/Oslo][u-ca=japanese]").expect("ok");
        assert_eq!(p.day, Some(Day::new(2020, 2, 29)));
        assert_eq!(p.time, Some(time_of([12, 30, 1, 500, 0, 0])));
        assert_eq!(p.offset, Some((3_600_000_000_000, false)));
        assert_eq!(p.zone.as_deref(), Some("Europe/Oslo"));
        assert_eq!(p.calendar.as_deref(), Some("japanese"));
        assert!(date_time("20200229T1230Z").expect("ok").z);
        for wrong in [
            "2021-02-29",
            "-000000-01-01",
            "2020-0229",
            "2020-02-29T25",
            "2020-02-29[!foo=bar]",
            "2020-02-29T12:30:01.",
            "2020-02-29[u-ca=iso8601][!u-ca=iso8601]",
            "2020-02-29T00:00-00:00:00[-00:00:00]",
        ] {
            assert!(date_time(wrong).is_none(), "{wrong}");
        }
    }

    #[test]
    fn a_time_that_could_be_a_month_needs_its_letter() {
        assert!(time("2021-12").is_none());
        assert!(time("1214").is_none());
        assert!(time("T1214").is_some());
        assert!(time("1314").is_some());
        assert!(time("0230").is_some());
        assert!(time("12:14").is_some());
    }

    #[test]
    fn what_is_written_is_short() {
        let at = DateTime::new(Day::new(-1, 1, 2), time_of([3, 4, 5, 60, 0, 0]));
        let text = write_date_time(&at, Precision::Auto);
        assert_eq!(text, "-000001-01-02T03:04:05.06");
        assert_eq!(write_offset(-5_430_000_000_000), "-01:30:30");
    }
}
