//! Time zones, and moments seen from them.

use super::calendar::Cal;
use super::iso::{round, DateTime, Day, DAY, LAST_MOMENT};
use super::read::{self, beyond, some, unreadable};
use super::text;
use super::{held, Thing};
use crate::builtins::intl::{find_zone, Mode, Options};
use crate::date::Zone;
use crate::value::{Res, Value};
use crate::vm::Vm;
use std::rc::Rc;

pub struct Tz {
    pub id: String,
    zone: Rc<Zone>,
}

/// `IsValidEpochNanoseconds`
#[inline(never)]
pub fn is_moment(n: &i128) -> bool {
    n.abs() <= LAST_MOMENT
}

impl Tz {
    pub fn new(zone: Rc<Zone>, id: String) -> Rc<Tz> {
        Rc::new(Tz { id, zone })
    }
    pub fn parts(&self) -> (Rc<Zone>, String) {
        (self.zone.clone(), self.id.clone())
    }
    /// Whether this is a distance from UTC and not a place.
    #[inline(never)]
    pub fn is_fixed(&self) -> bool {
        self.id.starts_with(['+', '-'])
    }
    /// `TimeZoneEquals`
    #[inline(never)]
    pub fn same(&self, other: &Tz) -> bool {
        self.id == other.id
            || !self.is_fixed()
                && !other.is_fixed()
                && crate::builtins::intl::same_place(&self.id, &other.id)
    }
    /// `GetOffsetNanosecondsFor`
    #[inline(never)]
    pub fn offset(&self, n: i128) -> i64 {
        let ms = n.div_euclid(1_000_000) as f64;
        self.zone.offset_utc(ms) as i64 * 1_000_000
    }
    /// `GetISODateTimeFor`
    #[inline(never)]
    pub fn local(&self, n: i128) -> DateTime {
        DateTime::from_nanos(n + i128::from(self.offset(n)))
    }
    /// `GetPossibleEpochNanoseconds`: none where clocks skipped the time, two
    /// where they went over it twice.
    #[inline(never)]
    fn possible(&self, vm: &mut Vm, at: &DateTime) -> Res<Vec<i128>> {
        let local = at.nanos();
        if self.is_fixed() {
            let n = local - i128::from(self.offset(0));
            return some(vm, Some(n).filter(is_moment)).map(|n| vec![n]);
        }
        let day = i128::from(DAY);
        let mut found = Vec::new();
        for near in [local - day, local, local + day] {
            let n = local - i128::from(self.offset(near));
            if self.offset(n) == self.offset(near) && !found.contains(&n) {
                found.push(n);
            }
        }
        found.sort_unstable();
        if !found.iter().all(is_moment) {
            return Err(beyond(vm));
        }
        Ok(found)
    }
    /// `GetEpochNanosecondsFor`
    #[inline(never)]
    pub fn moment(&self, vm: &mut Vm, at: &DateTime, choice: &str) -> Res<i128> {
        let found = self.possible(vm, at)?;
        self.choose(vm, &found, at, choice)
    }
    /// `DisambiguatePossibleEpochNanoseconds`
    #[inline(never)]
    fn choose(&self, vm: &mut Vm, found: &[i128], at: &DateTime, choice: &str) -> Res<i128> {
        if let [only] = found {
            return Ok(*only);
        }
        if choice == "reject" {
            return Err(vm.range_error("Clocks showed this time never or twice"));
        }
        if let (Some(first), Some(last)) = (found.first(), found.last()) {
            return Ok(if choice == "later" { *last } else { *first });
        }
        let day = i128::from(DAY);
        let (before, after) = (at.nanos() - day, at.nanos() + day);
        if !is_moment(&before) || !is_moment(&after) {
            return Err(beyond(vm));
        }
        let gap = i128::from(self.offset(after) - self.offset(before));
        let earlier = choice == "earlier";
        let moved = at.nanos() + if earlier { -gap } else { gap };
        let found = self.possible(vm, &DateTime::from_nanos(moved))?;
        let n = if earlier { found.first() } else { found.last() };
        some(vm, n.copied())
    }
    /// `GetStartOfDay`
    #[inline(never)]
    pub fn day_start(&self, vm: &mut Vm, day: &Day) -> Res<i128> {
        let at = DateTime::new(*day, 0);
        if let Some(first) = self.possible(vm, &at)?.first() {
            return Ok(*first);
        }
        // Clocks skipped midnight: the day began with that change.
        let near = at.nanos() - i128::from(DAY);
        let change = self.next_change(near);
        some(vm, change)
    }
    /// The next moment at which the clocks were changed.
    #[inline(never)]
    pub fn next_change(&self, n: i128) -> Option<i128> {
        let ms = n.div_euclid(1_000_000) as f64;
        self.zone.change_after(ms).map(|t| t as i128 * 1_000_000)
    }
    /// The last such moment before this one.
    pub fn last_change(&self, n: i128) -> Option<i128> {
        // A change less than a millisecond ago is still in the past.
        let ms = (n + 999_999).div_euclid(1_000_000) as f64;
        self.zone.change_before(ms).map(|t| t as i128 * 1_000_000)
    }
}

/// `CheckISODaysRange`
#[inline(never)]
fn check_day(vm: &mut Vm, day: &Day) -> Res<()> {
    some(vm, (day.number().abs() <= 100_000_000).then_some(()))
}

/// The argument of a constructor: a name or a distance.
#[inline(never)]
pub fn named(vm: &mut Vm, name: &str) -> Res<Rc<Tz>> {
    if !text::is_zone(name) {
        return Err(vm.range_error(&format!("{name} is not a time zone")));
    }
    let (zone, id) = find_zone(vm, name)?;
    Ok(Tz::new(zone, id))
}
/// `ToTemporalTimeZoneIdentifier`
#[inline(never)]
pub fn read(vm: &mut Vm, v: Value) -> Res<Rc<Tz>> {
    if let Some(Thing::Zoned(_, zone, _)) = held(vm, v) {
        return Ok(zone);
    }
    let name = read::string(vm, v)?;
    if text::is_zone(&name) {
        return named(vm, &name);
    }
    let found = text::any(&name).and_then(|p| match (p.zone, p.z, p.offset) {
        (Some(zone), ..) => Some(zone),
        (None, true, _) => Some("UTC".to_owned()),
        (None, _, Some((n, false))) => Some(text::write_offset(n)),
        _ => None,
    });
    match found {
        Some(name) => named(vm, &name),
        None => Err(vm.range_error(&format!("{name} is not a time zone"))),
    }
}

/// What an offset given with a date and time is worth.
#[derive(Clone, Copy, PartialEq)]
pub enum Given {
    /// There is none; the clock on the wall decides.
    Nothing,
    /// `Z`: the moment is exact.
    Exact,
    /// It counts as the option `offset` says.
    Offset(i64),
}

/// `InterpretISODateTimeOffset`. Without a time the start of the day is meant.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
pub fn interpret(
    vm: &mut Vm,
    day: &Day,
    time: Option<i64>,
    given: Given,
    zone: &Tz,
    choice: &str,
    wish: &str,
    to_minutes: bool,
) -> Res<i128> {
    let Some(time) = time else {
        return zone.day_start(vm, day);
    };
    let at = DateTime::new(*day, time);
    let offset = match given {
        Given::Nothing => return zone.moment(vm, &at, choice),
        Given::Offset(_) if wish == "ignore" => return zone.moment(vm, &at, choice),
        Given::Exact => 0,
        Given::Offset(n) => n,
    };
    if given == Given::Exact || wish == "use" {
        let n = at.nanos() - i128::from(offset);
        check_day(vm, &DateTime::from_nanos(n).day)?;
        return some(vm, Some(n).filter(is_moment));
    }
    check_day(vm, day)?;
    let found = zone.possible(vm, &at)?;
    for n in &found {
        let own = at.nanos() - n;
        let near = round(own, 60_000_000_000, Mode::HalfExpand);
        if own == i128::from(offset) || to_minutes && near == i128::from(offset) {
            return Ok(*n);
        }
    }
    if wish == "reject" {
        return Err(vm.range_error("The offset is not one the time zone had then"));
    }
    zone.choose(vm, &found, &at, choice)
}

#[inline(never)]
pub fn read_choice(vm: &mut Vm, o: &Options) -> Res<&'static str> {
    let words = ["compatible", "earlier", "later", "reject"];
    o.choice(vm, "disambiguation", &words, "compatible")
}
#[inline(never)]
pub fn read_wish(vm: &mut Vm, o: &Options, usual: &'static str) -> Res<&'static str> {
    o.choice(vm, "offset", &["prefer", "use", "ignore", "reject"], usual)
}

/// `ToTemporalZonedDateTime`
pub fn zoned(vm: &mut Vm, v: Value, opts: Value) -> Res<(i128, Rc<Tz>, Cal)> {
    if let Some(o) = v.as_object() {
        if let Some(Thing::Zoned(n, zone, cal)) = held(vm, v) {
            let o = read::options(vm, opts)?;
            read_choice(vm, &o)?;
            read_wish(vm, &o, "reject")?;
            read::rejects(vm, &o)?;
            return Ok((n, zone, cal));
        }
        let cal = read::calendar_of(vm, o)?;
        let want = read::DATE | read::TIME | read::OFFSET | read::ZONE | read::NEEDS_ZONE;
        let f = read::fields(vm, cal, o, want)?;
        let o = read::options(vm, opts)?;
        let choice = read_choice(vm, &o)?;
        let wish = read_wish(vm, &o, "reject")?;
        let reject = read::rejects(vm, &o)?;
        let day = f.day(vm, cal, reject)?;
        let time = f.time(vm, reject)?;
        let given = f.offset.map_or(Given::Nothing, Given::Offset);
        let zone = some(vm, f.zone)?;
        let n = interpret(vm, &day, Some(time), given, &zone, choice, wish, false)?;
        return Ok((n, zone, cal));
    }
    let text = read::string(vm, v)?;
    let found = text::date_time(&text).and_then(|p| Some((p.zone.clone()?, p.day?, p)));
    let Some((name, day, p)) = found else {
        return Err(unreadable(vm, &text));
    };
    let zone = named(vm, &name)?;
    let cal = read::calendar_named(vm, p.calendar_or_iso())?;
    let o = read::options(vm, opts)?;
    let choice = read_choice(vm, &o)?;
    let wish = read_wish(vm, &o, "reject")?;
    read::rejects(vm, &o)?;
    let (given, to_minutes) = written_offset(&p);
    let n = interpret(vm, &day, p.time, given, &zone, choice, wish, to_minutes)?;
    Ok((n, zone, cal))
}
/// What the offset in a text is worth, and whether it leaves out seconds.
#[inline(never)]
fn written_offset(p: &text::Parsed) -> (Given, bool) {
    match p.offset {
        _ if p.z => (Given::Exact, false),
        Some((n, seconds)) => (Given::Offset(n), !seconds),
        None => (Given::Nothing, false),
    }
}

/// What a length of time is measured from.
pub enum Start {
    Nothing,
    Plain(Day, Cal),
    Zoned(i128, Rc<Tz>, Cal),
}
/// `GetTemporalRelativeToOption`
#[inline(never)]
pub fn read_start(vm: &mut Vm, o: &Options) -> Res<Start> {
    let v = o.get(vm, "relativeTo")?;
    if v.is_undefined() {
        return Ok(Start::Nothing);
    }
    let (day, time, cal, given, zone, to_minutes);
    if let Some(o) = v.as_object() {
        match held(vm, v) {
            Some(Thing::Zoned(n, zone, cal)) => return Ok(Start::Zoned(n, zone, cal)),
            Some(Thing::Date(day, cal)) => return Ok(Start::Plain(day, cal)),
            Some(Thing::DateTime(at, cal)) => return Ok(Start::Plain(at.day, cal)),
            _ => {}
        }
        cal = read::calendar_of(vm, o)?;
        let want = read::DATE | read::TIME | read::OFFSET | read::ZONE;
        let f = read::fields(vm, cal, o, want)?;
        day = f.day(vm, cal, false)?;
        time = Some(f.time(vm, false)?);
        given = f.offset.map_or(Given::Nothing, Given::Offset);
        zone = f.zone;
        to_minutes = false;
    } else {
        let text = read::string(vm, v)?;
        let found = text::date_time(&text).filter(|p| p.zone.is_some() || !p.z);
        let Some((p, d)) = found.and_then(|p| Some((p.clone(), p.day?))) else {
            return Err(unreadable(vm, &text));
        };
        zone = match &p.zone {
            Some(name) => Some(named(vm, name)?),
            None => None,
        };
        cal = read::calendar_named(vm, p.calendar_or_iso())?;
        (given, to_minutes) = written_offset(&p);
        (day, time) = (d, p.time);
    }
    let Some(zone) = zone else {
        some(vm, Some(day).filter(Day::in_limits))?;
        return Ok(Start::Plain(day, cal));
    };
    let choice = "compatible";
    let n = interpret(vm, &day, time, given, &zone, choice, "reject", to_minutes)?;
    Ok(Start::Zoned(n, zone, cal))
}
