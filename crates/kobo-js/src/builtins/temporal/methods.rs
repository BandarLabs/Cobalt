//! The constructors, getters and methods.

use super::calendar::Cal;
use super::duration::{to_record, whole, Record};
use super::iso::{mirrored, parts_of, ratio, round, round_moment, DateTime, Day, DAY};
use super::read::{self, some, AUTO, DATE, MONTH, OFFSET, PARTIAL, TIME, YEAR};
use super::span::{self, between_moments, larger, round_time, size_of, Frame, Rounding, Span};
use super::text::{self, Precision};
use super::zone::{self, is_moment, Given, Start, Tz};
use super::{build, make, needs_new, receiver, Class, Method, Thing, CLASSES};
use crate::builtins::intl::{Mode, Options};
use crate::shape::attr;
use crate::value::{Obj, Res, Value};
use crate::vm::{Call, NativeFn, Vm};
use std::cmp::Ordering;
use std::rc::Rc;

// ---- Constructors ----

pub const MAKE: [NativeFn; 8] = [
    new_duration,
    new_instant,
    new_date,
    new_date_time,
    new_time,
    new_year_month,
    new_month_day,
    new_zoned,
];

fn new_duration(vm: &mut Vm, c: &Call) -> Res<Value> {
    needs_new(vm, c, Class::Duration)?;
    let mut out = [0.0; 10];
    for (i, n) in out.iter_mut().enumerate() {
        let v = c.arg(vm, i);
        if !v.is_undefined() {
            *n = whole(vm, v)?;
        }
    }
    let d = checked(vm, Record(out))?;
    build(vm, c, Thing::Duration(d))
}
#[inline(never)]
fn checked(vm: &mut Vm, d: Record) -> Res<Record> {
    if d.is_valid() {
        Ok(d)
    } else {
        Err(super::duration::out_of_range(vm))
    }
}

/// A moment from a `BigInt`.
#[inline(never)]
fn moment_of(vm: &mut Vm, v: Value) -> Res<i128> {
    let big = vm.to_bigint(v)?;
    // More than any moment has.
    let n = Some(vm.big(big))
        .filter(|b| b.bit_length() < 80)
        .and_then(|b| b.to_string_radix(10).parse().ok());
    some(vm, n.filter(is_moment))
}
fn new_instant(vm: &mut Vm, c: &Call) -> Res<Value> {
    needs_new(vm, c, Class::Instant)?;
    let n = moment_of(vm, c.arg(vm, 0))?;
    build(vm, c, Thing::Instant(n))
}
fn new_zoned(vm: &mut Vm, c: &Call) -> Res<Value> {
    needs_new(vm, c, Class::Zoned)?;
    let n = moment_of(vm, c.arg(vm, 0))?;
    let name = read::string(vm, c.arg(vm, 1))?;
    let zone = zone::named(vm, &name)?;
    let cal = read::calendar_id(vm, c.arg(vm, 2))?;
    build(vm, c, Thing::Zoned(n, zone, cal))
}

/// Numbers from the arguments; those that are missing are nought.
#[inline(never)]
fn numbers<const N: usize>(vm: &mut Vm, c: &Call, from: usize) -> Res<[i64; N]> {
    let mut out = [0; N];
    for (i, n) in out.iter_mut().enumerate() {
        let v = c.arg(vm, from + i);
        if from == 0 || !v.is_undefined() {
            *n = read::integer(vm, v)?;
        }
    }
    Ok(out)
}
fn new_date(vm: &mut Vm, c: &Call) -> Res<Value> {
    needs_new(vm, c, Class::Date)?;
    let [y, m, d] = numbers(vm, c, 0)?;
    let cal = read::calendar_id(vm, c.arg(vm, 3))?;
    let day = Day::new(y, m, d);
    let day = some(vm, Some(day).filter(|d| d.exists() && d.in_limits()))?;
    build(vm, c, Thing::Date(day, cal))
}
fn new_date_time(vm: &mut Vm, c: &Call) -> Res<Value> {
    needs_new(vm, c, Class::DateTime)?;
    let [y, m, d] = numbers(vm, c, 0)?;
    let time = numbers(vm, c, 3)?;
    let cal = read::calendar_id(vm, c.arg(vm, 9))?;
    let day = some(vm, Some(Day::new(y, m, d)).filter(Day::exists))?;
    let at = DateTime::new(day, read::regulate_time(vm, time, true)?);
    let at = some(vm, Some(at).filter(DateTime::in_limits))?;
    build(vm, c, Thing::DateTime(at, cal))
}
fn new_time(vm: &mut Vm, c: &Call) -> Res<Value> {
    needs_new(vm, c, Class::Time)?;
    let mut parts = [0; 6];
    for (i, n) in parts.iter_mut().enumerate() {
        let v = c.arg(vm, i);
        if !v.is_undefined() {
            *n = read::integer(vm, v)?;
        }
    }
    let time = read::regulate_time(vm, parts, true)?;
    build(vm, c, Thing::Time(time))
}
fn new_year_month(vm: &mut Vm, c: &Call) -> Res<Value> {
    needs_new(vm, c, Class::YearMonth)?;
    let [y, m] = numbers(vm, c, 0)?;
    let cal = read::calendar_id(vm, c.arg(vm, 2))?;
    let d = c.arg(vm, 3);
    let d = if d.is_undefined() {
        1
    } else {
        read::integer(vm, d)?
    };
    let day = Day::new(y, m, d);
    let day = some(vm, Some(day).filter(|d| d.exists() && d.month_in_limits()))?;
    build(vm, c, Thing::YearMonth(day, cal))
}
fn new_month_day(vm: &mut Vm, c: &Call) -> Res<Value> {
    needs_new(vm, c, Class::MonthDay)?;
    let [m, d] = numbers(vm, c, 0)?;
    let cal = read::calendar_id(vm, c.arg(vm, 2))?;
    let y = c.arg(vm, 3);
    let y = if y.is_undefined() {
        1972
    } else {
        read::integer(vm, y)?
    };
    let day = Day::new(y, m, d);
    let day = some(vm, Some(day).filter(|d| d.exists() && d.in_limits()))?;
    build(vm, c, Thing::MonthDay(day, cal))
}

// ---- What each class has ----

const DATE_PARTS: &str = "calendarId era eraYear year month monthCode day dayOfWeek dayOfYear \
    weekOfYear yearOfWeek daysInWeek daysInMonth daysInYear monthsInYear inLeapYear";
const TIME_PARTS: &str = "hour minute second millisecond microsecond nanosecond";
const MONTH_PARTS: &str =
    "calendarId era eraYear year month monthCode daysInYear daysInMonth monthsInYear inLeapYear";
const DURATION_PARTS: &str =
    "years months weeks days hours minutes seconds milliseconds microseconds nanoseconds sign blank";
/// All names of getters; each getter knows its place here.
const PARTS: [&str; 40] = [
    "calendarId",
    "era",
    "eraYear",
    "year",
    "month",
    "monthCode",
    "day",
    "dayOfWeek",
    "dayOfYear",
    "weekOfYear",
    "yearOfWeek",
    "daysInWeek",
    "daysInMonth",
    "daysInYear",
    "monthsInYear",
    "inLeapYear",
    "hour",
    "minute",
    "second",
    "millisecond",
    "microsecond",
    "nanosecond",
    "epochMilliseconds",
    "epochNanoseconds",
    "timeZoneId",
    "offset",
    "offsetNanoseconds",
    "hoursInDay",
    "years",
    "months",
    "weeks",
    "days",
    "hours",
    "minutes",
    "seconds",
    "milliseconds",
    "microseconds",
    "nanoseconds",
    "sign",
    "blank",
];

/// Methods whose function serves several classes and is told which.
const COMMON: [Method; 14] = [
    ("with", 1, with),
    ("add", 1, add),
    ("subtract", 1, subtract),
    ("until", 1, until),
    ("since", 1, since),
    ("round", 1, round_it),
    ("equals", 1, equals),
    ("toString", 0, to_string),
    ("toJSON", 0, to_json),
    ("toLocaleString", 0, to_locale_string),
    ("valueOf", 0, value_of),
    ("withCalendar", 1, with_calendar),
    ("withPlainTime", 0, with_time),
    ("toPlainDate", 0, to_plain_date),
];

pub fn define(vm: &mut Vm, class: Class, ctor: Obj, proto: Obj) {
    let (parts, common, own): (&[&str], &str, &[Method]) = match class {
        Class::Duration => (
            &[DURATION_PARTS],
            "with add subtract round toString toJSON toLocaleString valueOf",
            &[
                ("negated", 0, negated),
                ("abs", 0, abs),
                ("total", 1, total),
            ],
        ),
        Class::Instant => (
            &["epochMilliseconds epochNanoseconds"],
            "add subtract until since round equals toString toJSON toLocaleString valueOf",
            &[("toZonedDateTimeISO", 1, instant_to_zoned)],
        ),
        Class::Date => (
            &[DATE_PARTS],
            "with add subtract until since equals toString toJSON toLocaleString valueOf \
             withCalendar",
            &[
                ("toPlainYearMonth", 0, to_year_month),
                ("toPlainMonthDay", 0, to_month_day),
                ("toPlainDateTime", 0, date_to_date_time),
                ("toZonedDateTime", 1, date_to_zoned),
            ],
        ),
        Class::DateTime => (
            &[DATE_PARTS, TIME_PARTS],
            "with add subtract until since round equals toString toJSON toLocaleString valueOf \
             withCalendar withPlainTime toPlainDate",
            &[
                ("toPlainTime", 0, to_time),
                ("toZonedDateTime", 1, date_time_to_zoned),
            ],
        ),
        Class::Time => (
            &[TIME_PARTS],
            "with add subtract until since round equals toString toJSON toLocaleString valueOf",
            &[],
        ),
        Class::YearMonth => (
            &[MONTH_PARTS],
            "with add subtract until since equals toString toJSON toLocaleString valueOf",
            &[("toPlainDate", 1, complete)],
        ),
        Class::MonthDay => (
            &["calendarId monthCode day"],
            "with equals toString toJSON toLocaleString valueOf",
            &[("toPlainDate", 1, complete)],
        ),
        Class::Zoned => (
            &[
                DATE_PARTS,
                TIME_PARTS,
                "timeZoneId epochMilliseconds epochNanoseconds offset offsetNanoseconds hoursInDay",
            ],
            "with add subtract until since round equals toString toJSON toLocaleString valueOf \
             withCalendar withPlainTime toPlainDate",
            &[
                ("withTimeZone", 1, with_zone),
                ("startOfDay", 0, start_of_day),
                ("getTimeZoneTransition", 1, transition),
                ("toInstant", 0, to_instant),
                ("toPlainTime", 0, to_time),
                ("toPlainDateTime", 0, to_date_time),
            ],
        ),
    };
    let data = class as u32;
    for name in parts.iter().flat_map(|p| p.split_ascii_whitespace()) {
        let place = PARTS.iter().position(|p| *p == name).unwrap_or(0) as u32;
        let key = vm.intern(name);
        let label = vm.intern(&format!("get {name}"));
        let f = vm.new_native_data(label, 0, get_part, place << 8 | data);
        let pair = vm.heap.pair(f.into(), Value::UNDEFINED);
        vm.put_new(proto, key, pair, attr::C | attr::ACCESSOR);
    }
    for name in common.split_ascii_whitespace() {
        if let Some((name, length, run)) = COMMON.iter().find(|m| m.0 == name) {
            vm.def_fn_data(proto, name, *length, *run, data);
        }
    }
    for (name, length, run) in own {
        vm.def_fn_data(proto, name, *length, *run, data);
    }
    vm.def_fn_data(ctor, "from", 1, from, data);
    if class != Class::MonthDay {
        vm.def_fn_data(ctor, "compare", 2, compare, data);
    }
    if class == Class::Instant {
        vm.def_fn(ctor, "fromEpochMilliseconds", 1, from_millis);
        vm.def_fn(ctor, "fromEpochNanoseconds", 1, from_nanos);
    }
}

#[inline(never)]
fn class_of(c: &Call) -> Class {
    CLASSES[(c.data & 7) as usize]
}
#[inline(never)]
fn this(vm: &mut Vm, c: &Call) -> Res<Thing> {
    receiver(vm, c, class_of(c))
}
/// A moment with its zone and calendar.
#[inline(never)]
fn this_zoned(vm: &mut Vm, c: &Call) -> Res<(i128, Rc<Tz>, Cal)> {
    match receiver(vm, c, Class::Zoned)? {
        Thing::Zoned(n, zone, cal) => Ok((n, zone, cal)),
        _ => Err(read::beyond(vm)),
    }
}
/// A date with its calendar, of a class that has both.
#[inline(never)]
fn dated(t: &Thing) -> (DateTime, Cal) {
    (t.at(), t.calendar().unwrap_or(Cal::Iso))
}

#[inline(never)]
fn big(vm: &mut Vm, n: i128) -> Value {
    let text = n.to_string();
    let parsed =
        crate::bigint::BigInt::string_to_bigint(crate::atom::View::Latin1(text.as_bytes()));
    parsed.map_or(Value::UNDEFINED, |b| vm.new_big(b))
}

fn get_part(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this(vm, c)?;
    let place = (c.data >> 8) as usize;
    if let Thing::Duration(d) = &t {
        return Ok(match place {
            38 => Value::int(d.sign()),
            39 => (d.sign() == 0).into(),
            _ => Value::num(d.0[place - 28]),
        });
    }
    let (at, cal) = dated(&t);
    if (16..22).contains(&place) {
        return Ok(Value::int(parts_of(at.time)[place - 16] as i32));
    }
    let number = |n: i64| Value::num(n as f64);
    match (place, &t) {
        (22, Thing::Instant(n) | Thing::Zoned(n, ..)) => {
            return Ok(number(n.div_euclid(1_000_000) as i64));
        }
        (23, Thing::Instant(n) | Thing::Zoned(n, ..)) => return Ok(big(vm, *n)),
        (24, Thing::Zoned(_, zone, _)) => return Ok(vm.new_str(&zone.id)),
        (25, Thing::Zoned(n, zone, _)) => {
            let text = text::write_offset(zone.offset(*n));
            return Ok(vm.new_str(&text));
        }
        (26, Thing::Zoned(n, zone, _)) => return Ok(number(zone.offset(*n))),
        (27, Thing::Zoned(_, zone, _)) => {
            let start = zone.day_start(vm, &at.day)?;
            let end = zone.day_start(vm, &at.day.plus(1))?;
            return Ok(Value::num(ratio(end - start, size_of(4))));
        }
        _ => {}
    }
    let d = cal.split(&at.day);
    let era = cal.era(&at.day, d.year);
    Ok(match place {
        0 => vm.new_str(cal.id()),
        1 => match era {
            Some((name, _)) => vm.new_str(name),
            None => Value::UNDEFINED,
        },
        2 => era.map_or(Value::UNDEFINED, |e| number(e.1)),
        3 => number(d.year),
        4 => number(d.month),
        5 => {
            let (n, leap) = cal.code(d.year, d.month);
            vm.new_str(&format!("M{n:02}{}", if leap { "L" } else { "" }))
        }
        6 => number(d.day),
        7 => number(at.day.week_day()),
        8 => {
            let first = cal.join(&super::calendar::Date {
                month: 1,
                day: 1,
                ..d
            });
            number(at.day.number() - first.number() + 1)
        }
        9 if cal == Cal::Iso => number(at.day.week().0),
        10 if cal == Cal::Iso => number(at.day.week().1),
        11 => Value::int(7),
        12 => number(cal.month_days(d.year, d.month)),
        13 => number(cal.year_days(d.year)),
        14 => number(cal.months(d.year)),
        15 => cal.is_leap(d.year).into(),
        _ => Value::UNDEFINED,
    })
}

// ---- Making them ----

#[inline(never)]
fn from(vm: &mut Vm, c: &Call) -> Res<Value> {
    let thing = convert(vm, class_of(c), c.arg(vm, 0), c.arg(vm, 1))?;
    Ok(make(vm, thing))
}
/// Anything a class can be made from, with the options that say how.
#[inline(never)]
fn convert(vm: &mut Vm, class: Class, v: Value, opts: Value) -> Res<Thing> {
    Ok(match class {
        Class::Duration => Thing::Duration(to_record(vm, v)?),
        Class::Instant => Thing::Instant(read::instant(vm, v)?),
        Class::Date => {
            let (day, cal) = read::date(vm, v, Some(opts))?;
            Thing::Date(day, cal)
        }
        Class::DateTime => {
            let (at, cal) = read::date_time(vm, v, opts)?;
            Thing::DateTime(at, cal)
        }
        Class::Time => Thing::Time(read::time(vm, v, Some(opts))?),
        Class::YearMonth => {
            let (day, cal) = read::year_month(vm, v, opts)?;
            Thing::YearMonth(day, cal)
        }
        Class::MonthDay => {
            let (day, cal) = read::month_day(vm, v, opts)?;
            Thing::MonthDay(day, cal)
        }
        Class::Zoned => {
            let (n, zone, cal) = zone::zoned(vm, v, opts)?;
            Thing::Zoned(n, zone, cal)
        }
    })
}
fn from_millis(vm: &mut Vm, c: &Call) -> Res<Value> {
    let x = vm.to_number(c.arg(vm, 0))?;
    if x.fract() != 0.0 || !x.is_finite() {
        return Err(vm.range_error("The number must be whole"));
    }
    let n = Some(x)
        .filter(|x| x.abs() <= 8.64e15)
        .map(|x| x as i128 * 1_000_000);
    let n = some(vm, n)?;
    Ok(make(vm, Thing::Instant(n)))
}
#[inline(never)]
fn from_nanos(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = moment_of(vm, c.arg(vm, 0))?;
    Ok(make(vm, Thing::Instant(n)))
}

fn compare(vm: &mut Vm, c: &Call) -> Res<Value> {
    let class = class_of(c);
    let undefined = Value::UNDEFINED;
    let a = convert(vm, class, c.arg(vm, 0), undefined)?;
    let b = convert(vm, class, c.arg(vm, 1), undefined)?;
    let order = match (&a, &b) {
        (Thing::Duration(a), Thing::Duration(b)) => {
            let opts = read::options(vm, c.arg(vm, 2))?;
            compare_durations(vm, a, b, &opts)?
        }
        (Thing::Instant(a), Thing::Instant(b)) | (Thing::Zoned(a, ..), Thing::Zoned(b, ..)) => {
            a.cmp(b)
        }
        _ => a.at().cmp(&b.at()),
    };
    Ok(Value::int(order as i32))
}
fn compare_durations(vm: &mut Vm, a: &Record, b: &Record, opts: &Options) -> Res<Ordering> {
    let start = zone::read_start(vm, opts)?;
    if a == b {
        return Ok(Ordering::Equal);
    }
    let largest = larger(largest_of(a), largest_of(b));
    let (x, y) = (Span::of(a), Span::of(b));
    if let (Start::Zoned(n, zone, cal), 0..=3) = (&start, largest) {
        let x = span::add_zoned(vm, *n, zone, *cal, &x, false)?;
        let y = span::add_zoned(vm, *n, zone, *cal, &y, false)?;
        return Ok(x.cmp(&y));
    }
    let mut times = [x.time, y.time];
    for (time, date) in times.iter_mut().zip([x.date, y.date]) {
        let mut days = date[3];
        if largest < 3 {
            let Start::Plain(day, cal) = &start else {
                return Err(needs_start(vm));
            };
            if date[..3] != [0; 3] {
                let later = cal.add(day, &[date[0], date[1], date[2], 0], false);
                days += some(vm, later)?.number() - day.number();
            }
        }
        *time += i128::from(days) * i128::from(DAY);
        if time.abs() >= super::duration::LIMIT {
            return Err(super::duration::out_of_range(vm));
        }
    }
    Ok(times[0].cmp(&times[1]))
}
#[cold]
#[inline(never)]
fn needs_start(vm: &mut Vm) -> crate::value::Throw {
    vm.range_error("Years, months and weeks have no fixed length: give relativeTo")
}

fn equals(vm: &mut Vm, c: &Call) -> Res<Value> {
    let a = this(vm, c)?;
    let b = convert(vm, class_of(c), c.arg(vm, 0), Value::UNDEFINED)?;
    let same = match (&a, &b) {
        (Thing::Instant(a), Thing::Instant(b)) => a == b,
        (Thing::Zoned(a, z, x), Thing::Zoned(b, w, y)) => a == b && z.same(w) && x == y,
        _ => a.at() == b.at() && a.calendar() == b.calendar(),
    };
    Ok(same.into())
}

fn value_of(vm: &mut Vm, _: &Call) -> Res<Value> {
    Err(vm.type_error("Use compare or equals to compare Temporal objects"))
}

// ---- Changing fields ----

#[inline(never)]
fn with(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this(vm, c)?;
    if let Thing::Duration(d) = &t {
        let given = super::duration::read_partial(vm, c.arg(vm, 0))?;
        let mut out = d.0;
        for (n, new) in out.iter_mut().zip(given) {
            *n = new.unwrap_or(*n);
        }
        let d = checked(vm, Record(out))?;
        return Ok(make(vm, Thing::Duration(d)));
    }
    let o = read::plain_object(vm, c.arg(vm, 0))?;
    let (at, cal) = dated(&t);
    let want = match t {
        Thing::Date(..) | Thing::MonthDay(..) => DATE,
        Thing::YearMonth(..) => YEAR | MONTH,
        Thing::Time(_) => TIME,
        Thing::Zoned(..) => DATE | TIME | OFFSET,
        _ => DATE | TIME,
    };
    // What a month and day has no year for has to be given in full.
    let own = match t {
        Thing::MonthDay(..) => want & !YEAR,
        _ => want,
    };
    let new = read::fields(vm, cal, o, want | PARTIAL)?;
    let mut f = read::Fields::of(cal, &at.day, own);
    f.time = parts_of(at.time).map(Some);
    let f = f.with(cal, new);
    let opts = read::options(vm, c.arg(vm, 1))?;
    let made = match t {
        Thing::Zoned(n, zone, _) => {
            let choice = zone::read_choice(vm, &opts)?;
            let wish = zone::read_wish(vm, &opts, "prefer")?;
            let reject = read::rejects(vm, &opts)?;
            let day = f.day(vm, cal, reject)?;
            let time = Some(f.time(vm, reject)?);
            let given = Given::Offset(f.offset.unwrap_or_else(|| zone.offset(n)));
            let n = zone::interpret(vm, &day, time, given, &zone, choice, wish, false)?;
            Thing::Zoned(n, zone, cal)
        }
        _ => {
            let reject = read::rejects(vm, &opts)?;
            match t {
                Thing::Time(_) => Thing::Time(f.time(vm, reject)?),
                Thing::Date(..) => Thing::Date(f.day(vm, cal, reject)?, cal),
                Thing::YearMonth(..) => Thing::YearMonth(f.first_day(vm, cal, reject)?, cal),
                Thing::MonthDay(..) => Thing::MonthDay(f.month_day(vm, cal, reject)?, cal),
                _ => {
                    let day = f.day(vm, cal, reject)?;
                    let at = DateTime::new(day, f.time(vm, reject)?);
                    Thing::DateTime(some(vm, Some(at).filter(DateTime::in_limits))?, cal)
                }
            }
        }
    };
    Ok(make(vm, made))
}

fn with_calendar(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this(vm, c)?;
    let v = c.arg(vm, 0);
    let cal = read::calendar(vm, v)?;
    let made = match t {
        Thing::Date(day, _) => Thing::Date(day, cal),
        Thing::DateTime(at, _) => Thing::DateTime(at, cal),
        Thing::Zoned(n, zone, _) => Thing::Zoned(n, zone, cal),
        other => other,
    };
    Ok(make(vm, made))
}

/// A time that may be left out.
#[inline(never)]
fn time_or_none(vm: &mut Vm, v: Value) -> Res<Option<i64>> {
    if v.is_undefined() {
        return Ok(None);
    }
    read::time(vm, v, None).map(Some)
}
fn with_time(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this(vm, c)?;
    let time = time_or_none(vm, c.arg(vm, 0))?;
    let made = match t {
        Thing::Zoned(n, zone, cal) => {
            let day = zone.local(n).day;
            let n = match time {
                Some(time) => zone.moment(vm, &DateTime::new(day, time), "compatible")?,
                None => zone.day_start(vm, &day)?,
            };
            Thing::Zoned(n, zone, cal)
        }
        _ => {
            let (at, cal) = dated(&t);
            let at = DateTime::new(at.day, time.unwrap_or(0));
            Thing::DateTime(some(vm, Some(at).filter(DateTime::in_limits))?, cal)
        }
    };
    Ok(make(vm, made))
}

// ---- Adding ----

#[inline(never)]
fn add(vm: &mut Vm, c: &Call) -> Res<Value> {
    add_signed(vm, c, 1.0)
}
fn subtract(vm: &mut Vm, c: &Call) -> Res<Value> {
    add_signed(vm, c, -1.0)
}
#[inline(never)]
fn times(d: &Record, sign: f64) -> Record {
    // Minus nought is nought.
    Record(d.0.map(|n| n * sign + 0.0))
}
#[inline(never)]
fn add_signed(vm: &mut Vm, c: &Call, sign: f64) -> Res<Value> {
    let t = this(vm, c)?;
    let d = to_record(vm, c.arg(vm, 0))?;
    let d = times(&d, sign);
    let largest = largest_of(&d);
    let made = match t {
        Thing::Duration(own) => {
            let largest = larger(largest, largest_of(&own));
            if largest < 3 {
                return Err(needs_start(vm));
            }
            let time = Span::of_hours(&own).time + Span::of_hours(&d).time;
            Thing::Duration(Span::new([0; 4], time).record(vm, largest)?)
        }
        Thing::Instant(n) => {
            if largest < 4 {
                return Err(vm.range_error("A moment has no calendar to add days with"));
            }
            let n = n + d.nanos(4);
            Thing::Instant(some(vm, Some(n).filter(is_moment))?)
        }
        Thing::Time(time) => {
            let sum = i128::from(time) + d.nanos(4) % i128::from(DAY);
            Thing::Time(sum.rem_euclid(i128::from(DAY)) as i64)
        }
        _ => {
            let reject = read::overflow(vm, c.arg(vm, 1))?;
            let span = Span::of(&d);
            match t {
                Thing::Zoned(n, zone, cal) => {
                    let n = span::add_zoned(vm, n, &zone, cal, &span, reject)?;
                    Thing::Zoned(n, zone, cal)
                }
                Thing::YearMonth(day, cal) => {
                    if span.date[2..] != [0, 0] || span.time != 0 {
                        return Err(vm.range_error("Only years and months can be added to a month"));
                    }
                    let first = read::Fields::of(cal, &day, YEAR | MONTH);
                    let first = first.first_day(vm, cal, false)?;
                    some(vm, Some(first).filter(Day::in_limits))?;
                    let day = cal.add(&first, &span.date, reject);
                    Thing::YearMonth(some(vm, day)?, cal)
                }
                Thing::DateTime(at, cal) => {
                    let sum = i128::from(at.time) + span.time;
                    let mut date = span.date;
                    date[3] += sum.div_euclid(i128::from(DAY)) as i64;
                    let day = some(vm, cal.add(&at.day, &date, reject))?;
                    let at = DateTime::new(day, sum.rem_euclid(i128::from(DAY)) as i64);
                    Thing::DateTime(some(vm, Some(at).filter(DateTime::in_limits))?, cal)
                }
                _ => {
                    let (at, cal) = dated(&t);
                    let mut date = span.date;
                    date[3] += (span.time / i128::from(DAY)) as i64;
                    Thing::Date(some(vm, cal.add(&at.day, &date, reject))?, cal)
                }
            }
        }
    };
    Ok(make(vm, made))
}

// ---- Differences ----

/// `GetDifferenceSettings`
#[inline(never)]
fn settings(
    vm: &mut Vm,
    opts: Value,
    back: bool,
    units: (usize, usize),
    usual_smallest: usize,
    usual_largest: usize,
) -> Res<Rounding> {
    let o = read::options(vm, opts)?;
    let largest = read::unit(vm, &o, "largestUnit")?;
    let step = read::increment(vm, &o)?;
    let mode = read::rounding_mode(vm, &o, Mode::Trunc)?;
    let smallest = read::unit(vm, &o, "smallestUnit")?;
    let largest = largest.filter(|u| *u != AUTO);
    read::check_unit(vm, largest, units.0, units.1)?;
    read::check_unit(vm, smallest, units.0, units.1)?;
    let smallest = smallest.unwrap_or(usual_smallest);
    let largest = largest.unwrap_or(larger(usual_largest, smallest));
    if largest > smallest {
        return Err(wrong_order(vm));
    }
    if let Some(whole) = read::whole_of(smallest) {
        read::check_increment(vm, step, whole, false)?;
    }
    Ok(Rounding {
        largest,
        smallest,
        step,
        mode: if back { mirrored(mode) } else { mode },
    })
}
#[cold]
#[inline(never)]
fn wrong_order(vm: &mut Vm) -> crate::value::Throw {
    vm.range_error("largestUnit must not be smaller than smallestUnit")
}

#[inline(never)]
fn until(vm: &mut Vm, c: &Call) -> Res<Value> {
    difference(vm, c, false)
}
fn since(vm: &mut Vm, c: &Call) -> Res<Value> {
    difference(vm, c, true)
}
#[inline(never)]
fn difference(vm: &mut Vm, c: &Call, back: bool) -> Res<Value> {
    let a = this(vm, c)?;
    let b = convert(vm, class_of(c), c.arg(vm, 0), Value::UNDEFINED)?;
    if a.calendar() != b.calendar() {
        return Err(vm.range_error("The two have different calendars"));
    }
    let (units, smallest, largest) = match a {
        Thing::Date(..) => ((0, 3), 3, 3),
        Thing::DateTime(..) => ((0, 9), 9, 3),
        Thing::Zoned(..) => ((0, 9), 9, 4),
        Thing::YearMonth(..) => ((0, 1), 1, 0),
        Thing::Instant(_) => ((4, 9), 9, 6),
        _ => ((4, 9), 9, 4),
    };
    let r = settings(vm, c.arg(vm, 1), back, units, smallest, largest)?;
    let (at, cal) = dated(&a);
    let mut frame = Frame {
        at,
        cal,
        zone: None,
    };
    let mut largest = r.largest;
    let span = match (&a, &b) {
        (Thing::Instant(a), Thing::Instant(b)) => between_moments(vm, *a, *b, &r)?,
        (Thing::Time(a), Thing::Time(b)) => {
            between_moments(vm, i128::from(*a), i128::from(*b), &r)?
        }
        (Thing::Zoned(a, zone, _), Thing::Zoned(b, other, _)) => {
            if largest < 4 {
                if !zone.same(other) {
                    return Err(vm.range_error("Days of two time zones cannot be compared"));
                }
                largest = 4;
            }
            span::until_zoned(vm, (*a, *b), zone, cal, &r)?
        }
        (Thing::DateTime(..), _) => frame.until(vm, &b.at(), &r)?,
        _ => {
            let mut to = b.at();
            if at == to {
                Span::default()
            } else {
                if let Thing::YearMonth(..) = a {
                    for at in [&mut frame.at, &mut to] {
                        let first = read::Fields::of(cal, &at.day, YEAR | MONTH);
                        at.day = first.first_day(vm, cal, false)?;
                        some(vm, Some(at.day).filter(Day::in_limits))?;
                    }
                }
                let date = cal.until(&frame.at.day, &to.day, r.largest);
                let span = Span::new(date, 0);
                if r.step == 1 && r.smallest == smallest {
                    span
                } else {
                    let ends = (frame.at.nanos(), to.nanos());
                    frame.round(vm, span, ends, &r)?
                }
            }
        }
    };
    let d = span.record(vm, largest)?;
    let d = if back { times(&d, -1.0) } else { d };
    Ok(make(vm, Thing::Duration(d)))
}

// ---- Rounding ----

fn round_it(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this(vm, c)?;
    let opts = read::options_or_word(vm, c.arg(vm, 0), "smallestUnit")?;
    if let Thing::Duration(d) = &t {
        let d = round_duration(vm, d, &opts)?;
        return Ok(make(vm, Thing::Duration(d)));
    }
    let step = read::increment(vm, &opts)?;
    let mode = read::rounding_mode(vm, &opts, Mode::HalfExpand)?;
    let Some(unit) = read::unit(vm, &opts, "smallestUnit")? else {
        return Err(vm.range_error("smallestUnit is needed"));
    };
    let dated_too = matches!(t, Thing::DateTime(..) | Thing::Zoned(..));
    read::check_unit(vm, Some(unit), if dated_too { 3 } else { 4 }, 9)?;
    if let Thing::Instant(n) = t {
        let whole = i128::from(DAY) / size_of(unit);
        read::check_increment(vm, step, whole as i64, true)?;
        let n = round_moment(n, size_of(unit) * i128::from(step), mode);
        let n = some(vm, Some(n).filter(is_moment))?;
        return Ok(make(vm, Thing::Instant(n)));
    }
    match read::whole_of(unit) {
        Some(whole) => read::check_increment(vm, step, whole, false)?,
        None => read::check_increment(vm, step, 1, true)?,
    }
    let step = size_of(unit) * i128::from(step);
    if let (Thing::Zoned(n, zone, cal), 3) = (&t, unit) {
        let day = zone.local(*n).day;
        let start = zone.day_start(vm, &day)?;
        let end = zone.day_start(vm, &day.plus(1))?;
        // Clocks that go back over midnight make a day begin twice; the time
        // after that still belongs to the first.
        let past = (n - start).min(end - start - 1);
        let n = start + round(past, (end - start).max(1), mode);
        let n = some(vm, Some(n).filter(is_moment))?;
        return Ok(make(vm, Thing::Zoned(n, zone.clone(), *cal)));
    }
    let (at, cal) = dated(&t);
    let time = round(at.time.into(), step, mode);
    let day = at.day.plus(time.div_euclid(i128::from(DAY)) as i64);
    let rounded = DateTime::new(day, time.rem_euclid(i128::from(DAY)) as i64);
    let made = match t {
        Thing::Time(_) => Thing::Time(rounded.time),
        Thing::Zoned(n, zone, _) => {
            let given = Given::Offset(zone.offset(n));
            let time = Some(rounded.time);
            let choice = "compatible";
            let n = zone::interpret(vm, &day, time, given, &zone, choice, "prefer", false)?;
            Thing::Zoned(n, zone, cal)
        }
        _ => Thing::DateTime(some(vm, Some(rounded).filter(DateTime::in_limits))?, cal),
    };
    Ok(make(vm, made))
}

// ---- Lengths of time ----

/// `DefaultTemporalLargestUnit`
#[inline(never)]
fn largest_of(d: &Record) -> usize {
    d.0.iter().position(|n| *n != 0.0).unwrap_or(9)
}
fn negated(vm: &mut Vm, c: &Call) -> Res<Value> {
    if let Thing::Duration(d) = this(vm, c)? {
        return Ok(make(vm, Thing::Duration(times(&d, -1.0))));
    }
    Ok(Value::UNDEFINED)
}
#[inline(never)]
fn abs(vm: &mut Vm, c: &Call) -> Res<Value> {
    if let Thing::Duration(d) = this(vm, c)? {
        return Ok(make(vm, Thing::Duration(Record(d.0.map(f64::abs)))));
    }
    Ok(Value::UNDEFINED)
}

/// Where a duration ends that starts on a day, days being 24 hours.
#[inline(never)]
fn end_from(vm: &mut Vm, day: &Day, cal: Cal, d: &Record) -> Res<DateTime> {
    let mut span = Span::of(d);
    let days = span.time.div_euclid(i128::from(DAY)) as i64;
    span.date[3] += days;
    let end = some(vm, cal.add(day, &span.date, false))?;
    Ok(DateTime::new(
        end,
        span.time.rem_euclid(i128::from(DAY)) as i64,
    ))
}

fn round_duration(vm: &mut Vm, d: &Record, opts: &Options) -> Res<Record> {
    let largest = read::unit(vm, opts, "largestUnit")?;
    let start = zone::read_start(vm, opts)?;
    let step = read::increment(vm, opts)?;
    let mode = read::rounding_mode(vm, opts, Mode::HalfExpand)?;
    let smallest = read::unit(vm, opts, "smallestUnit")?;
    read::check_unit(vm, smallest, 0, 9)?;
    if largest.is_none() && smallest.is_none() {
        return Err(vm.range_error("smallestUnit or largestUnit is needed"));
    }
    let smallest = smallest.unwrap_or(9);
    let own = largest_of(d);
    let largest = largest
        .filter(|u| *u != AUTO)
        .unwrap_or(larger(own, smallest));
    if largest > smallest {
        return Err(wrong_order(vm));
    }
    if let Some(whole) = read::whole_of(smallest) {
        read::check_increment(vm, step, whole, false)?;
    }
    if step > 1 && largest != smallest && smallest < 4 {
        return Err(vm.range_error("A larger unit cannot be shown beside such steps"));
    }
    let r = Rounding {
        largest,
        smallest,
        step,
        mode,
    };
    match start {
        Start::Zoned(n, zone, cal) => {
            let end = span::add_zoned(vm, n, &zone, cal, &Span::of(d), false)?;
            let span = span::until_zoned(vm, (n, end), &zone, cal, &r)?;
            span.record(vm, if largest < 4 { 4 } else { largest })
        }
        Start::Plain(day, cal) => {
            let end = end_from(vm, &day, cal, d)?;
            let frame = Frame {
                at: DateTime::new(day, 0),
                cal,
                zone: None,
            };
            frame.until(vm, &end, &r)?.record(vm, largest)
        }
        Start::Nothing if own < 3 || largest < 3 => Err(needs_start(vm)),
        Start::Nothing => {
            let time = Span::of_hours(d).time;
            let time = round_time(vm, time, size_of(smallest) * i128::from(step), mode)?;
            Span::new([0; 4], time).record(vm, largest)
        }
    }
}

#[inline(never)]
fn total(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this(vm, c)?;
    let Thing::Duration(d) = t else {
        return Ok(Value::UNDEFINED);
    };
    let opts = read::options_or_word(vm, c.arg(vm, 0), "unit")?;
    let start = zone::read_start(vm, &opts)?;
    let Some(unit) = read::unit(vm, &opts, "unit")? else {
        return Err(vm.range_error("The option unit is needed"));
    };
    read::check_unit(vm, Some(unit), 0, 9)?;
    let x = match start {
        Start::Zoned(n, zone, cal) => {
            let end = span::add_zoned(vm, n, &zone, cal, &Span::of(&d), false)?;
            span::total_zoned(vm, (n, end), &zone, cal, unit)?
        }
        Start::Plain(day, cal) => {
            let end = end_from(vm, &day, cal, &d)?;
            let frame = Frame {
                at: DateTime::new(day, 0),
                cal,
                zone: None,
            };
            frame.total_until(vm, &end, unit)?
        }
        Start::Nothing if largest_of(&d) < 3 || unit < 3 => return Err(needs_start(vm)),
        Start::Nothing => ratio(Span::of_hours(&d).time, size_of(unit)),
    };
    Ok(Value::num(x))
}

// ---- From one class to another ----

fn to_plain_date(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (at, cal) = dated(&this(vm, c)?);
    Ok(make(vm, Thing::Date(at.day, cal)))
}
fn to_time(vm: &mut Vm, c: &Call) -> Res<Value> {
    let at = this(vm, c)?.at();
    Ok(make(vm, Thing::Time(at.time)))
}
fn to_date_time(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (at, cal) = dated(&this(vm, c)?);
    Ok(make(vm, Thing::DateTime(at, cal)))
}
fn to_instant(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, ..) = this_zoned(vm, c)?;
    Ok(make(vm, Thing::Instant(n)))
}
fn to_year_month(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (at, cal) = dated(&this(vm, c)?);
    let f = read::Fields::of(cal, &at.day, YEAR | MONTH);
    let day = f.first_day(vm, cal, false)?;
    Ok(make(vm, Thing::YearMonth(day, cal)))
}
fn to_month_day(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (at, cal) = dated(&this(vm, c)?);
    let f = read::Fields::of(cal, &at.day, MONTH | read::DAY);
    let day = f.month_day(vm, cal, false)?;
    Ok(make(vm, Thing::MonthDay(day, cal)))
}
fn date_to_date_time(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (at, cal) = dated(&this(vm, c)?);
    let time = time_or_none(vm, c.arg(vm, 0))?.unwrap_or(0);
    let at = DateTime::new(at.day, time);
    let at = some(vm, Some(at).filter(DateTime::in_limits))?;
    Ok(make(vm, Thing::DateTime(at, cal)))
}
fn date_to_zoned(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (at, cal) = dated(&this(vm, c)?);
    let zone = c.arg(vm, 0);
    if let Some(o) = zone.as_object() {
        let key = vm.intern("timeZone");
        let own = vm.get(o, key)?;
        if !own.is_undefined() {
            vm.root(own);
            // The zone is looked at before the time is asked for.
            let zone = zone::read(vm, own)?;
            let key = vm.intern("plainTime");
            let time = vm.get(o, key)?;
            return zoned_at(vm, &at.day, cal, zone, time);
        }
    }
    let zone = zone::read(vm, zone)?;
    zoned_at(vm, &at.day, cal, zone, Value::UNDEFINED)
}
#[inline(never)]
fn zoned_at(vm: &mut Vm, day: &Day, cal: Cal, zone: Rc<Tz>, time: Value) -> Res<Value> {
    let n = match time_or_none(vm, time)? {
        None => zone.day_start(vm, day)?,
        Some(time) => {
            let at = DateTime::new(*day, time);
            some(vm, Some(at).filter(DateTime::in_limits))?;
            zone.moment(vm, &at, "compatible")?
        }
    };
    Ok(make(vm, Thing::Zoned(n, zone, cal)))
}
fn date_time_to_zoned(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (at, cal) = dated(&this(vm, c)?);
    let zone = zone::read(vm, c.arg(vm, 0))?;
    let opts = read::options(vm, c.arg(vm, 1))?;
    let choice = zone::read_choice(vm, &opts)?;
    let n = zone.moment(vm, &at, choice)?;
    Ok(make(vm, Thing::Zoned(n, zone, cal)))
}
fn instant_to_zoned(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this(vm, c)?;
    let zone = zone::read(vm, c.arg(vm, 0))?;
    if let Thing::Instant(n) = t {
        return Ok(make(vm, Thing::Zoned(n, zone, Cal::Iso)));
    }
    Ok(Value::UNDEFINED)
}
/// A month with a day, or a month and day with a year.
fn complete(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this(vm, c)?;
    let Some(o) = c.arg(vm, 0).as_object() else {
        return Err(vm.type_error("What is missing must come in an object"));
    };
    let (at, cal) = dated(&t);
    let (own, more) = match t {
        Thing::YearMonth(..) => (YEAR | MONTH, read::DAY),
        _ => (MONTH | read::DAY, YEAR),
    };
    let new = read::fields(vm, cal, o, more)?;
    let f = read::Fields::of(cal, &at.day, own).with(cal, new);
    let day = f.day(vm, cal, false)?;
    Ok(make(vm, Thing::Date(day, cal)))
}

// ---- Zoned only ----

fn with_zone(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, _, cal) = this_zoned(vm, c)?;
    let zone = zone::read(vm, c.arg(vm, 0))?;
    Ok(make(vm, Thing::Zoned(n, zone, cal)))
}
fn start_of_day(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, zone, cal) = this_zoned(vm, c)?;
    let n = zone.day_start(vm, &zone.local(n).day)?;
    Ok(make(vm, Thing::Zoned(n, zone, cal)))
}
fn transition(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, zone, cal) = this_zoned(vm, c)?;
    let opts = read::options_or_word(vm, c.arg(vm, 0), "direction")?;
    let words = ["next", "previous"];
    let n = match opts.one_of(vm, "direction", &words)? {
        Some("next") => zone.next_change(n),
        Some(_) => zone.last_change(n),
        None => return Err(vm.range_error("The option direction is needed")),
    };
    Ok(match n.filter(is_moment) {
        Some(n) => make(vm, Thing::Zoned(n, zone, cal)),
        None => Value::NULL,
    })
}

// ---- Now ----

pub fn define_now(vm: &mut Vm, now: Obj) {
    let all: [(&str, Option<Class>); 6] = [
        ("timeZoneId", None),
        ("instant", Some(Class::Instant)),
        ("plainDateTimeISO", Some(Class::DateTime)),
        ("zonedDateTimeISO", Some(Class::Zoned)),
        ("plainDateISO", Some(Class::Date)),
        ("plainTimeISO", Some(Class::Time)),
    ];
    for (name, class) in all {
        let data = class.map_or(8, |c| c as u32);
        vm.def_fn_data(now, name, 0, tell_now, data);
    }
}
/// The zone of the device.
#[inline(never)]
pub fn own_zone(vm: &Vm) -> Rc<Tz> {
    let (zone, id) = crate::builtins::intl::own_zone(vm);
    Tz::new(zone, id)
}
fn tell_now(vm: &mut Vm, c: &Call) -> Res<Value> {
    if c.data == 8 {
        let id = own_zone(vm).id.clone();
        return Ok(vm.new_str(&id));
    }
    let class = class_of(c);
    let v = c.arg(vm, 0);
    let zone = if class == Class::Instant || v.is_undefined() {
        own_zone(vm)
    } else {
        zone::read(vm, v)?
    };
    let n = (vm.clock)().floor() as i128 * 1_000_000;
    let at = zone.local(n);
    let made = match class {
        Class::Instant => Thing::Instant(n),
        Class::DateTime => Thing::DateTime(at, Cal::Iso),
        Class::Date => Thing::Date(at.day, Cal::Iso),
        Class::Time => Thing::Time(at.time),
        _ => Thing::Zoned(n, zone, Cal::Iso),
    };
    Ok(make(vm, made))
}
/// `Date.prototype.toTemporalInstant`
pub fn instant_at(vm: &mut Vm, ms: f64) -> Res<Value> {
    let n = Some(ms)
        .filter(|t| t.is_finite())
        .map(|t| t as i128 * 1_000_000);
    let n = some(vm, n)?;
    Ok(make(vm, Thing::Instant(n)))
}

// ---- As text ----

/// How the names of the calendar and the zone are shown.
#[derive(Clone, Copy, PartialEq)]
struct Names {
    calendar: &'static str,
    zone: &'static str,
    offset: bool,
}
const USUAL: Names = Names {
    calendar: "auto",
    zone: "auto",
    offset: true,
};
fn calendar_note(cal: Cal, how: &str) -> String {
    let mark = match how {
        "never" => return String::new(),
        "auto" if cal == Cal::Iso => return String::new(),
        "critical" => "!",
        _ => "",
    };
    format!("[{mark}u-ca={}]", cal.id())
}
fn read_calendar_name(vm: &mut Vm, o: &Options) -> Res<&'static str> {
    let words = ["auto", "always", "never", "critical"];
    o.choice(vm, "calendarName", &words, "auto")
}

/// The text of anything but a duration.
#[inline(never)]
fn write(t: &Thing, names: Names, precision: Precision) -> String {
    let (at, cal) = dated(t);
    let note = calendar_note(cal, names.calendar);
    // The part of the date the calendar leaves out is only told where another
    // calendar needs it.
    let whole = cal != Cal::Iso || matches!(names.calendar, "always" | "critical");
    match t {
        Thing::Date(day, _) => text::write_day(day) + &note,
        Thing::YearMonth(day, _) | Thing::MonthDay(day, _) => {
            let text = text::write_day(day);
            let cut = text.len()
                - if matches!(t, Thing::YearMonth(..)) {
                    3
                } else {
                    5
                };
            let text = match t {
                _ if whole => &text[..],
                Thing::YearMonth(..) => &text[..cut],
                _ => &text[cut..],
            };
            text.to_owned() + &note
        }
        Thing::Time(time) => text::write_time(*time, precision),
        Thing::Instant(_) => text::write_date_time(&at, precision) + "Z",
        Thing::Zoned(n, zone, _) => {
            let mut out = text::write_date_time(&at, precision);
            if names.offset {
                out += &minutes_from_utc(zone, *n);
            }
            if names.zone != "never" {
                let mark = if names.zone == "critical" { "!" } else { "" };
                out += &format!("[{mark}{}]", zone.id);
            }
            out + &note
        }
        _ => text::write_date_time(&at, precision) + &note,
    }
}
/// The distance from UTC in whole minutes.
#[inline(never)]
fn minutes_from_utc(zone: &Tz, n: i128) -> String {
    let near = round(zone.offset(n).into(), 60_000_000_000, Mode::HalfExpand);
    text::write_offset(near as i64)
}

fn to_json(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this(vm, c)?;
    let text = match &t {
        Thing::Duration(d) => write_duration(d, Precision::Auto),
        _ => write(&t, USUAL, Precision::Auto),
    };
    Ok(vm.new_str(&text))
}

#[inline(never)]
fn to_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this(vm, c)?;
    let o = read::options(vm, c.arg(vm, 0))?;
    let mut names = USUAL;
    if t.calendar().is_some() {
        names.calendar = read_calendar_name(vm, &o)?;
    }
    if matches!(
        t,
        Thing::Date(..) | Thing::YearMonth(..) | Thing::MonthDay(..)
    ) {
        let text = write(&t, names, Precision::Auto);
        return Ok(vm.new_str(&text));
    }
    let is_zoned = matches!(t, Thing::Zoned(..));
    let digits = read::digits(vm, &o)?;
    if is_zoned {
        names.offset = o.choice(vm, "offset", &["auto", "never"], "auto")? == "auto";
    }
    let mode = read::rounding_mode(vm, &o, Mode::Trunc)?;
    let unit = read::unit(vm, &o, "smallestUnit")?;
    let mut zone = None;
    if is_zoned {
        let words = ["auto", "never", "critical"];
        names.zone = o.choice(vm, "timeZoneName", &words, "auto")?;
    } else if matches!(t, Thing::Instant(_)) {
        let v = o.get(vm, "timeZone")?;
        // An hour is refused before the zone is looked at.
        read::precision(vm, unit, digits)?;
        if !v.is_undefined() {
            zone = Some(zone::read(vm, v)?);
        }
    }
    let (precision, step) = read::precision(vm, unit, digits)?;
    let step = i128::from(step);
    let text = match t {
        Thing::Duration(d) => {
            if precision == Precision::Minute {
                return Err(vm.range_error("A duration cannot be cut at the minute"));
            }
            let mut d = d;
            if step > 1 {
                let mut span = Span::of(&d);
                span.time = round_time(vm, span.time, step, mode)?;
                d = span.record(vm, larger(largest_of(&d), 6))?;
            }
            write_duration(&d, precision)
        }
        Thing::Instant(n) => {
            let n = round_moment(n, step, mode);
            let n = some(vm, Some(n).filter(is_moment))?;
            match zone {
                None => write(&Thing::Instant(n), names, precision),
                Some(zone) => {
                    text::write_date_time(&zone.local(n), precision) + &minutes_from_utc(&zone, n)
                }
            }
        }
        Thing::Zoned(n, zone, cal) => {
            let n = round_moment(n, step, mode);
            write(&Thing::Zoned(n, zone, cal), names, precision)
        }
        Thing::Time(time) => {
            let time = round(time.into(), step, mode) as i64 % DAY;
            write(&Thing::Time(time), names, precision)
        }
        _ => {
            let (at, cal) = dated(&t);
            let at = DateTime::from_nanos(round_moment(at.nanos(), step, mode));
            some(vm, Some(at).filter(DateTime::in_limits))?;
            write(&Thing::DateTime(at, cal), names, precision)
        }
    };
    Ok(vm.new_str(&text))
}

/// `TemporalDurationToString`
#[inline(never)]
fn write_duration(d: &Record, precision: Precision) -> String {
    let mut out = String::from(if d.sign() < 0 { "-P" } else { "P" });
    let plain = |x: f64| format!("{:.0}", x.abs());
    let mut put = |letters: &str, from: usize| {
        for (letter, n) in letters.chars().zip(&d.0[from..]) {
            if *n != 0.0 {
                out += &plain(*n);
                out.push(letter);
            }
        }
        out.clone()
    };
    let date = put("YMWD", 0);
    let all = put("HM", 4);
    let clock = all[date.len()..].to_owned();
    // All that is smaller than a minute is told in seconds.
    let nanos = d.nanos(6).unsigned_abs();
    let mut time = clock;
    if nanos != 0 || largest_of(d) >= 6 || precision != Precision::Auto {
        time += &(nanos / 1_000_000_000).to_string();
        time += &text::write_fraction((nanos % 1_000_000_000) as i64, precision);
        time.push('S');
    }
    if time.is_empty() {
        return date;
    }
    format!("{date}T{time}")
}

#[inline(never)]
fn to_locale_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this(vm, c)?;
    let (locales, options) = (c.arg(vm, 0), c.arg(vm, 1));
    if let Thing::Duration(d) = &t {
        return crate::builtins::intl::duration_to_locale_string(vm, d, locales, options);
    }
    crate::builtins::intl::thing_to_locale_string(vm, &t, locales, options)
}
