//! `Intl.RelativeTimeFormat`: `in 3 days`, `yesterday`.

use super::data::Locale;
use super::decimal::{Decimal, Digits};
use super::numbers::NumberFormat;
use super::plural::{cardinal, Operands};
use super::{
    add, alloc, coerce_options, instance, known_numbering, pieces_to_array, proto_for_new,
    read_locales, resolve, words, Key, Pieces, Report,
};
use crate::value::{Res, Value};
use crate::vm::{Call, Vm};
use std::rc::Rc;

pub struct Relative {
    locale: String,
    data: &'static Locale,
    numbering: String,
    style: &'static str,
    always: bool,
}

const UNITS: [&str; 8] = [
    "second", "minute", "hour", "day", "week", "month", "quarter", "year",
];

#[inline(never)]
pub fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let proto = proto_for_new(vm, c, "RelativeTimeFormat", |i| i.intl_relative_proto)?;
    let requested = read_locales(vm, c.arg(vm, 0))?;
    let options = coerce_options(vm, c.arg(vm, 1))?;
    options.matcher(vm)?;
    let numbering = options.keyword(vm, "numberingSystem")?;
    let key = Key {
        name: "nu",
        option: numbering.as_deref(),
        known: &known_numbering,
    };
    let mut found = resolve(vm, &requested, &[key]);
    let numbering = found.values.pop().filter(|v| !v.is_empty());
    let style = options.choice(vm, "style", &["long", "short", "narrow"], "long")?;
    let always = options.choice(vm, "numeric", &["always", "auto"], "always")? == "always";
    let relative = Relative {
        locale: found.locale,
        data: found.data,
        numbering: numbering.unwrap_or_else(|| found.data.numbering.to_owned()),
        style,
        always,
    };
    Ok(alloc(vm, proto, Rc::new(relative)))
}

impl Relative {
    #[inline(never)]
    fn pieces(&self, x: f64, unit: usize) -> Pieces {
        if !self.always && x.fract() == 0.0 {
            if let Some(word) = words::said(self.data, unit, self.style, x as i64) {
                return vec![("literal", word.to_owned())];
            }
        }
        let digits = Digits::fraction(0, 3);
        let amount = Decimal::from_f64(x.abs());
        let count = Operands::of(&digits.show(&amount), 0);
        let portugal = self.data.regions.starts_with("PT");
        let category = cardinal(self.data.language, portugal, &count);
        let past = x.is_sign_negative();
        let text = words::relative(self.data, unit, self.style, past, category);
        let mut out = Pieces::new();
        // Some forms for one or two say the number in a word.
        let (before, behind) = text.split_once('#').unwrap_or((text, ""));
        if !before.is_empty() {
            add(&mut out, "literal", before);
        }
        if text.contains('#') {
            let number = NumberFormat::plain(self.data, &self.numbering, digits);
            out.extend(number.pieces(&amount));
        }
        if !behind.is_empty() {
            add(&mut out, "literal", behind);
        }
        out
    }
}

#[inline(never)]
fn read(vm: &mut Vm, c: &Call) -> Res<(f64, usize)> {
    let x = vm.to_number(c.arg(vm, 0))?;
    let unit = vm.to_text(c.arg(vm, 1))?;
    let single = unit.strip_suffix('s').unwrap_or(&unit);
    let Some(i) = UNITS.iter().position(|u| *u == single) else {
        return Err(vm.range_error(&format!("{unit} is not a unit of time")));
    };
    if !x.is_finite() {
        return Err(vm.range_error("The time must be a finite number"));
    }
    Ok((x, i))
}

#[inline(never)]
pub fn format(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<Relative>(vm, c, "RelativeTimeFormat.prototype.format")?;
    let (x, unit) = read(vm, c)?;
    let text = super::join(&f.pieces(x, unit));
    Ok(vm.new_str(&text))
}
#[inline(never)]
pub fn format_to_parts(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<Relative>(vm, c, "RelativeTimeFormat.prototype.formatToParts")?;
    let (x, unit) = read(vm, c)?;
    let pieces = f.pieces(x, unit);
    let kinds: Vec<_> = pieces.iter().map(|p| p.0).collect();
    Ok(pieces_to_array(vm, &pieces, &|i| {
        (kinds[i] != "literal").then_some(("unit", UNITS[unit]))
    }))
}
#[inline(never)]
pub fn resolved_options(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<Relative>(vm, c, "RelativeTimeFormat.prototype.resolvedOptions")?;
    let mut out = Report::new(vm);
    out.text(vm, "locale", &f.locale);
    out.text(vm, "style", f.style);
    out.text(vm, "numeric", if f.always { "always" } else { "auto" });
    out.text(vm, "numberingSystem", &f.numbering);
    Ok(out.done())
}
