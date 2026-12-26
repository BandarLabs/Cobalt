//! Dates and times as form controls write them.

const DAY: f64 = 86_400_000.0;

fn leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}
fn days_in(y: i64, m: i64) -> i64 {
    match m {
        2 if leap(y) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}
/// Days since the first of January 1970, in the calendar that is used now.
fn day_number(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let of_era = y.rem_euclid(400);
    let of_year = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}
fn from_day_number(n: i64) -> (i64, i64, i64) {
    let n = n + 719_468;
    let era = n.div_euclid(146_097);
    let of_era = n.rem_euclid(146_097);
    let y = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * y + y / 4 - y / 100);
    let m = (5 * of_year + 2) / 153;
    let d = of_year - (153 * m + 2) / 5 + 1;
    let m = if m < 10 { m + 3 } else { m - 9 };
    (y + era * 400 + i64::from(m <= 2), m, d)
}
/// Monday is 0.
fn weekday(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}
/// The Monday that week 1 of a year begins on.
fn first_monday(y: i64) -> i64 {
    let fourth = day_number(y, 1, 4);
    fourth - weekday(fourth)
}
fn weeks_in(y: i64) -> i64 {
    (first_monday(y + 1) - first_monday(y)) / 7
}

/// Exactly this many digits.
fn digits(s: &str, n: usize) -> Option<i64> {
    (s.len() == n && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}
fn year(s: &str) -> Option<i64> {
    let good = (4..=9).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    good.then(|| s.parse().ok()).flatten().filter(|&y| y > 0)
}
/// The last date there is a number for.
const LAST: f64 = 8.64e15;

/// Months since January 1970.
pub fn month(s: &str) -> Option<f64> {
    let (y, m) = s.rsplit_once('-')?;
    let (y, m) = (year(y)?, digits(m, 2).filter(|m| (1..=12).contains(m))?);
    ((y, m) <= (275_760, 9)).then_some(((y - 1970) * 12 + m - 1) as f64)
}
/// Milliseconds at the start of a day.
pub fn date(s: &str) -> Option<f64> {
    let (start, d) = s.rsplit_once('-')?;
    month(start)?;
    let (y, m) = start.rsplit_once('-')?;
    let (y, m) = (year(y)?, digits(m, 2)?);
    let d = digits(d, 2).filter(|&d| d >= 1 && d <= days_in(y, m))?;
    let t = day_number(y, m, d) as f64 * DAY;
    (t <= LAST).then_some(t)
}
/// Milliseconds at the start of the week's Monday.
pub fn week(s: &str) -> Option<f64> {
    let (y, w) = s.split_once("-W")?;
    let y = year(y)?;
    let w = digits(w, 2).filter(|&w| w >= 1 && w <= weeks_in(y))?;
    let t = (first_monday(y) + (w - 1) * 7) as f64 * DAY;
    (t <= LAST).then_some(t)
}
/// Milliseconds since midnight.
pub fn time(s: &str) -> Option<f64> {
    let mut parts = s.split(':');
    let h = digits(parts.next()?, 2).filter(|&h| h < 24)?;
    let m = digits(parts.next()?, 2).filter(|&m| m < 60)?;
    let mut ms = (h * 60 + m) * 60_000;
    if let Some(s) = parts.next() {
        let (s, part) = match s.split_once('.') {
            Some((s, part)) => (s, Some(part)),
            None => (s, None),
        };
        ms += digits(s, 2).filter(|&s| s < 60)? * 1000;
        if let Some(p) = part {
            if !(1..=3).contains(&p.len()) {
                return None;
            }
            ms += digits(p, p.len())? * 10_i64.pow(3 - p.len() as u32);
        }
    }
    parts.next().is_none().then_some(ms as f64)
}
/// Milliseconds of a date with a time, as if it were in Greenwich.
pub fn date_time(s: &str) -> Option<f64> {
    let (d, t) = s.split_once(['T', ' '])?;
    let t = date(d)? + time(t)?;
    (t <= LAST).then_some(t)
}

fn year_text(y: i64) -> Option<String> {
    (y > 0).then(|| format!("{y:04}"))
}
pub fn month_text(months: f64) -> Option<String> {
    if months.is_nan() || months.abs() > 4e6 {
        return None;
    }
    let n = months.floor() as i64;
    let (y, m) = (1970 + n.div_euclid(12), n.rem_euclid(12) + 1);
    Some(format!("{}-{m:02}", year_text(y)?))
}
pub fn date_text(ms: f64) -> Option<String> {
    if ms.is_nan() || ms.abs() > LAST {
        return None;
    }
    let (y, m, d) = from_day_number((ms / DAY).floor() as i64);
    Some(format!("{}-{m:02}-{d:02}", year_text(y)?))
}
pub fn week_text(ms: f64) -> Option<String> {
    if ms.is_nan() || ms.abs() > LAST {
        return None;
    }
    let day = (ms / DAY).floor() as i64;
    // The week belongs to the year its Thursday is in.
    let (y, _, _) = from_day_number(day - weekday(day) + 3);
    let w = (day - first_monday(y)) / 7 + 1;
    Some(format!("{}-W{w:02}", year_text(y)?))
}
/// The shortest way to write a time of day.
pub fn time_text(ms: f64) -> Option<String> {
    if ms.is_nan() {
        return None;
    }
    let ms = ms.floor().rem_euclid(DAY) as i64;
    let mut s = format!("{:02}:{:02}", ms / 3_600_000, ms / 60_000 % 60);
    let (sec, part) = (ms / 1000 % 60, ms % 1000);
    if sec != 0 || part != 0 {
        s.push_str(&format!(":{sec:02}"));
    }
    if part != 0 {
        s.push_str(format!(".{part:03}").trim_end_matches('0'));
    }
    Some(s)
}
pub fn date_time_text(ms: f64) -> Option<String> {
    Some(format!("{}T{}", date_text(ms)?, time_text(ms)?))
}
/// The milliseconds a month begins at.
pub fn month_start(months: f64) -> f64 {
    let n = months as i64;
    day_number(1970 + n.div_euclid(12), n.rem_euclid(12) + 1, 1) as f64 * DAY
}
/// The month a moment is in.
pub fn month_of(ms: f64) -> f64 {
    let (y, m, _) = from_day_number((ms / DAY).floor() as i64);
    ((y - 1970) * 12 + m - 1) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_and_dates_are_each_others_opposites() {
        for n in (-800_000..800_000).step_by(997) {
            let (y, m, d) = from_day_number(n);
            assert_eq!(day_number(y, m, d), n);
        }
        assert_eq!(from_day_number(0), (1970, 1, 1));
        assert_eq!(date("2000-02-29"), Some(951_782_400_000.0));
        assert_eq!(date("1900-02-29"), None);
    }

    #[test]
    fn a_week_belongs_to_the_year_of_its_thursday() {
        assert_eq!(
            week("2015-W53").and_then(date_text).as_deref(),
            Some("2015-12-28")
        );
        assert_eq!(
            date("2016-01-01").and_then(week_text).as_deref(),
            Some("2015-W53")
        );
        assert_eq!(week("2014-W53"), None);
    }

    #[test]
    fn a_time_is_written_as_short_as_it_can_be() {
        assert_eq!(
            time("12:00:00.5").and_then(time_text).as_deref(),
            Some("12:00:00.5")
        );
        assert_eq!(
            time("12:00:00").and_then(time_text).as_deref(),
            Some("12:00")
        );
        assert_eq!(time("24:00"), None);
        assert_eq!(time("1:00"), None);
    }

    #[test]
    fn dates_end_where_their_numbers_do() {
        assert!(date("275760-09-13").is_some());
        assert!(date("275760-09-14").is_none());
        assert!(date("0000-01-01").is_none());
        assert!(date("0001-01-01").is_some());
    }
}
