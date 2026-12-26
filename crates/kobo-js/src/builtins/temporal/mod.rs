//! `Temporal`: dates, times and lengths of time without the traps of `Date`.
//!
//! The object is empty until somebody looks into it, like `Intl`. All eight
//! kinds of objects hold a [`Thing`]; most methods are written once for
//! several of them.
//!
//! Functions with more than one caller are kept out of line. Speed counts for
//! little here, and the copies took more than a hundred kilobytes of the
//! reader's.

mod calendar;
pub(crate) mod duration;
mod iso;
mod methods;
mod read;
mod span;
mod tables;
mod text;
mod zone;

use crate::data::{HostData, Kind};
use crate::shape::attr;
use crate::value::{Obj, Res, Value};
use crate::vm::{Call, Intrinsics, NativeFn, Vm};
pub(crate) use calendar::Cal;
use duration::Record;
use iso::DateTime;
pub(crate) use iso::Day;
use std::rc::Rc;
use zone::Tz;

/// What an object of ours holds.
#[derive(Clone)]
pub(crate) enum Thing {
    Duration(Record),
    /// Nanoseconds since 1970.
    Instant(i128),
    Date(Day, Cal),
    DateTime(DateTime, Cal),
    /// Nanoseconds since midnight.
    Time(i64),
    /// The first day of the month, by its calendar.
    YearMonth(Day, Cal),
    /// The day in some year that has it.
    MonthDay(Day, Cal),
    Zoned(i128, Rc<Tz>, Cal),
}
impl HostData for Thing {
    #[inline(never)]
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    #[inline(never)]
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    #[inline(never)]
    fn trace(&self, _: &mut crate::heap::Marker) {}
}

/// The classes in the order of [`Thing`]'s variants.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum Class {
    Duration,
    Instant,
    Date,
    DateTime,
    Time,
    YearMonth,
    MonthDay,
    Zoned,
}
const CLASSES: [Class; 8] = [
    Class::Duration,
    Class::Instant,
    Class::Date,
    Class::DateTime,
    Class::Time,
    Class::YearMonth,
    Class::MonthDay,
    Class::Zoned,
];
impl Class {
    #[inline(never)]
    fn name(self) -> &'static str {
        [
            "Duration",
            "Instant",
            "PlainDate",
            "PlainDateTime",
            "PlainTime",
            "PlainYearMonth",
            "PlainMonthDay",
            "ZonedDateTime",
        ][self as usize]
    }
    #[inline(never)]
    fn proto(self) -> fn(&Intrinsics) -> Obj {
        match self {
            Class::Duration => |i| i.temporal_duration,
            Class::Instant => |i| i.temporal_instant,
            Class::Date => |i| i.temporal_date,
            Class::DateTime => |i| i.temporal_date_time,
            Class::Time => |i| i.temporal_time,
            Class::YearMonth => |i| i.temporal_year_month,
            Class::MonthDay => |i| i.temporal_month_day,
            Class::Zoned => |i| i.temporal_zoned,
        }
    }
}

impl Thing {
    #[inline(never)]
    pub(crate) fn class(&self) -> Class {
        match self {
            Thing::Duration(_) => Class::Duration,
            Thing::Instant(_) => Class::Instant,
            Thing::Date(..) => Class::Date,
            Thing::DateTime(..) => Class::DateTime,
            Thing::Time(_) => Class::Time,
            Thing::YearMonth(..) => Class::YearMonth,
            Thing::MonthDay(..) => Class::MonthDay,
            Thing::Zoned(..) => Class::Zoned,
        }
    }
    #[inline(never)]
    pub(crate) fn calendar(&self) -> Option<Cal> {
        match self {
            Thing::Date(_, cal)
            | Thing::DateTime(_, cal)
            | Thing::YearMonth(_, cal)
            | Thing::MonthDay(_, cal)
            | Thing::Zoned(_, _, cal) => Some(*cal),
            _ => None,
        }
    }
    /// Milliseconds since 1970, if it is a moment and not only a date.
    #[inline(never)]
    pub(crate) fn moment(&self) -> Option<f64> {
        match self {
            Thing::Instant(n) | Thing::Zoned(n, ..) => Some(n.div_euclid(1_000_000) as f64),
            _ => None,
        }
    }
    /// The date and time it shows, as if they were those of UTC.
    #[inline(never)]
    pub(crate) fn local(&self) -> f64 {
        self.at().nanos().div_euclid(1_000_000) as f64
    }
    pub(crate) fn zone(&self) -> Option<(Rc<crate::date::Zone>, String)> {
        match self {
            Thing::Zoned(_, tz, _) => Some(tz.parts()),
            _ => None,
        }
    }
    /// The date and time it shows; midnight or 1970 where it has none.
    #[inline(never)]
    fn at(&self) -> DateTime {
        match self {
            Thing::Date(day, _) | Thing::YearMonth(day, _) | Thing::MonthDay(day, _) => {
                DateTime::new(*day, 0)
            }
            Thing::DateTime(at, _) => *at,
            Thing::Time(time) => DateTime::new(Day::new(1970, 1, 1), *time),
            Thing::Zoned(n, zone, _) => zone.local(*n),
            Thing::Instant(n) => DateTime::from_nanos(*n),
            Thing::Duration(_) => DateTime::from_nanos(0),
        }
    }
}

/// What a value holds, if it is one of ours.
#[inline(never)]
pub(crate) fn held(vm: &Vm, v: Value) -> Option<Thing> {
    vm.host_data::<Thing>(v).cloned()
}

/// The object with the constructors is looked into for the first time.
#[inline(never)]
pub(crate) fn fill(vm: &mut Vm, home: Obj) {
    let mark = vm.mark();
    vm.def_tag(home, "Temporal");
    for class in CLASSES {
        let proto = vm.new_object();
        let name = class.name();
        let length = [0, 1, 3, 3, 0, 2, 2, 2][class as usize];
        let ctor = vm.new_class(name, length, methods::MAKE[class as usize], proto);
        vm.def_value(home, name, ctor.into(), attr::HIDDEN);
        vm.def_tag(proto, &format!("Temporal.{name}"));
        *place(&mut vm.intr, class) = proto;
        methods::define(vm, class, ctor, proto);
    }
    let now = vm.new_object();
    vm.def_tag(now, "Temporal.Now");
    vm.def_value(home, "Now", now.into(), attr::HIDDEN);
    methods::define_now(vm, now);
    vm.release(mark);
}
#[inline(never)]
fn place(intr: &mut Intrinsics, class: Class) -> &mut Obj {
    match class {
        Class::Duration => &mut intr.temporal_duration,
        Class::Instant => &mut intr.temporal_instant,
        Class::Date => &mut intr.temporal_date,
        Class::DateTime => &mut intr.temporal_date_time,
        Class::Time => &mut intr.temporal_time,
        Class::YearMonth => &mut intr.temporal_year_month,
        Class::MonthDay => &mut intr.temporal_month_day,
        Class::Zoned => &mut intr.temporal_zoned,
    }
}

/// A new object with the prototype this realm gives its class.
#[inline(never)]
pub(crate) fn make(vm: &mut Vm, thing: Thing) -> Value {
    let proto = thing.class().proto();
    if proto(&vm.intr).is_none() {
        let home = vm.intr.temporal;
        crate::builtins::intl::fill(vm, home);
    }
    vm.new_with(proto(&vm.intr), Kind::host(thing)).into()
}
/// A new object for a constructor.
#[inline(never)]
fn build(vm: &mut Vm, c: &Call, thing: Thing) -> Res<Value> {
    let proto = crate::builtins::intl::service_proto(vm, c, thing.class().proto())?;
    Ok(vm.new_with(proto, Kind::host(thing)).into())
}
/// The arguments of a constructor may not be read if there is no `new`.
#[inline(never)]
fn needs_new(vm: &mut Vm, c: &Call, class: Class) -> Res<()> {
    if c.is_construct() {
        return Ok(());
    }
    let name = class.name();
    Err(vm.type_error(&format!("Constructor Temporal.{name} requires 'new'")))
}
/// What the receiver holds, which has to be of a class.
#[inline(never)]
fn receiver(vm: &mut Vm, c: &Call, class: Class) -> Res<Thing> {
    match held(vm, c.this).filter(|t| t.class() == class) {
        Some(thing) => Ok(thing),
        None => {
            let shown = vm.show(c.this);
            let name = class.name();
            Err(vm.type_error(&format!("{shown} is not a Temporal.{name}")))
        }
    }
}

pub(crate) use methods::instant_at;

type Method = (&'static str, u8, NativeFn);
