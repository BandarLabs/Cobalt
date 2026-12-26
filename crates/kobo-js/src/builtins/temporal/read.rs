//! What scripts hand in: objects with fields, options, units, calendars and
//! time zones.

use super::calendar::{Cal, Code, Date};
use super::duration::UNITS;
use super::iso::{time_of, DateTime, Day};
use super::text::{self, Precision};
use super::zone::Tz;
use super::{held, Thing};
use crate::builtins::intl::{Mode, Options, MODES};
use crate::value::{Obj, Res, Throw, Value};
use crate::vm::{Hint, Vm};
use std::rc::Rc;

#[cold]
#[inline(never)]
pub fn beyond(vm: &mut Vm) -> Throw {
    vm.range_error("The date or time is out of range")
}
/// The value, or an error that says it is out of range.
#[inline(never)]
pub fn some<T>(vm: &mut Vm, v: Option<T>) -> Res<T> {
    match v {
        Some(v) => Ok(v),
        None => Err(beyond(vm)),
    }
}
#[cold]
#[inline(never)]
pub fn unreadable(vm: &mut Vm, text: &str) -> Throw {
    vm.range_error(&format!("Cannot read {text}"))
}

/// `ToIntegerWithTruncation` for a part of a date or of a time of day. Numbers
/// too large for any of them stay too large, and small enough for a calendar to
/// work with. A year keeps its place among 400, which says how long February is
/// even where only the month and the day are asked for.
#[inline(never)]
pub fn integer(vm: &mut Vm, v: Value) -> Res<i64> {
    let x = vm.to_number(v)?;
    if !x.is_finite() {
        return Err(vm.range_error("The number must be finite"));
    }
    let near = if x.abs() > 1e7 {
        x % 400.0 + 1e7_f64.copysign(x)
    } else {
        x
    };
    Ok(near as i64)
}
/// A value that has to be a string or an object that gives one.
#[inline(never)]
pub fn word(vm: &mut Vm, v: Value) -> Res<String> {
    let v = vm.to_primitive(v, Hint::String)?;
    string(vm, v)
}
/// A value that has to be a string.
#[inline(never)]
pub fn string(vm: &mut Vm, v: Value) -> Res<String> {
    match v.as_string() {
        Some(s) => Ok(vm.heap.text(s)),
        None => {
            let shown = vm.show(v);
            Err(vm.type_error(&format!("{shown} is not a string")))
        }
    }
}

// ---- Options ----

/// The object of options an argument is.
#[inline(never)]
pub fn options(vm: &mut Vm, v: Value) -> Res<Options> {
    crate::builtins::intl::strict_options(vm, v)
}
/// The same where a string stands for an object with one entry.
#[inline(never)]
pub fn options_or_word(vm: &mut Vm, v: Value, name: &str) -> Res<Options> {
    if v.is_undefined() {
        return Err(vm.type_error(&format!("The option {name} is needed")));
    }
    if !v.is_string() {
        return options(vm, v);
    }
    let o = vm.new_with(Obj::NONE, crate::data::Kind::PLAIN);
    vm.root(o.into());
    vm.def_value(o, name, v, crate::shape::attr::ALL);
    options(vm, o.into())
}
/// Whether a day that is not there is an error, from an argument.
#[inline(never)]
pub fn overflow(vm: &mut Vm, v: Value) -> Res<bool> {
    let o = options(vm, v)?;
    rejects(vm, &o)
}
#[inline(never)]
pub fn rejects(vm: &mut Vm, o: &Options) -> Res<bool> {
    let word = o.choice(vm, "overflow", &["constrain", "reject"], "constrain")?;
    Ok(word == "reject")
}
#[inline(never)]
pub fn rounding_mode(vm: &mut Vm, o: &Options, usual: Mode) -> Res<Mode> {
    let names = MODES.map(|m| m.0);
    let word = o.one_of(vm, "roundingMode", &names)?;
    let found = MODES.iter().find(|m| Some(m.0) == word);
    Ok(found.map_or(usual, |m| m.1))
}
#[inline(never)]
pub fn increment(vm: &mut Vm, o: &Options) -> Res<i64> {
    let v = o.get(vm, "roundingIncrement")?;
    if v.is_undefined() {
        return Ok(1);
    }
    let x = vm.to_number(v)?;
    if !(1.0..1_000_000_001.0).contains(&x) {
        return Err(vm.range_error("roundingIncrement must be from 1 to 1000000000"));
    }
    Ok(x as i64)
}
/// `ValidateTemporalRoundingIncrement`
#[inline(never)]
pub fn check_increment(vm: &mut Vm, n: i64, whole: i64, inclusive: bool) -> Res<()> {
    let most = if inclusive { whole } else { whole - 1 };
    if n > most || whole % n != 0 {
        return Err(vm.range_error(&format!("{n} is not a part of {whole} to round to")));
    }
    Ok(())
}
/// How many of a unit make the next one, for units of the clock.
#[inline(never)]
pub fn whole_of(unit: usize) -> Option<i64> {
    [24, 60, 60, 1000, 1000, 1000]
        .get(unit.checked_sub(4)?)
        .copied()
}

/// Units go by their place from years to nanoseconds; after those comes the
/// word `auto`.
pub const AUTO: usize = 10;
#[inline(never)]
pub fn unit(vm: &mut Vm, o: &Options, name: &str) -> Res<Option<usize>> {
    let Some(text) = o.text(vm, name)? else {
        return Ok(None);
    };
    if text == "auto" {
        return Ok(Some(AUTO));
    }
    let one = |many: &str| many.strip_suffix('s') == Some(&text) || many == text;
    match UNITS.iter().position(|u| one(u)) {
        Some(i) => Ok(Some(i)),
        None => Err(vm.range_error(&format!("{text} is not a unit of time"))),
    }
}
/// `ValidateTemporalUnitValue`
#[inline(never)]
pub fn check_unit(vm: &mut Vm, unit: Option<usize>, first: usize, last: usize) -> Res<()> {
    match unit {
        Some(u) if u < first || u > last => {
            let word = UNITS.get(u).unwrap_or(&"auto");
            Err(vm.range_error(&format!("The unit {word} cannot be used here")))
        }
        _ => Ok(()),
    }
}

/// `GetTemporalFractionalSecondDigitsOption`
#[inline(never)]
pub fn digits(vm: &mut Vm, o: &Options) -> Res<Precision> {
    let v = o.get(vm, "fractionalSecondDigits")?;
    if v.is_undefined() {
        return Ok(Precision::Auto);
    }
    if v.is_number() {
        let x = vm.to_number(v)?.floor();
        if (0.0..=9.0).contains(&x) {
            return Ok(Precision::Digits(x as usize));
        }
    } else if vm.to_text(v)? == "auto" {
        return Ok(Precision::Auto);
    }
    Err(vm.range_error("fractionalSecondDigits must be auto or from 0 to 9"))
}
/// `ToSecondsStringPrecisionRecord`: what is shown, and the nanoseconds to
/// round to.
#[inline(never)]
pub fn precision(vm: &mut Vm, unit: Option<usize>, digits: Precision) -> Res<(Precision, i64)> {
    check_unit(vm, unit, 5, 9)?;
    let shown = match (unit, digits) {
        (Some(5), _) => return Ok((Precision::Minute, 60_000_000_000)),
        (Some(u), _) => 3 * (u - 6),
        (None, Precision::Digits(n)) => n,
        _ => return Ok((Precision::Auto, 1)),
    };
    Ok((Precision::Digits(shown), 10_i64.pow(9 - shown as u32)))
}

// ---- Calendars ----

#[inline(never)]
pub fn calendar_named(vm: &mut Vm, name: &str) -> Res<Cal> {
    match Cal::find(name) {
        Some(cal) => Ok(cal),
        None => Err(vm.range_error(&format!("There is no calendar {name}"))),
    }
}
/// The argument of a constructor.
#[inline(never)]
pub fn calendar_id(vm: &mut Vm, v: Value) -> Res<Cal> {
    if v.is_undefined() {
        return Ok(Cal::Iso);
    }
    let name = string(vm, v)?;
    calendar_named(vm, &name)
}
/// `ToTemporalCalendarIdentifier`
#[inline(never)]
pub fn calendar(vm: &mut Vm, v: Value) -> Res<Cal> {
    if let Some(cal) = held(vm, v).and_then(|t| t.calendar()) {
        return Ok(cal);
    }
    let name = string(vm, v)?;
    match text::any(&name) {
        Some(p) => calendar_named(vm, p.calendar_or_iso()),
        None => calendar_named(vm, &name),
    }
}
/// The calendar of an object with fields.
#[inline(never)]
pub fn calendar_of(vm: &mut Vm, o: Obj) -> Res<Cal> {
    if let Some(cal) = held(vm, o.into()).and_then(|t| t.calendar()) {
        return Ok(cal);
    }
    let key = vm.intern("calendar");
    let v = vm.get(o, key)?;
    if v.is_undefined() {
        return Ok(Cal::Iso);
    }
    calendar(vm, v)
}

// ---- Fields ----

pub const DAY: u8 = 1;
pub const MONTH: u8 = 2;
pub const YEAR: u8 = 4;
pub const DATE: u8 = 7;
pub const TIME: u8 = 8;
pub const OFFSET: u8 = 16;
pub const ZONE: u8 = 32;
/// The zone has to be there.
pub const NEEDS_ZONE: u8 = 64;
/// At least one field has to be there.
pub const PARTIAL: u8 = 128;

/// Every field, in the order they are read, and the group it belongs to.
const FIELDS: [(&str, u8); 14] = [
    ("day", DAY),
    ("era", YEAR),
    ("eraYear", YEAR),
    ("hour", TIME),
    ("microsecond", TIME),
    ("millisecond", TIME),
    ("minute", TIME),
    ("month", MONTH),
    ("monthCode", MONTH),
    ("nanosecond", TIME),
    ("offset", OFFSET),
    ("second", TIME),
    ("timeZone", ZONE),
    ("year", YEAR),
];

#[derive(Clone, Default)]
pub struct Fields {
    pub era: Option<String>,
    pub era_year: Option<i64>,
    pub year: Option<i64>,
    pub month: Option<i64>,
    pub code: Option<Code>,
    pub day: Option<i64>,
    /// From hours to nanoseconds.
    pub time: [Option<i64>; 6],
    pub offset: Option<i64>,
    pub zone: Option<Rc<Tz>>,
}

/// `ParseMonthCode`
fn month_code(vm: &mut Vm, v: Value) -> Res<Code> {
    let text = word(vm, v)?;
    let b = text.as_bytes();
    let digit = |i: usize| b.get(i).filter(|b| b.is_ascii_digit()).map(|b| b - b'0');
    let form = b.first() == Some(&b'M') && (b.len() == 3 || b.len() == 4 && b[3] == b'L');
    if let (true, Some(tens), Some(ones)) = (form, digit(1), digit(2)) {
        let code = (i64::from(tens * 10 + ones), b.len() == 4);
        if code != (0, false) {
            return Ok(code);
        }
    }
    Err(vm.range_error(&format!("{text} is not the code of a month")))
}

/// `PrepareCalendarFields`
#[inline(never)]
pub fn fields(vm: &mut Vm, cal: Cal, o: Obj, want: u8) -> Res<Fields> {
    let mut f = Fields::default();
    let mut any = false;
    for (name, group) in FIELDS {
        if want & group == 0 || name.starts_with("era") && !cal.has_eras() {
            continue;
        }
        let key = vm.intern(name);
        let v = vm.get(o, key)?;
        if v.is_undefined() {
            if group == ZONE && want & NEEDS_ZONE != 0 {
                return Err(vm.type_error("A time zone is needed"));
            }
            continue;
        }
        any = true;
        match name {
            "era" => f.era = Some(word(vm, v)?),
            "monthCode" => f.code = Some(month_code(vm, v)?),
            "offset" => {
                let text = word(vm, v)?;
                match text::offset(&text) {
                    Some(offset) => f.offset = Some(offset.0),
                    None => return Err(unreadable(vm, &text)),
                }
            }
            "timeZone" => f.zone = Some(super::zone::read(vm, v)?),
            _ => {
                let n = integer(vm, v)?;
                if matches!(name, "day" | "month") && n < 1 {
                    return Err(vm.range_error(&format!("The {name} must be above nought")));
                }
                let place = match name {
                    "day" => &mut f.day,
                    "eraYear" => &mut f.era_year,
                    "month" => &mut f.month,
                    "year" => &mut f.year,
                    "hour" => &mut f.time[0],
                    "minute" => &mut f.time[1],
                    "second" => &mut f.time[2],
                    "millisecond" => &mut f.time[3],
                    "microsecond" => &mut f.time[4],
                    _ => &mut f.time[5],
                };
                *place = Some(n);
            }
        }
    }
    if want & PARTIAL != 0 && !any {
        return Err(vm.type_error("The object has none of the fields asked for"));
    }
    Ok(f)
}

impl Fields {
    /// `ISODateToFields`, for the groups asked for.
    #[inline(never)]
    pub fn of(cal: Cal, day: &Day, want: u8) -> Fields {
        let d = cal.split(day);
        Fields {
            year: (want & YEAR != 0).then_some(d.year),
            code: (want & MONTH != 0).then(|| cal.code(d.year, d.month)),
            day: (want & DAY != 0).then_some(d.day),
            ..Fields::default()
        }
    }
    /// `CalendarMergeFields`: these with those of `new` in their place.
    #[inline(never)]
    pub fn with(mut self, cal: Cal, new: Fields) -> Fields {
        if new.month.or(new.code.map(|c| c.0)).is_some() {
            (self.month, self.code) = (None, None);
        }
        let dates = new.day.or(new.month).or(new.code.map(|c| c.0));
        let years = new.year.or(new.era_year);
        // A Japanese era can begin in the middle of a month.
        if years.is_some() || new.era.is_some() {
            (self.year, self.era, self.era_year) = (None, None, None);
        } else if cal == Cal::Japanese && dates.is_some() {
            (self.era, self.era_year) = (None, None);
        }
        let mut time = self.time;
        for (old, new) in time.iter_mut().zip(new.time) {
            *old = new.or(*old);
        }
        Fields {
            era: new.era.or(self.era),
            era_year: new.era_year.or(self.era_year),
            year: new.year.or(self.year),
            month: new.month.or(self.month),
            code: new.code.or(self.code),
            day: new.day.or(self.day),
            time,
            offset: new.offset.or(self.offset),
            zone: new.zone.or(self.zone),
        }
    }

    /// `RegulateTime` of what is there, nought standing for the rest.
    #[inline(never)]
    pub fn time(&self, vm: &mut Vm, reject: bool) -> Res<i64> {
        let parts = self.time.map(|n| n.unwrap_or(0));
        regulate_time(vm, parts, reject)
    }

    /// The year, if the fields give one.
    #[inline(never)]
    fn full_year(&self, vm: &mut Vm, cal: Cal) -> Res<Option<i64>> {
        let year = match (&self.era, self.era_year) {
            (None, None) => self.year,
            (Some(era), Some(n)) => {
                let Some(year) = cal.year_of_era(era, n) else {
                    return Err(vm.range_error(&format!("There is no era {era}")));
                };
                if self.year.is_some_and(|y| y != year) {
                    return Err(vm.range_error("The year and the year of the era disagree"));
                }
                Some(year)
            }
            _ => return Err(vm.type_error("An era needs its year, and the year an era")),
        };
        // Leap years go on beyond the last day there is.
        if year.is_some_and(|y| y.abs() > 400_000) && cal != Cal::Iso {
            return Err(beyond(vm));
        }
        Ok(year)
    }
    #[inline(never)]
    fn need(&self, vm: &mut Vm, there: bool, name: &str) -> Res<()> {
        if there {
            return Ok(());
        }
        Err(vm.type_error(&format!("The {name} is needed")))
    }

    /// `CalendarResolveFields` and what follows from it, for a day or, with
    /// `day` given, for a month.
    #[inline(never)]
    fn date(&self, vm: &mut Vm, cal: Cal, day: Option<i64>, reject: bool) -> Res<Date> {
        let year = self.year.or(self.era_year).or(self.era.as_ref().map(|_| 0));
        self.need(vm, year.is_some(), "year")?;
        let day = day.or(self.day);
        self.need(vm, day.is_some(), "day")?;
        self.need(vm, self.month.is_some() || self.code.is_some(), "month")?;
        let (Some(year), Some(day)) = (self.full_year(vm, cal)?, day) else {
            return Err(vm.type_error("The year is needed"));
        };
        let mut month = self.month.unwrap_or(1);
        if let Some(code) = self.code {
            if !cal.has_code(code) {
                return Err(vm.range_error("The calendar has no month of this code"));
            }
            month = match cal.month_named(year, code) {
                None if reject => {
                    return Err(vm.range_error("The year has no month of this code"));
                }
                _ => cal.month_near(year, code),
            };
            if self.month.is_some_and(|m| m != month) {
                return Err(vm.range_error("The month and its code disagree"));
            }
        }
        let months = cal.months(year);
        let len = cal.month_days(year, month.min(months));
        if reject && (month > months || day > len) {
            return Err(vm.range_error("There is no such day"));
        }
        Ok(Date {
            year,
            month: month.min(months),
            day: day.min(len),
        })
    }

    /// `CalendarDateFromFields`
    #[inline(never)]
    pub fn day(&self, vm: &mut Vm, cal: Cal, reject: bool) -> Res<Day> {
        let d = self.date(vm, cal, None, reject)?;
        some(vm, Some(cal.join(&d)).filter(Day::in_limits))
    }
    /// `CalendarYearMonthFromFields`: the first day of it.
    #[inline(never)]
    pub fn first_day(&self, vm: &mut Vm, cal: Cal, reject: bool) -> Res<Day> {
        let d = self.date(vm, cal, Some(1), reject)?;
        some(vm, Some(cal.join(&d)).filter(Day::month_in_limits))
    }
    /// `CalendarMonthDayFromFields`: that day in the year that stands for
    /// all, the last until 1972 that has it.
    #[inline(never)]
    pub fn month_day(&self, vm: &mut Vm, cal: Cal, reject: bool) -> Res<Day> {
        let year = self.full_year(vm, cal);
        if cal == Cal::Iso {
            let mut f = self.clone();
            f.year = Some(self.year.unwrap_or(1972));
            let d = f.date(vm, cal, None, reject)?;
            return Ok(Day::new(1972, d.month, d.day));
        }
        let (code, day) = if year?.is_some() || self.month.is_some() || self.code.is_none() {
            let d = self.date(vm, cal, None, reject)?;
            some(vm, Some(cal.join(&d)).filter(Day::in_limits))?;
            (cal.code(d.year, d.month), d.day)
        } else {
            self.need(vm, self.day.is_some(), "day")?;
            let code = self.code.unwrap_or((1, false));
            if !cal.has_code(code) {
                return Err(vm.range_error("The calendar has no month of this code"));
            }
            (code, self.day.unwrap_or(1))
        };
        match reference(cal, code, day, reject) {
            Some(day) => Ok(day),
            None => Err(vm.range_error("There is no such day in any year")),
        }
    }
}

/// `CalendarMonthDayToISOReferenceDate`
#[inline(never)]
fn reference(cal: Cal, code: Code, day: i64, reject: bool) -> Option<Day> {
    let last = Day::new(1972, 12, 31);
    let newest = cal.split(&last).year;
    // First the years up to 1972, then those after it.
    let years = |from: i64| (0..from).map(move |i| newest - i);
    let after = (1..64).map(|i| newest + i);
    let found = |day: i64, mut all: &mut dyn Iterator<Item = i64>| {
        (&mut all).find_map(|year| {
            let month = cal.month_named(year, code)?;
            let there = day <= cal.month_days(year, month);
            let day = there.then(|| cal.join(&Date { year, month, day }))?;
            (day <= last || year > newest).then_some(day)
        })
    };
    if let Some(day) = found(day, &mut years(73).chain(after)) {
        return Some(day);
    }
    if reject {
        return None;
    }
    if code.1 && cal != Cal::Hebrew {
        // Leap months too rare for a year near here count as the month before.
        return match day > 30 {
            true => reference(cal, code, 30, reject),
            false => reference(cal, (code.0, false), day, reject),
        };
    }
    (1..=day.min(31))
        .rev()
        .find_map(|day| found(day, &mut years(73)))
}

#[inline(never)]
pub fn regulate_time(vm: &mut Vm, mut parts: [i64; 6], reject: bool) -> Res<i64> {
    for (n, most) in parts.iter_mut().zip([23, 59, 59, 999, 999, 999]) {
        let near = (*n).clamp(0, most);
        if reject && near != *n {
            return Err(vm.range_error("There is no such time of day"));
        }
        *n = near;
    }
    Ok(time_of(parts))
}

/// `RejectTemporalLikeObject`, for the argument of `with`.
pub fn plain_object(vm: &mut Vm, v: Value) -> Res<Obj> {
    let Some(o) = v.as_object() else {
        return Err(vm.type_error("The fields to change must come in an object"));
    };
    let mut wrong = held(vm, v).is_some_and(|t| !matches!(t, Thing::Duration(_)));
    for name in ["calendar", "timeZone"] {
        if !wrong {
            let key = vm.intern(name);
            wrong = !vm.get(o, key)?.is_undefined();
        }
    }
    if wrong {
        return Err(vm.type_error("Neither the calendar nor the time zone can be changed so"));
    }
    Ok(o)
}

// ---- The things themselves ----

/// `ToTemporalDate`, and reads `overflow` from the options if there are any.
#[inline(never)]
pub fn date(vm: &mut Vm, v: Value, opts: Option<Value>) -> Res<(Day, Cal)> {
    let opts = opts.unwrap_or(Value::UNDEFINED);
    if let Some(o) = v.as_object() {
        let known = match held(vm, v) {
            Some(Thing::Date(day, cal)) => Some((day, cal)),
            Some(Thing::Zoned(n, zone, cal)) => Some((zone.local(n).day, cal)),
            Some(Thing::DateTime(at, cal)) => Some((at.day, cal)),
            _ => None,
        };
        if let Some(known) = known {
            overflow(vm, opts)?;
            return Ok(known);
        }
        let cal = calendar_of(vm, o)?;
        let f = fields(vm, cal, o, DATE)?;
        let reject = overflow(vm, opts)?;
        return Ok((f.day(vm, cal, reject)?, cal));
    }
    let (at, cal) = written(vm, v, text::date_time)?;
    overflow(vm, opts)?;
    Ok((some(vm, Some(at.day).filter(Day::in_limits))?, cal))
}
/// A date in writing that is not a moment, with its calendar.
#[inline(never)]
fn written(vm: &mut Vm, v: Value, read: fn(&str) -> Option<text::Parsed>) -> Res<(DateTime, Cal)> {
    let text = string(vm, v)?;
    match read(&text)
        .filter(|p| !p.z)
        .and_then(|p| Some((p.at()?, p)))
    {
        Some((at, p)) => Ok((at, calendar_named(vm, p.calendar_or_iso())?)),
        None => Err(unreadable(vm, &text)),
    }
}

/// `ToTemporalDateTime`
#[inline(never)]
pub fn date_time(vm: &mut Vm, v: Value, opts: Value) -> Res<(DateTime, Cal)> {
    let found = if let Some(o) = v.as_object() {
        let known = match held(vm, v) {
            Some(Thing::DateTime(at, cal)) => Some((at, cal)),
            Some(Thing::Zoned(n, zone, cal)) => Some((zone.local(n), cal)),
            Some(Thing::Date(day, cal)) => Some((DateTime::new(day, 0), cal)),
            _ => None,
        };
        if let Some(known) = known {
            overflow(vm, opts)?;
            known
        } else {
            let cal = calendar_of(vm, o)?;
            let f = fields(vm, cal, o, DATE | TIME)?;
            let reject = overflow(vm, opts)?;
            let day = f.day(vm, cal, reject)?;
            (DateTime::new(day, f.time(vm, reject)?), cal)
        }
    } else {
        let found = written(vm, v, text::date_time)?;
        overflow(vm, opts)?;
        found
    };
    some(vm, Some(found).filter(|f| f.0.in_limits()))
}

/// `ToTemporalTime`
#[inline(never)]
pub fn time(vm: &mut Vm, v: Value, opts: Option<Value>) -> Res<i64> {
    let opts = opts.unwrap_or(Value::UNDEFINED);
    if let Some(o) = v.as_object() {
        let known = match held(vm, v) {
            Some(Thing::Time(t)) => Some(t),
            Some(Thing::DateTime(at, _)) => Some(at.time),
            Some(Thing::Zoned(n, zone, _)) => Some(zone.local(n).time),
            _ => None,
        };
        if let Some(t) = known {
            overflow(vm, opts)?;
            return Ok(t);
        }
        let f = fields(vm, Cal::Iso, o, TIME | PARTIAL)?;
        let reject = overflow(vm, opts)?;
        return f.time(vm, reject);
    }
    let text = string(vm, v)?;
    let found = text::time(&text).filter(|p| !p.z).and_then(|p| p.time);
    let Some(t) = found else {
        return Err(unreadable(vm, &text));
    };
    overflow(vm, opts)?;
    Ok(t)
}

/// `ToTemporalYearMonth`
#[inline(never)]
pub fn year_month(vm: &mut Vm, v: Value, opts: Value) -> Res<(Day, Cal)> {
    if let Some(o) = v.as_object() {
        if let Some(Thing::YearMonth(day, cal)) = held(vm, v) {
            overflow(vm, opts)?;
            return Ok((day, cal));
        }
        let cal = calendar_of(vm, o)?;
        let f = fields(vm, cal, o, YEAR | MONTH)?;
        let reject = overflow(vm, opts)?;
        return Ok((f.first_day(vm, cal, reject)?, cal));
    }
    let (at, cal) = written(vm, v, text::year_month)?;
    overflow(vm, opts)?;
    let day = some(vm, Some(at.day).filter(Day::month_in_limits))?;
    let f = Fields::of(cal, &day, YEAR | MONTH);
    Ok((f.first_day(vm, cal, false)?, cal))
}
/// `ToTemporalMonthDay`
#[inline(never)]
pub fn month_day(vm: &mut Vm, v: Value, opts: Value) -> Res<(Day, Cal)> {
    if let Some(o) = v.as_object() {
        if let Some(Thing::MonthDay(day, cal)) = held(vm, v) {
            overflow(vm, opts)?;
            return Ok((day, cal));
        }
        let cal = calendar_of(vm, o)?;
        let f = fields(vm, cal, o, DATE)?;
        let reject = overflow(vm, opts)?;
        return Ok((f.month_day(vm, cal, reject)?, cal));
    }
    let (at, cal) = written(vm, v, text::month_and_day)?;
    overflow(vm, opts)?;
    if cal == Cal::Iso {
        return Ok((Day::new(1972, at.day.m, at.day.d), cal));
    }
    some(vm, Some(at.day).filter(Day::in_limits))?;
    let f = Fields::of(cal, &at.day, MONTH | DAY);
    Ok((f.month_day(vm, cal, false)?, cal))
}

/// `ToTemporalInstant`
pub fn instant(vm: &mut Vm, v: Value) -> Res<i128> {
    if let Some(Thing::Instant(n) | Thing::Zoned(n, ..)) = held(vm, v) {
        return Ok(n);
    }
    let text = word(vm, v)?;
    let found = text::date_time(&text).filter(|p| p.time.is_some());
    let n = found.and_then(|p| {
        let offset = p.offset.map(|o| o.0).or(p.z.then_some(0))?;
        Some(p.at()?.nanos() - i128::from(offset))
    });
    match n {
        Some(n) => some(vm, Some(n).filter(super::zone::is_moment)),
        None => Err(unreadable(vm, &text)),
    }
}
