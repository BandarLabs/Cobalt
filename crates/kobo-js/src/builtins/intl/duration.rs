//! `Intl.DurationFormat`: `1 hr, 5 min` or `1:05:00`.

use super::data::Locale;
use super::decimal::{Decimal, Digits};
use super::lists::ListFormat;
use super::numbers::NumberFormat;
use super::{
    add, alloc, instance, join, known_numbering, pieces_to_array, proto_for_new, read_locales,
    resolve, strict_options, Key, Options, Pieces, Report,
};
use crate::builtins::temporal::duration::{to_record, Record, UNITS};
use crate::value::{Res, Value};
use crate::vm::{Call, Vm};
use std::rc::Rc;

/// How a unit is written, and whether also when there is nothing of it.
#[derive(Clone, Copy)]
struct Unit {
    /// `fractional` for a unit written behind the point of the one before.
    style: &'static str,
    always: bool,
}

pub struct DurationFormat {
    locale: String,
    data: &'static Locale,
    numbering: String,
    style: &'static str,
    units: [Unit; 10],
    fraction: Option<usize>,
}

const HOURS: usize = 4;
const MINUTES: usize = 5;
const SECONDS: usize = 6;

#[inline(never)]
pub fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let proto = proto_for_new(vm, c, "DurationFormat", |i| i.intl_duration_proto)?;
    let format = read(vm, c.arg(vm, 0), c.arg(vm, 1))?;
    Ok(alloc(vm, proto, Rc::new(format)))
}
/// `toLocaleString` of a duration.
#[inline(never)]
pub(crate) fn to_locale_string(
    vm: &mut Vm,
    d: &Record,
    locales: Value,
    options: Value,
) -> Res<Value> {
    let text = join(&read(vm, locales, options)?.pieces(d).0);
    Ok(vm.new_str(&text))
}
#[inline(never)]
fn read(vm: &mut Vm, locales: Value, options: Value) -> Res<DurationFormat> {
    let requested = read_locales(vm, locales)?;
    let options = strict_options(vm, options)?;
    options.matcher(vm)?;
    let numbering = options.keyword(vm, "numberingSystem")?;
    let key = Key {
        name: "nu",
        option: numbering.as_deref(),
        known: &known_numbering,
    };
    let mut found = resolve(vm, &requested, &[key]);
    let numbering = found.values.pop().filter(|v| !v.is_empty());
    let styles = ["long", "short", "narrow", "digital"];
    let style = options.choice(vm, "style", &styles, "short")?;
    let nothing = Unit {
        style: "",
        always: false,
    };
    let mut units = [nothing; 10];
    let mut before = "";
    for (i, unit) in units.iter_mut().enumerate() {
        *unit = read_unit(vm, &options, i, style, before)?;
        if i >= HOURS {
            before = unit.style;
        }
    }
    let fraction = options.number(vm, "fractionalDigits", 0, 9)?;
    Ok(DurationFormat {
        locale: found.locale,
        numbering: numbering.unwrap_or_else(|| found.data.numbering.to_owned()),
        data: found.data,
        style,
        units,
        fraction,
    })
}

/// `GetDurationUnitOptions`
fn read_unit(
    vm: &mut Vm,
    options: &Options,
    i: usize,
    base: &'static str,
    before: &str,
) -> Res<Unit> {
    let name = UNITS[i];
    let choices = ["long", "short", "narrow", "numeric", "2-digit"];
    let choices = match i {
        ..HOURS => &choices[..3],
        HOURS..=SECONDS => &choices[..],
        _ => &choices[..4],
    };
    let digits = matches!(before, "fractional" | "numeric" | "2-digit");
    let mut always = true;
    let mut style = match options.one_of(vm, name, choices)? {
        Some(style) => style,
        None if base == "digital" => {
            always = (HOURS..=SECONDS).contains(&i);
            if i < HOURS {
                "short"
            } else {
                "numeric"
            }
        }
        None if digits => {
            always = matches!(i, MINUTES | SECONDS);
            "numeric"
        }
        None => {
            always = false;
            base
        }
    };
    if style == "numeric" && i > SECONDS {
        style = "fractional";
        always = false;
    }
    let field = format!("{name}Display");
    let usual = if always { "always" } else { "auto" };
    let always = options.choice(vm, &field, &["auto", "always"], usual)? == "always";
    let plain = !matches!(style, "fractional" | "numeric" | "2-digit");
    if always && style == "fractional"
        || before == "fractional" && style != "fractional"
        || digits && plain
    {
        return Err(vm.range_error(&format!(
            "The style of {name} does not fit the units before"
        )));
    }
    if matches!(i, MINUTES | SECONDS) && digits {
        style = "2-digit";
    }
    Ok(Unit { style, always })
}

impl DurationFormat {
    /// `PartitionDurationFormatPattern`: the pieces, and the unit each belongs
    /// to.
    #[inline(never)]
    fn pieces(&self, d: &Record) -> (Pieces, Vec<Option<&'static str>>) {
        let negative = d.sign() < 0;
        // The mark in a time of day is the one between hours and minutes.
        let time = self.data.time.trim_start_matches(['H', 'h']);
        let mark = time.chars().next().unwrap_or(':').to_string();
        let mut signed = true;
        // Whether the next number joins the last one behind a colon.
        let mut joined = false;
        let mut parts: Vec<(Pieces, Vec<Option<&'static str>>)> = Vec::new();
        for (i, unit) in self.units.iter().enumerate() {
            let last = self.units.get(i + 1).map(|u| u.style) == Some("fractional");
            let amount = if last {
                d.with_fraction(i)
            } else {
                Decimal::from_f64(d.0[i])
            };
            let needed = i == MINUTES
                && joined
                && (self.units[SECONDS].always || d.0[SECONDS..].iter().any(|n| *n != 0.0));
            if !amount.is_zero() || unit.always || needed {
                let mut amount = amount;
                if amount.is_zero() {
                    // Minus nothing shows that what follows is negative.
                    amount.negative = signed && negative;
                }
                let least_whole = if unit.style == "2-digit" { 2 } else { 1 };
                let digits = if last {
                    let least = self.fraction.unwrap_or(0);
                    Digits::cut(least_whole, least, self.fraction.unwrap_or(9))
                } else {
                    Digits::cut(least_whole, 0, 3)
                };
                let name = UNITS[i].trim_end_matches('s');
                let numeric = matches!(unit.style, "numeric" | "2-digit");
                let words = (!numeric).then_some((name, unit.style));
                let number =
                    NumberFormat::part_of_time(self.data, &self.numbering, digits, words, signed);
                signed = false;
                let number = number.pieces(&amount);
                let units = vec![Some(name); number.len()];
                match parts.last_mut().filter(|_| joined) {
                    Some((pieces, of)) => {
                        add(pieces, "literal", &mark);
                        of.push(None);
                        pieces.extend(number);
                        of.extend(units);
                    }
                    None => parts.push((number, units)),
                }
                joined |= numeric;
            }
            if last {
                break;
            }
        }
        let style = match self.style {
            "digital" => "short",
            style => style,
        };
        let texts = parts.iter().map(|p| join(&p.0)).collect();
        let (mut out, mut of) = (Pieces::new(), Vec::new());
        let mut parts = parts.into_iter();
        for (kind, text) in ListFormat::of_units(self.data, style).pieces(texts) {
            if kind == "literal" {
                out.push((kind, text));
                of.push(None);
            } else if let Some((pieces, units)) = parts.next() {
                out.extend(pieces);
                of.extend(units);
            }
        }
        (out, of)
    }
}

#[inline(never)]
pub fn format(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<DurationFormat>(vm, c, "DurationFormat.prototype.format")?;
    let d = to_record(vm, c.arg(vm, 0))?;
    let text = join(&f.pieces(&d).0);
    Ok(vm.new_str(&text))
}
#[inline(never)]
pub fn format_to_parts(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<DurationFormat>(vm, c, "DurationFormat.prototype.formatToParts")?;
    let d = to_record(vm, c.arg(vm, 0))?;
    let (pieces, of) = f.pieces(&d);
    Ok(pieces_to_array(vm, &pieces, &|i| {
        of[i].map(|unit| ("unit", unit))
    }))
}

#[inline(never)]
pub fn resolved_options(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<DurationFormat>(vm, c, "DurationFormat.prototype.resolvedOptions")?;
    let mut out = Report::new(vm);
    out.text(vm, "locale", &f.locale);
    out.text(vm, "numberingSystem", &f.numbering);
    out.text(vm, "style", f.style);
    for (name, unit) in UNITS.iter().zip(&f.units) {
        let style = match unit.style {
            "fractional" => "numeric",
            style => style,
        };
        out.text(vm, name, style);
        let display = if unit.always { "always" } else { "auto" };
        out.text(vm, &format!("{name}Display"), display);
    }
    if let Some(n) = f.fraction {
        out.number(vm, "fractionalDigits", n);
    }
    Ok(out.done())
}
