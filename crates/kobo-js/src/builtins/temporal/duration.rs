//! Lengths of time: ten amounts, from years to nanoseconds.

use crate::builtins::intl::Decimal;
use crate::value::{Res, Value};
use crate::vm::Vm;

pub const UNITS: [&str; 10] = [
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
];

/// The amounts in the order of [`UNITS`], whole numbers of one sign.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Record(pub [f64; 10]);

/// Nanoseconds in each unit from days on.
pub const NANOS: [i128; 7] = [
    86_400_000_000_000,
    3_600_000_000_000,
    60_000_000_000,
    1_000_000_000,
    1_000_000,
    1_000,
    1,
];
/// The nanoseconds a duration may not reach.
pub const LIMIT: i128 = (1 << 53) * 1_000_000_000;

impl Record {
    /// `DurationSign`
    #[inline(never)]
    pub fn sign(&self) -> i32 {
        let first = self.0.iter().find(|n| **n != 0.0);
        first.map_or(0, |n| if *n < 0.0 { -1 } else { 1 })
    }

    /// The nanoseconds of the units from `from` on, days being the fourth.
    /// Amounts far too large for a duration stop at a number that is too.
    #[inline(never)]
    pub fn nanos(&self, from: usize) -> i128 {
        let mut sum = 0_i128;
        for (n, size) in self.0[3..].iter().zip(NANOS).skip(from - 3) {
            // Every amount below the limit fits, and more is refused anyway.
            let n = n.clamp(-1e27, 1e27) as i128;
            sum = sum.saturating_add(n.saturating_mul(size));
        }
        sum
    }

    /// `IsValidDuration`
    #[inline(never)]
    pub fn is_valid(&self) -> bool {
        let sign = self.sign();
        let agree = |n: &f64| n.is_finite() && (*n == 0.0 || (*n < 0.0) == (sign < 0));
        let small = |n: &f64| n.abs() < 4_294_967_296.0;
        self.0.iter().all(agree)
            && self.0[..3].iter().all(small)
            && self.nanos(3).unsigned_abs() < LIMIT.unsigned_abs()
    }

    /// A unit with all smaller ones behind its point.
    pub fn with_fraction(&self, unit: usize) -> Decimal {
        let nanos = self.nanos(unit);
        let places = 3 * (9 - unit as i32);
        let text = nanos.to_string();
        Decimal::parse(&text)
            .unwrap_or_else(|| Decimal::from_f64(0.0))
            .shifted(-places)
    }
}

/// `ToIntegerIfIntegral`
#[inline(never)]
pub fn whole(vm: &mut Vm, v: Value) -> Res<f64> {
    let x = vm.to_number(v)?;
    if !x.is_finite() || x.fract() != 0.0 {
        let shown = crate::number::to_string(x);
        return Err(vm.range_error(&format!("{shown} is not a whole number")));
    }
    // Minus nought is nought.
    Ok(x + 0.0)
}

/// Places of the units in the order of their names, in which they are read.
const BY_NAME: [usize; 10] = [3, 4, 8, 7, 5, 1, 9, 6, 2, 0];

/// `ToTemporalPartialDurationRecord`: the units an object names.
#[inline(never)]
pub fn read_partial(vm: &mut Vm, v: Value) -> Res<[Option<f64>; 10]> {
    let Some(o) = v.as_object() else {
        let shown = vm.show(v);
        return Err(vm.type_error(&format!("{shown} is not a duration")));
    };
    let mut out = [None; 10];
    for i in BY_NAME {
        let key = vm.intern(UNITS[i]);
        let v = vm.get(o, key)?;
        if !v.is_undefined() {
            out[i] = Some(whole(vm, v)?);
        }
    }
    if out.iter().all(Option::is_none) {
        return Err(vm.type_error("A duration needs at least one unit, such as hours"));
    }
    Ok(out)
}

/// `ToTemporalDuration`, up to making an object of it.
#[inline(never)]
pub fn to_record(vm: &mut Vm, v: Value) -> Res<Record> {
    if let Some(super::Thing::Duration(d)) = super::held(vm, v) {
        return Ok(d);
    }
    if let Some(s) = v.as_string() {
        let text = vm.heap.text(s);
        return match parse(&text).filter(Record::is_valid) {
            Some(d) => Ok(d),
            None => Err(vm.range_error(&format!("{text} is not a duration"))),
        };
    }
    let given = read_partial(vm, v)?;
    let d = Record(given.map(|n| n.unwrap_or(0.0)));
    if !d.is_valid() {
        return Err(out_of_range(vm));
    }
    Ok(d)
}
#[cold]
#[inline(never)]
pub fn out_of_range(vm: &mut Vm) -> crate::value::Throw {
    vm.range_error("The duration is out of range or its parts have different signs")
}

/// `ParseTemporalDurationString`: `P1Y2M3W4DT5H6M7.89S`.
#[inline(never)]
pub fn parse(text: &str) -> Option<Record> {
    let (sign, rest) = match text.as_bytes().first()? {
        b'-' => (-1.0, &text[1..]),
        b'+' => (1.0, &text[1..]),
        _ => (1.0, text),
    };
    let mut rest = rest.strip_prefix(['P', 'p'])?;
    let mut out = [0.0; 10];
    // The place of the last unit read, so that none comes twice or too late.
    let mut next = 0;
    let mut time = false;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix(['T', 't']).filter(|_| !time) {
            time = true;
            next = 4;
            rest = after;
            if rest.is_empty() {
                return None;
            }
            continue;
        }
        let end = rest.bytes().take_while(u8::is_ascii_digit).count();
        if end == 0 {
            return None;
        }
        let amount: f64 = rest[..end].parse().ok()?;
        rest = &rest[end..];
        let mut nanos = None;
        if let Some(after) = rest.strip_prefix(['.', ',']).filter(|_| time) {
            let end = after.bytes().take_while(u8::is_ascii_digit).count();
            if !(1..=9).contains(&end) {
                return None;
            }
            let digits: i64 = after[..end].parse().ok()?;
            nanos = Some(digits * 10_i64.pow(9 - end as u32));
            rest = &after[end..];
        }
        let letter = rest.bytes().next()?.to_ascii_uppercase();
        // What starts with another byte than a letter may be longer than one.
        rest = rest.get(1..)?;
        let place = match (letter, time) {
            (b'Y', false) => 0,
            (b'M', false) => 1,
            (b'W', false) => 2,
            (b'D', false) => 3,
            (b'H', true) => 4,
            (b'M', true) => 5,
            (b'S', true) => 6,
            _ => return None,
        };
        if place < next {
            return None;
        }
        next = place + 1;
        out[place] = amount;
        if let Some(part) = nanos {
            // A part of an hour or minute goes on in the smaller units.
            let mut left = part * [3600, 60, 1][place - 4];
            let sizes = [60_000_000_000, 1_000_000_000, 1_000_000, 1_000, 1];
            for (i, size) in sizes.into_iter().enumerate() {
                if i + 5 > place {
                    out[i + 5] = (left / size) as f64;
                    left %= size;
                }
            }
            if !rest.is_empty() {
                return None;
            }
        }
    }
    if next == 0 {
        return None;
    }
    Some(Record(out.map(|n| n * sign + 0.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_written_duration_is_taken_apart() {
        let read = |s: &str| parse(s).map(|d| d.0);
        assert_eq!(
            read("P1Y2M3W4DT5H6M7.008009010S"),
            Some([1., 2., 3., 4., 5., 6., 7., 8., 9., 10.])
        );
        assert_eq!(
            read("-PT1.5H"),
            Some([0., 0., 0., 0., -1., -30., 0., 0., 0., 0.])
        );
        for wrong in [
            "", "P", "PT", "P1", "P1H", "PT1D", "P1M1Y", "PT1.5H1M", "P1.5D", "1D",
        ] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_duration_has_one_sign_and_an_end() {
        let mut d = Record::default();
        assert!(d.is_valid());
        d.0[6] = 9_007_199_254_740_991.0;
        assert!(d.is_valid());
        d.0[7] = 1000.0;
        assert!(!d.is_valid());
        d.0[7] = -1.0;
        assert!(!d.is_valid());
        d.0[6] = f64::MAX;
        assert!(!d.is_valid());
    }
}
