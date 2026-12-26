//! `Date`.
//!
//! Every setter reads the time value before it converts its arguments, and
//! converts all of them even when the date turns out to be invalid: scripts can
//! watch both.

use super::intl::{self, DateParts};
use crate::atom::{sym, Atom};
use crate::data::Kind;
use crate::date;
use crate::shape::attr;
use crate::value::{Obj, Res, Value};
use crate::vm::{Call, Hint, Vm};

/// Set in [`Call::data`] of the methods that work in UTC.
const UTC: u32 = 16;

// What a getter gives, and the first field a setter takes. The setters' fields
// follow each other upwards in the order of their arguments.
const YEAR: u32 = 0;
const MONTH: u32 = 1;
const DATE: u32 = 2;
const HOURS: u32 = 3;
const MINUTES: u32 = 4;
const SECONDS: u32 = 5;
const MILLISECONDS: u32 = 6;
const WEEK_DAY: u32 = 7;
const SHORT_YEAR: u32 = 8;

pub(crate) fn init(vm: &mut Vm) {
    let proto = vm.new_object();
    vm.intr.date_proto = proto;
    let ctor = vm.def_class("Date", 7, construct, proto);
    vm.def_fn(ctor, "now", 0, now);
    vm.def_fn(ctor, "parse", 1, parse);
    vm.def_fn(ctor, "UTC", 7, utc);

    vm.def_fn(proto, "toString", 0, to_string);
    vm.def_fn(proto, "toDateString", 0, to_date_string);
    vm.def_fn(proto, "toTimeString", 0, to_time_string);
    vm.def_fn(proto, "toISOString", 0, to_iso_string);
    let to_utc = vm.def_fn(proto, "toUTCString", 0, to_utc_string);
    // Two names for one function.
    vm.def_value(proto, "toGMTString", to_utc.into(), attr::HIDDEN);
    vm.def_fn(proto, "toLocaleString", 0, to_locale_string);
    vm.def_fn(proto, "toLocaleDateString", 0, to_locale_date_string);
    vm.def_fn(proto, "toLocaleTimeString", 0, to_locale_time_string);
    vm.def_fn(proto, "toJSON", 1, to_json);
    vm.def_fn(proto, "getTime", 0, get_time);
    vm.def_fn(proto, "valueOf", 0, get_time);
    vm.def_fn(proto, "getTimezoneOffset", 0, get_timezone_offset);
    vm.def_fn(proto, "toTemporalInstant", 0, to_temporal_instant);
    vm.def_fn(proto, "setTime", 1, set_time);
    vm.def_fn_data(proto, "getYear", 0, get, SHORT_YEAR);
    vm.def_fn(proto, "setYear", 1, set_year);

    let fields = [
        ("FullYear", 3, YEAR),
        ("Month", 2, MONTH),
        ("Date", 1, DATE),
        ("Hours", 4, HOURS),
        ("Minutes", 3, MINUTES),
        ("Seconds", 2, SECONDS),
        ("Milliseconds", 1, MILLISECONDS),
        ("Day", 0, WEEK_DAY),
    ];
    for (name, length, field) in fields {
        vm.def_fn_data(proto, &format!("get{name}"), 0, get, field);
        vm.def_fn_data(proto, &format!("getUTC{name}"), 0, get, field | UTC);
        if field != WEEK_DAY {
            vm.def_fn_data(proto, &format!("set{name}"), length, set, field);
            vm.def_fn_data(proto, &format!("setUTC{name}"), length, set, field | UTC);
        }
    }

    let name = vm.intern("[Symbol.toPrimitive]");
    let f = vm.new_native(name, 1, to_primitive);
    vm.put_new(proto, sym::TO_PRIMITIVE, f.into(), attr::C);
}

fn text(vm: &mut Vm, s: &str) -> Res<Value> {
    Ok(vm.new_str(s))
}

/// The date the method was called on, and its time value.
fn this_date(vm: &mut Vm, c: &Call) -> Res<(Obj, f64)> {
    if let Some(o) = c.this.as_object() {
        if let Kind::Date(t) = vm.heap.obj(o).kind {
            return Ok((o, t.0));
        }
    }
    let name = match vm.heap.obj(c.func).kind {
        Kind::Native { id, .. } => vm.heap.atoms.text(vm.natives[id as usize].name),
        _ => String::new(),
    };
    Err(vm.type_error(&format!(
        "Date.prototype.{name} was called on something that is not a Date"
    )))
}

/// Stores a new time value and gives it back, as every setter does.
fn store(vm: &mut Vm, o: Obj, t: f64) -> Res<Value> {
    let t = date::time_clip(t);
    vm.heap.obj_mut(o).kind = Kind::date(t);
    Ok(Value::num(t))
}

fn local(vm: &Vm, t: f64) -> f64 {
    vm.zone.to_local(t)
}

/// A local time as UTC. What lies too far off stays invalid without asking
/// the zone about it.
fn local_to_utc(vm: &Vm, t: f64) -> f64 {
    if t.abs() <= date::MAX_TIME + date::MS_PER_DAY * 2.0 {
        vm.zone.local_to_utc(t)
    } else {
        f64::NAN
    }
}

// ---- Making dates ----

fn current(vm: &Vm) -> f64 {
    date::time_clip((vm.clock)().floor())
}

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        let s = date::to_string(current(vm), &vm.zone);
        return text(vm, &s);
    }
    let t = match c.argc {
        0 => current(vm),
        1 => {
            let v = c.arg(vm, 0);
            let same = v.as_object().and_then(|o| match vm.heap.obj(o).kind {
                Kind::Date(t) => Some(t.0),
                _ => None,
            });
            match same {
                Some(t) => t,
                None => {
                    let v = vm.to_primitive(v, Hint::Default)?;
                    let t = match v.as_string() {
                        Some(s) => {
                            let zone = vm.zone.clone();
                            date::parse(vm.heap.view(s), &zone)
                        }
                        None => vm.to_number(v)?,
                    };
                    date::time_clip(t)
                }
            }
        }
        _ => {
            let t = from_parts(vm, c)?;
            date::time_clip(local_to_utc(vm, t))
        }
    };
    let proto = vm.proto_from(c.new_target, |i| i.date_proto)?;
    Ok(vm.new_with(proto, Kind::date(t)).into())
}

/// The time that year, month, date and so on up to seven arguments name.
fn from_parts(vm: &mut Vm, c: &Call) -> Res<f64> {
    let mut p = [f64::NAN, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    for (i, p) in p.iter_mut().enumerate().take(c.argc) {
        *p = vm.to_number(c.arg(vm, i))?;
    }
    let day = date::make_day(date::full_year(p[0]), p[1], p[2]);
    Ok(date::make_date(
        day,
        date::make_time(p[3], p[4], p[5], p[6]),
    ))
}

fn now(vm: &mut Vm, _: &Call) -> Res<Value> {
    Ok(Value::num(current(vm)))
}

fn parse(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = vm.to_string(c.arg(vm, 0))?;
    let zone = vm.zone.clone();
    vm.heap.work(vm.heap.str_len(s));
    Ok(Value::num(date::time_clip(date::parse(
        vm.heap.view(s),
        &zone,
    ))))
}

fn utc(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = from_parts(vm, c)?;
    Ok(Value::num(date::time_clip(t)))
}

// ---- Reading and changing them ----

fn get_time(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(Value::num(this_date(vm, c)?.1))
}

fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, t) = this_date(vm, c)?;
    if t.is_nan() {
        return Ok(Value::NAN);
    }
    let t = if c.data & UTC != 0 { t } else { local(vm, t) };
    let f = date::fields(t);
    Ok(Value::int(match c.data & !UTC {
        YEAR => f.year,
        MONTH => f.month as i32,
        DATE => f.date as i32,
        HOURS => f.hour as i32,
        MINUTES => f.minute as i32,
        SECONDS => f.second as i32,
        MILLISECONDS => f.ms as i32,
        WEEK_DAY => f.week_day as i32,
        _ => f.year - 1900,
    }))
}

fn to_temporal_instant(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, t) = this_date(vm, c)?;
    super::temporal::instant_at(vm, t)
}
fn get_timezone_offset(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, t) = this_date(vm, c)?;
    if t.is_nan() {
        return Ok(Value::NAN);
    }
    Ok(Value::num((t - local(vm, t)) / 60_000.0))
}

fn set_time(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, _) = this_date(vm, c)?;
    let t = vm.to_number(c.arg(vm, 0))?;
    store(vm, o, t)
}

/// `setFullYear` to `setMilliseconds`: the field in `data` is the first
/// argument, the smaller ones of the date or the time may follow.
fn set(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, t) = this_date(vm, c)?;
    let first = c.data & !UTC;
    let most = if first <= DATE {
        DATE + 1 - first
    } else {
        MILLISECONDS + 1 - first
    } as usize;
    let mut given = [None; 4];
    given[0] = Some(vm.to_number(c.arg(vm, 0))?);
    for (i, given) in given.iter_mut().enumerate().take(most.min(c.argc)).skip(1) {
        *given = Some(vm.to_number(c.arg(vm, i))?);
    }
    let in_utc = c.data & UTC != 0;
    let t = if !t.is_nan() {
        if in_utc {
            t
        } else {
            local(vm, t)
        }
    } else if first == YEAR {
        // A year is enough to make an invalid date valid again.
        0.0
    } else {
        return Ok(Value::NAN);
    };
    let field = |field: u32, old: f64| {
        let given = field
            .checked_sub(first)
            .and_then(|i| given.get(i as usize).copied().flatten());
        given.unwrap_or(old)
    };
    let f = date::fields(t);
    let new = if first <= DATE {
        let day = date::make_day(
            field(YEAR, f64::from(f.year)),
            field(MONTH, f64::from(f.month)),
            field(DATE, f64::from(f.date)),
        );
        date::make_date(day, date::time_within_day(t))
    } else {
        let time = date::make_time(
            field(HOURS, f64::from(f.hour)),
            field(MINUTES, f64::from(f.minute)),
            field(SECONDS, f64::from(f.second)),
            field(MILLISECONDS, f64::from(f.ms)),
        );
        date::make_date(date::day(t), time)
    };
    let new = if in_utc { new } else { local_to_utc(vm, new) };
    store(vm, o, new)
}

fn set_year(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, t) = this_date(vm, c)?;
    let year = vm.to_number(c.arg(vm, 0))?;
    if year.is_nan() {
        return store(vm, o, f64::NAN);
    }
    let t = if t.is_nan() { 0.0 } else { local(vm, t) };
    let f = date::fields(t);
    let day = date::make_day(date::full_year(year), f64::from(f.month), f64::from(f.date));
    let new = local_to_utc(vm, date::make_date(day, date::time_within_day(t)));
    store(vm, o, new)
}

// ---- As text ----

fn to_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, t) = this_date(vm, c)?;
    let s = date::to_string(t, &vm.zone);
    text(vm, &s)
}
fn to_date_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, t) = this_date(vm, c)?;
    let s = date::to_date_string(t, &vm.zone);
    text(vm, &s)
}
fn to_time_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, t) = this_date(vm, c)?;
    let s = date::to_time_string(t, &vm.zone);
    text(vm, &s)
}
fn to_utc_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, t) = this_date(vm, c)?;
    text(vm, &date::to_utc_string(t))
}
/// The three `toLocale...String` methods. Without wishes from the script,
/// English needs no formatter to be put together.
fn locale_text(vm: &mut Vm, c: &Call, parts: DateParts, plain: PlainText) -> Res<Value> {
    let (_, t) = this_date(vm, c)?;
    let (locales, options) = (c.arg(vm, 0), c.arg(vm, 1));
    let bare = locales.is_undefined() && options.is_undefined() && &*vm.locale == "en-US";
    if bare || t.is_nan() {
        let s = plain(t, &vm.zone);
        return text(vm, &s);
    }
    intl::date_to_locale_string(vm, t, locales, options, parts)
}
type PlainText = fn(f64, &date::Zone) -> String;
fn to_locale_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    locale_text(vm, c, DateParts::All, date::to_locale_string)
}
fn to_locale_date_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    locale_text(vm, c, DateParts::Date, date::to_locale_date_string)
}
fn to_locale_time_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    locale_text(vm, c, DateParts::Time, date::to_locale_time_string)
}

fn to_iso_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, t) = this_date(vm, c)?;
    if t.is_nan() {
        return Err(vm.range_error("Invalid time value"));
    }
    text(vm, &date::to_iso_string(t))
}

fn to_json(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = vm.to_object(c.this)?;
    let t = vm.to_primitive(o.into(), Hint::Number)?;
    if t.as_num().is_some_and(|t| !t.is_finite()) {
        return Ok(Value::NULL);
    }
    vm.invoke(o.into(), Atom::TO_ISO_STRING, &[])
}

fn to_primitive(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(o) = c.this.as_object() else {
        return Err(vm.type_error(
            "Date.prototype[Symbol.toPrimitive] was called on something that is not an object",
        ));
    };
    let hint = c.arg(vm, 0).as_string().map(|s| {
        let s = vm.heap.view(s);
        (
            s.is_str("string") || s.is_str("default"),
            s.is_str("number"),
        )
    });
    let order = match hint {
        Some((true, _)) => [Atom::TO_STRING, Atom::VALUE_OF],
        Some((_, true)) => [Atom::VALUE_OF, Atom::TO_STRING],
        _ => return Err(vm.type_error("The hint must be \"default\", \"string\" or \"number\"")),
    };
    for name in order {
        let f = vm.get(o, name)?;
        if vm.is_callable(f) {
            let v = vm.call(f, c.this, &[])?;
            if !v.is_object() {
                return Ok(v);
            }
        }
    }
    Err(vm.type_error("Cannot convert object to primitive value"))
}
