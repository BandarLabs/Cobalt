//! The time between two moments, and lengths of time rounded or added up
//! with the calendar in mind.

use super::calendar::Cal;
use super::duration::{out_of_range, Record, LIMIT, NANOS};
use super::iso::{ratio, round, steps, DateTime, Day, DAY};
use super::read::{beyond, some};
use super::zone::{is_moment, Tz};
use crate::builtins::intl::Mode;
use crate::value::Res;
use crate::vm::Vm;

/// A length of time in two parts: what the calendar counts, and the rest in
/// nanoseconds.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Span {
    /// Years, months, weeks and days.
    pub date: [i64; 4],
    pub time: i128,
}
const NO_DATE: [i64; 4] = [0; 4];

/// The nanoseconds of a unit from days on.
#[inline(never)]
pub fn size_of(unit: usize) -> i128 {
    NANOS[unit - 3]
}

impl Span {
    pub fn new(date: [i64; 4], time: i128) -> Span {
        Span { date, time }
    }
    /// `ToInternalDurationRecord`
    #[inline(never)]
    pub fn of(d: &Record) -> Span {
        let part = |i: usize| d.0[i] as i64;
        Span::new([part(0), part(1), part(2), part(3)], d.nanos(4))
    }
    /// The same with days of 24 hours as a part of the time.
    #[inline(never)]
    pub fn of_hours(d: &Record) -> Span {
        Span::of(d).days_to_time()
    }
    #[inline(never)]
    fn days_to_time(mut self) -> Span {
        self.time += i128::from(self.date[3]) * i128::from(DAY);
        self.date[3] = 0;
        self
    }
    /// `InternalDurationSign`
    #[inline(never)]
    fn sign(&self) -> i64 {
        let date = self.date.iter().find(|n| **n != 0);
        date.map_or(self.time.signum() as i64, |n| n.signum())
    }
    /// `TemporalDurationFromInternal`
    #[inline(never)]
    pub fn record(&self, vm: &mut Vm, largest: usize) -> Res<Record> {
        let mut out = [0.0; 10];
        for (out, n) in out.iter_mut().zip(self.date) {
            *out = n as f64;
        }
        let mut left = self.time;
        for (unit, out) in out.iter_mut().enumerate().skip(largest.max(3)) {
            let size = size_of(unit);
            *out += (left / size) as f64;
            left %= size;
        }
        let d = Record(out);
        if d.is_valid() {
            Ok(d)
        } else {
            Err(out_of_range(vm))
        }
    }
}

/// How to round a difference.
#[derive(Clone, Copy, Debug)]
pub struct Rounding {
    pub largest: usize,
    pub smallest: usize,
    pub step: i64,
    pub mode: Mode,
}
impl Rounding {
    #[inline(never)]
    pub fn is_exact(&self) -> bool {
        self.smallest == 9 && self.step == 1
    }
    #[inline(never)]
    fn nanos(&self) -> i128 {
        size_of(self.smallest) * i128::from(self.step)
    }
}
/// The larger of two units.
#[inline(never)]
pub fn larger(a: usize, b: usize) -> usize {
    a.min(b)
}

/// `RoundTimeDurationToIncrement`
#[inline(never)]
pub fn round_time(vm: &mut Vm, time: i128, step: i128, mode: Mode) -> Res<i128> {
    let n = round(time, step, mode);
    if n.abs() >= LIMIT {
        return Err(out_of_range(vm));
    }
    Ok(n)
}

/// Where a length of time begins: on some calendar, and in a zone if its days
/// may be longer or shorter than 24 hours.
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    pub at: DateTime,
    pub cal: Cal,
    pub zone: Option<&'a Tz>,
}

/// What came out of rounding to a unit.
struct Nudged {
    span: Span,
    /// The moment the span now ends at.
    end: i128,
    /// Whether it may have filled up a larger unit.
    grew: bool,
    total: f64,
}

impl Frame<'_> {
    #[inline(never)]
    fn moment(&self, vm: &mut Vm, at: &DateTime) -> Res<i128> {
        match self.zone {
            Some(zone) => zone.moment(vm, at, "compatible"),
            None => Ok(at.nanos()),
        }
    }
    #[inline(never)]
    fn add(&self, vm: &mut Vm, date: &[i64; 4]) -> Res<Day> {
        let day = self.cal.add(&self.at.day, date, false);
        some(vm, day)
    }
    /// The moment this far from the start.
    #[inline(never)]
    fn after(&self, vm: &mut Vm, date: &[i64; 4]) -> Res<i128> {
        let day = self.add(vm, date)?;
        self.moment(vm, &DateTime::new(day, self.at.time))
    }

    /// `NudgeToCalendarUnit`
    #[inline(never)]
    fn nudge_calendar(
        &self,
        vm: &mut Vm,
        span: &Span,
        (from, to): (i128, i128),
        r: &Rounding,
    ) -> Res<Nudged> {
        let sign = if span.sign() < 0 { -1 } else { 1 };
        let unit = r.smallest;
        let mut base = span.date;
        base[unit + 1..].fill(0);
        if unit == 2 {
            // Days beyond the weeks count as weeks too.
            let start = self.add(vm, &[base[0], base[1], 0, 0])?;
            let end = start.plus(span.date[3]);
            base[2] += self.cal.until(&start, &end, 2)[2];
        }
        let whole = base[unit] / r.step * r.step;
        let step = r.step * sign;
        // The two ends of the step the span ends in. An odd day can put the
        // end into the step after it.
        let mut near = whole;
        let mut grew = false;
        let (first, second, start, end) = loop {
            let (mut first, mut second) = (base, base);
            first[unit] = near;
            second[unit] = near + step;
            let start = if first == NO_DATE {
                from
            } else {
                self.after(vm, &first)?
            };
            let end = self.after(vm, &second)?;
            let inside = if sign > 0 {
                (start..=end).contains(&to)
            } else {
                (end..=start).contains(&to)
            };
            if inside {
                break (first, second, start, end);
            }
            if grew {
                return Err(beyond(vm));
            }
            grew = true;
            near += step;
        };
        let (part, all) = (to - start, end - start);
        if all == 0 {
            return Err(beyond(vm));
        }
        // All as a number of steps of which `part / all` is the last.
        let over = i128::from(near) * all.abs() + part.abs() * i128::from(step);
        let total = ratio(over, all.abs());
        let rounded = steps(over, all.abs() * i128::from(r.step), r.mode) * i128::from(r.step);
        let up = part == all || rounded == i128::from(near + step);
        Ok(Nudged {
            span: Span::new(if up { second } else { first }, 0),
            end: if up { end } else { start },
            grew: grew || up,
            total,
        })
    }

    /// `NudgeToZonedTime`
    fn nudge_zoned(&self, vm: &mut Vm, span: &Span, r: &Rounding) -> Res<Nudged> {
        let sign = if span.sign() < 0 { -1 } else { 1 };
        let day = self.add(vm, &span.date)?;
        let start = self.moment(vm, &DateTime::new(day, self.at.time))?;
        let next = DateTime::new(day.plus(sign), self.at.time);
        let end = self.moment(vm, &next)?;
        let mut time = round_time(vm, span.time, r.nanos(), r.mode)?;
        let past = time - (end - start);
        let mut date = span.date;
        let grew = past.signum() != i128::from(-sign);
        let mut from = start;
        if grew {
            // Beyond the day, which may be shorter: what is left is rounded
            // from its end on.
            time = round_time(vm, past, r.nanos(), r.mode)?;
            date[3] += sign;
            from = end;
        }
        Ok(Nudged {
            span: Span::new(date, time),
            end: from + time,
            grew,
            total: 0.0,
        })
    }

    /// `RoundRelativeDuration`
    #[inline(never)]
    pub fn round(
        &self,
        vm: &mut Vm,
        span: Span,
        (from, to): (i128, i128),
        r: &Rounding,
    ) -> Res<Span> {
        let nudged = if r.smallest < 3 || r.smallest == 3 && self.zone.is_some() {
            self.nudge_calendar(vm, &span, (from, to), r)?
        } else if self.zone.is_some() {
            self.nudge_zoned(vm, &span, r)?
        } else {
            nudge_time(vm, &span, to, r)?
        };
        if nudged.grew && r.smallest != 2 {
            let sign = if span.sign() < 0 { -1 } else { 1 };
            return self.bubble(vm, nudged, sign, r);
        }
        Ok(nudged.span)
    }

    /// `BubbleRelativeDuration`: twelve months become a year, and so on.
    fn bubble(&self, vm: &mut Vm, nudged: Nudged, sign: i64, r: &Rounding) -> Res<Span> {
        let mut span = nudged.span;
        for unit in (r.largest..larger(r.smallest, 3)).rev() {
            if unit == 2 && r.largest != 2 {
                continue;
            }
            let mut date = span.date;
            date[unit + 1..].fill(0);
            date[unit] += sign;
            let end = self.after(vm, &date)?;
            if (nudged.end - end).signum() == i128::from(-sign) {
                break;
            }
            span = Span::new(date, 0);
        }
        Ok(span)
    }

    /// `TotalRelativeDuration`
    #[inline(never)]
    pub fn total(
        &self,
        vm: &mut Vm,
        span: Span,
        (from, to): (i128, i128),
        unit: usize,
    ) -> Res<f64> {
        if unit < 3 || unit == 3 && self.zone.is_some() {
            let r = Rounding {
                largest: unit,
                smallest: unit,
                step: 1,
                mode: Mode::Trunc,
            };
            return Ok(self.nudge_calendar(vm, &span, (from, to), &r)?.total);
        }
        Ok(ratio(span.days_to_time().time, size_of(unit)))
    }

    // ---- Differences ----

    /// `DifferenceISODateTime`
    #[inline(never)]
    fn between(&self, to: &DateTime, largest: usize) -> Span {
        let mut time = to.time - self.at.time;
        let mut end = to.day;
        let sign = to.day.cmp(&self.at.day) as i64;
        if time.signum() == -sign && sign != 0 {
            // The last day is not a whole one.
            end = end.plus(-sign);
            time += sign * DAY;
        }
        let date = self.cal.until(&self.at.day, &end, larger(largest, 3));
        let span = Span::new(date, time.into());
        if largest > 3 {
            span.days_to_time()
        } else {
            span
        }
    }

    /// `DifferencePlainDateTimeWithRounding`
    #[inline(never)]
    pub fn until(&self, vm: &mut Vm, to: &DateTime, r: &Rounding) -> Res<Span> {
        if self.at == *to {
            return Ok(Span::default());
        }
        if !self.at.in_limits() || !to.in_limits() {
            return Err(beyond(vm));
        }
        let span = self.between(to, r.largest);
        if r.is_exact() {
            return Ok(span);
        }
        self.round(vm, span, (self.at.nanos(), to.nanos()), r)
    }
    /// `DifferencePlainDateTimeWithTotal`
    pub fn total_until(&self, vm: &mut Vm, to: &DateTime, unit: usize) -> Res<f64> {
        if self.at == *to {
            return Ok(0.0);
        }
        if !self.at.in_limits() || !to.in_limits() {
            return Err(beyond(vm));
        }
        let span = self.between(to, unit);
        self.total(vm, span, (self.at.nanos(), to.nanos()), unit)
    }
}

/// `NudgeToDayOrTime`
fn nudge_time(vm: &mut Vm, span: &Span, to: i128, r: &Rounding) -> Res<Nudged> {
    let day = i128::from(DAY);
    let time = Span::new([0, 0, 0, span.date[3]], span.time)
        .days_to_time()
        .time;
    let rounded = round_time(vm, time, r.nanos(), r.mode)?;
    let grown = rounded / day - time / day;
    let mut date = span.date;
    let mut left = rounded;
    date[3] = 0;
    if r.largest <= 3 {
        date[3] = (rounded / day) as i64;
        left = rounded % day;
    }
    Ok(Nudged {
        span: Span::new(date, left),
        end: to + rounded - time,
        grew: grown.signum() == time.signum(),
        total: 0.0,
    })
}

/// `DifferenceInstant`
#[inline(never)]
pub fn between_moments(vm: &mut Vm, from: i128, to: i128, r: &Rounding) -> Res<Span> {
    let time = round_time(vm, to - from, r.nanos(), r.mode)?;
    Ok(Span::new(NO_DATE, time))
}

/// `DifferenceZonedDateTime`
#[inline(never)]
fn between_zoned(
    vm: &mut Vm,
    (from, to): (i128, i128),
    zone: &Tz,
    cal: Cal,
    largest: usize,
) -> Res<Span> {
    if from == to {
        return Ok(Span::default());
    }
    let (start, end) = (zone.local(from), zone.local(to));
    if start.day == end.day {
        return Ok(Span::new(NO_DATE, to - from));
    }
    let sign = if to < from { -1 } else { 1 };
    let mut back = i64::from((end.time - start.time).signum() == -sign);
    let most = if sign > 0 { 2 } else { 1 };
    loop {
        let day = end.day.plus(-back * sign);
        let middle = zone.moment(vm, &DateTime::new(day, start.time), "compatible")?;
        let time = to - middle;
        if time.signum() != i128::from(-sign) {
            let date = cal.until(&start.day, &day, larger(largest, 3));
            return Ok(Span::new(date, time));
        }
        back += 1;
        if back > most {
            return Err(beyond(vm));
        }
    }
}
/// `DifferenceZonedDateTimeWithRounding`
#[inline(never)]
pub fn until_zoned(
    vm: &mut Vm,
    (from, to): (i128, i128),
    zone: &Tz,
    cal: Cal,
    r: &Rounding,
) -> Res<Span> {
    if r.largest > 3 {
        return between_moments(vm, from, to, r);
    }
    let span = between_zoned(vm, (from, to), zone, cal, r.largest)?;
    if r.is_exact() {
        return Ok(span);
    }
    let frame = Frame {
        at: zone.local(from),
        cal,
        zone: Some(zone),
    };
    frame.round(vm, span, (from, to), r)
}
/// `DifferenceZonedDateTimeWithTotal`
pub fn total_zoned(
    vm: &mut Vm,
    (from, to): (i128, i128),
    zone: &Tz,
    cal: Cal,
    unit: usize,
) -> Res<f64> {
    if unit > 3 {
        return Ok(ratio(to - from, size_of(unit)));
    }
    let span = between_zoned(vm, (from, to), zone, cal, unit)?;
    let frame = Frame {
        at: zone.local(from),
        cal,
        zone: Some(zone),
    };
    frame.total(vm, span, (from, to), unit)
}

/// `AddZonedDateTime`
#[inline(never)]
pub fn add_zoned(
    vm: &mut Vm,
    n: i128,
    zone: &Tz,
    cal: Cal,
    span: &Span,
    reject: bool,
) -> Res<i128> {
    let mut n = n;
    if span.date != NO_DATE {
        let at = zone.local(n);
        let day = cal.add(&at.day, &span.date, reject);
        let at = DateTime::new(some(vm, day)?, at.time);
        some(vm, Some(at).filter(DateTime::in_limits))?;
        n = zone.moment(vm, &at, "compatible")?;
    }
    some(vm, Some(n + span.time).filter(is_moment))
}
