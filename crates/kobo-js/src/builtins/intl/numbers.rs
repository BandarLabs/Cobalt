//! `Intl.NumberFormat`, and the same for the methods of numbers.

use super::data::{self, Locale};
use super::decimal::{Class, Decimal, Digits, Shown};
use super::plural::{cardinal, Operands};
use super::{
    add, alloc, bound, coerce_options, construct_old, currency, held, instance, join,
    known_numbering, pieces_to_array, put, ranged, read_locales, resolve, units, unwrap_old, words,
    Key, Options, Pieces, Range, Report,
};
use crate::value::{Res, Value};
use crate::vm::{Call, Vm};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Style {
    Decimal,
    Percent,
    Currency,
    Unit,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Notation {
    Standard,
    Scientific,
    Engineering,
    Compact,
}

/// Everything a formatter needs, resolved.
pub(crate) struct NumberFormat {
    locale: String,
    data: &'static Locale,
    numbering: String,
    style: Style,
    currency: String,
    currency_display: &'static str,
    accounting: bool,
    unit: String,
    unit_display: &'static str,
    digits: Digits,
    /// `min2`, `auto`, `always`, or nothing for no groups.
    grouping: &'static str,
    notation: Notation,
    compact_long: bool,
    sign: &'static str,
}

/// The words beside a number, with the space between as a piece of its own.
#[inline(never)]
fn spaced(out: &mut Pieces, text: &str, kind: &'static str) {
    let body = text.trim_start();
    let word = body.trim_end();
    for (kind, piece) in [
        ("literal", &text[..text.len() - body.len()]),
        (kind, word),
        ("literal", &body[word.len()..]),
    ] {
        if !piece.is_empty() {
            add(out, kind, piece);
        }
    }
}

impl NumberFormat {
    /// A formatter for whole numbers inside other text, such as `in 1,000
    /// days`.
    #[inline(never)]
    pub fn plain(data: &'static Locale, numbering: &str, digits: Digits) -> NumberFormat {
        NumberFormat {
            locale: String::new(),
            data,
            numbering: numbering.to_owned(),
            style: Style::Decimal,
            currency: String::new(),
            currency_display: "symbol",
            accounting: false,
            unit: String::new(),
            unit_display: "short",
            digits,
            grouping: "auto",
            notation: Notation::Standard,
            compact_long: false,
            sign: "auto",
        }
    }

    /// A formatter for one part of a length of time.
    pub fn part_of_time(
        data: &'static Locale,
        numbering: &str,
        digits: Digits,
        unit: Option<(&str, &'static str)>,
        signed: bool,
    ) -> NumberFormat {
        let mut out = NumberFormat::plain(data, numbering, digits);
        match unit {
            Some((unit, display)) => {
                out.style = Style::Unit;
                unit.clone_into(&mut out.unit);
                out.unit_display = display;
            }
            None => out.grouping = "",
        }
        if !signed {
            out.sign = "never";
        }
        out
    }

    /// Reads the languages and options in the order scripts can watch.
    #[inline(never)]
    fn read(vm: &mut Vm, locales: Value, options: Value) -> Res<NumberFormat> {
        let requested = read_locales(vm, locales)?;
        let options = coerce_options(vm, options)?;
        options.matcher(vm)?;
        let numbering = options.keyword(vm, "numberingSystem")?;
        let key = Key {
            name: "nu",
            option: numbering.as_deref(),
            known: &known_numbering,
        };
        let found = resolve(vm, &requested, &[key]);
        let numbering = found.values.into_iter().next().filter(|v| !v.is_empty());

        let styles = ["decimal", "percent", "currency", "unit"];
        let style = match options.choice(vm, "style", &styles, "decimal")? {
            "percent" => Style::Percent,
            "currency" => Style::Currency,
            "unit" => Style::Unit,
            _ => Style::Decimal,
        };
        let code = options.text(vm, "currency")?;
        if let Some(code) = &code {
            if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_alphabetic()) {
                return Err(vm.range_error(&format!("{code} is not a currency code")));
            }
        } else if style == Style::Currency {
            return Err(vm.type_error("A currency code is needed with the currency style"));
        }
        let displays = ["code", "symbol", "narrowSymbol", "name"];
        let currency_display = options.choice(vm, "currencyDisplay", &displays, "symbol")?;
        let signs = ["standard", "accounting"];
        let accounting = options.choice(vm, "currencySign", &signs, "standard")? != "standard";
        let unit = options.text(vm, "unit")?;
        if let Some(unit) = &unit {
            if !units::is_unit(unit) {
                return Err(vm.range_error(&format!("{unit} is not a unit")));
            }
        } else if style == Style::Unit {
            return Err(vm.type_error("A unit is needed with the unit style"));
        }
        let displays = ["short", "narrow", "long"];
        let unit_display = options.choice(vm, "unitDisplay", &displays, "short")?;
        let notations = ["standard", "scientific", "engineering", "compact"];
        let notation = match options.choice(vm, "notation", &notations, "standard")? {
            "scientific" => Notation::Scientific,
            "engineering" => Notation::Engineering,
            "compact" => Notation::Compact,
            _ => Notation::Standard,
        };
        let currency = code.unwrap_or_default().to_ascii_uppercase();
        let (least, most) = match style {
            Style::Currency if notation == Notation::Standard => {
                let n = currency::digits(&currency);
                (n, n)
            }
            Style::Currency if notation != Notation::Compact => (0, 3),
            Style::Percent | Style::Currency => (0, 0),
            _ => (0, 3),
        };
        let compact = notation == Notation::Compact;
        let digits = Digits::read(vm, &options, least, most, compact)?;
        let displays = ["short", "long"];
        let compact_long = options.choice(vm, "compactDisplay", &displays, "short")? == "long";
        let grouping = read_grouping(vm, &options, if compact { "min2" } else { "auto" })?;
        let signs = ["auto", "never", "always", "exceptZero", "negative"];
        let sign = options.choice(vm, "signDisplay", &signs, "auto")?;
        Ok(NumberFormat {
            locale: found.locale,
            data: found.data,
            numbering: numbering.unwrap_or_else(|| found.data.numbering.to_owned()),
            style,
            currency,
            currency_display,
            accounting,
            unit: unit.unwrap_or_default(),
            unit_display,
            digits,
            grouping,
            notation,
            compact_long,
            sign,
        })
    }

    #[inline(never)]
    pub fn text(&self, x: &Decimal) -> String {
        join(&self.pieces(x))
    }

    /// `PartitionNumberPattern`
    #[inline(never)]
    pub fn pieces(&self, x: &Decimal) -> Pieces {
        let x = if self.style == Style::Percent {
            x.shifted(2)
        } else {
            x.clone()
        };
        let power = match self.notation {
            _ if x.class != Class::Finite || x.is_zero() => 0,
            Notation::Standard => 0,
            _ => {
                let power = self.power(x.magnitude());
                // 999.9 thousand may round up to one million.
                let shown = self.digits.show(&x.shifted(-power));
                let grown = shown.whole.trim_start_matches('0').len() as i32 - 1;
                let next = x.magnitude() + 1;
                if grown > x.magnitude() - power && !shown.is_zero() {
                    self.power(next)
                } else {
                    power
                }
            }
        };
        let shown = self.digits.show(&x.shifted(-power));
        let zero = x.class == Class::Finite && shown.is_zero();
        let sign = match (self.sign, x.negative) {
            ("auto", true) | ("always", true) => Some(true),
            ("always", false) => Some(false),
            ("exceptZero", negative) if !zero && x.class != Class::NotANumber => Some(negative),
            ("negative", true) if !zero => Some(true),
            _ => None,
        };
        let mut number = Pieces::new();
        match x.class {
            Class::NotANumber => {
                add(&mut number, "nan", self.data.nan);
            }
            Class::Infinite => add(&mut number, "infinity", "∞"),
            Class::Finite => self.number(&mut number, &shown),
        }
        let count = Operands::of(
            &shown,
            // Whatever is in front of its power, 1E4 is not one of anything.
            if self.notation == Notation::Standard {
                0
            } else {
                power.max(0) as u32
            },
        );
        let portugal = self.data.is_portugal();
        let kind = match x.class {
            Class::Finite => cardinal(self.data.language, portugal, &count),
            _ => "other",
        };
        if x.class == Class::Finite {
            match self.notation {
                Notation::Scientific | Notation::Engineering => {
                    add(&mut number, "exponentSeparator", "E");
                    if power < 0 {
                        add(&mut number, "exponentMinusSign", self.minus());
                    }
                    let digits = self.digits_of(power.unsigned_abs().to_string());
                    put(&mut number, "exponentInteger", digits);
                }
                Notation::Compact if power > 0 => {
                    // The word is chosen by the number in front of it.
                    let near = Operands::of(&shown, 0);
                    let near = cardinal(self.data.language, portugal, &near);
                    let whole = shown.whole.trim_start_matches('0').len() as i32;
                    let forms = self.compact_entry(power + whole - 1).1;
                    self.compact_word(&mut number, forms, near);
                }
                _ => {}
            }
        }
        self.dress(number, sign, kind)
    }

    /// The power of ten to take out of a number of some magnitude.
    #[inline(never)]
    fn power(&self, magnitude: i32) -> i32 {
        match self.notation {
            Notation::Standard => 0,
            Notation::Scientific => magnitude,
            Notation::Engineering => magnitude.div_euclid(3) * 3,
            Notation::Compact => self.compact_entry(magnitude).0,
        }
    }
    /// The power of ten a word stands for and its forms, for numbers of some
    /// magnitude. The table holds `3=K`, or `4:3=K` where the word for the
    /// third power changes from the fourth on.
    #[inline(never)]
    fn compact_entry(&self, magnitude: i32) -> (i32, &'static str) {
        let words = if self.compact_long {
            self.data.compact_long
        } else {
            self.data.compact
        };
        let entries = words.split(' ').filter_map(|entry| {
            let (zeros, word) = entry.split_once('=')?;
            let (from, power) = zeros.split_once(':').unwrap_or((zeros, zeros));
            let from: i32 = from.parse().ok()?;
            (from <= magnitude).then_some((power.parse().ok()?, word))
        });
        entries.last().unwrap_or((0, ""))
    }
    /// Puts the word of a compact number beside it. In the table `~` is a
    /// space that holds and `_` one that does not; `#` is the number where it
    /// does not come first.
    fn compact_word(&self, number: &mut Pieces, forms: &'static str, category: &str) {
        let is_one = matches!(number.as_slice(), [("integer", _)])
            && number[0].1 == self.digits_of("1".to_owned());
        // A thousand is `mille` in French, and not `1 mille`.
        if let Some(alone) = forms.strip_prefix("9!").filter(|_| is_one) {
            let word = alone.split('|').next().unwrap_or_default();
            *number = vec![("compact", word.to_owned())];
            return;
        }
        let word = data::spaces(words::form(forms, category)).replace('~', "\u{a0}");
        let (before, behind) = word.split_once('#').unwrap_or(("", &word));
        let mut out = Pieces::new();
        spaced(&mut out, before, "compact");
        out.append(number);
        spaced(&mut out, behind, "compact");
        *number = out;
    }

    #[inline(never)]
    fn digits_of(&self, text: String) -> String {
        data::with_digits(text, &self.numbering)
    }
    #[inline(never)]
    fn minus(&self) -> &'static str {
        if self.data.numbering == "arab" && self.numbering != "arab" {
            "\u{200e}-"
        } else {
            self.data.minus
        }
    }
    /// The point and the mark between groups. They follow the digits: Arabic
    /// ones have marks of their own in every language.
    #[inline(never)]
    fn marks(&self) -> (&'static str, &'static str) {
        match (self.numbering.as_str(), self.data.numbering) {
            ("arab", _) => ("\u{66b}", "\u{66c}"),
            (_, "arab") => (".", ","),
            _ if self.style == Style::Currency => (self.data.money_decimal, self.data.money_group),
            _ => (self.data.decimal, self.data.group),
        }
    }

    #[inline(never)]
    fn number(&self, out: &mut Pieces, shown: &Shown) {
        let (point, mark) = self.marks();
        let whole = &shown.whole;
        let least = match self.grouping {
            "min2" => 2,
            "auto" => {
                if self.data.least_group == "1" {
                    1
                } else {
                    2
                }
            }
            "always" => 1,
            _ => usize::MAX - 3,
        };
        if whole.len() >= 3 + least {
            let head = whole.len() - 3;
            let size = if self.data.pairs == "yes" { 2 } else { 3 };
            let first = (head - 1) % size + 1;
            let mut at = 0;
            let mut end = first;
            while at < head {
                put(out, "integer", self.digits_of(whole[at..end].to_owned()));
                add(out, "group", mark);
                (at, end) = (end, end + size);
            }
            put(out, "integer", self.digits_of(whole[head..].to_owned()));
        } else {
            put(out, "integer", self.digits_of(whole.clone()));
        }
        if !shown.fraction.is_empty() {
            add(out, "decimal", point);
            put(out, "fraction", self.digits_of(shown.fraction.clone()));
        }
    }

    /// Puts the sign and the currency, percent or unit around a number.
    fn dress(&self, number: Pieces, sign: Option<bool>, kind: &str) -> Pieces {
        let mut out = Pieces::with_capacity(number.len() + 3);
        let by_name = self.currency_display == "name";
        let patterns = match self.style {
            Style::Percent => self.data.percent,
            Style::Currency if by_name => self.data.named_money,
            Style::Currency if self.accounting => self.data.accounts,
            Style::Currency => self.data.currency,
            _ => "#",
        };
        let (plain, signed) = patterns.split_once(';').unwrap_or((patterns, ""));
        // Accounts put negative amounts in brackets and need no sign then.
        let brackets = signed.contains('(');
        let (pattern, sign) = match sign {
            Some(true) if brackets => (signed, None),
            Some(_) if !brackets && !signed.is_empty() => (signed, sign),
            _ => (plain, sign),
        };
        let mut sign = sign.map(|negative| match negative {
            true => ("minusSign", self.minus().to_owned()),
            // The mark of direction in front of a minus belongs to any sign.
            false => {
                let mark = self
                    .minus()
                    .chars()
                    .next()
                    .filter(|c| matches!(c, '\u{200e}' | '\u{61c}'));
                ("plusSign", mark.into_iter().chain(['+']).collect())
            }
        });
        let mut behind = None;
        let mut number = Some(number);
        if self.style == Style::Unit {
            let (before, after) = units::around(self.data, &self.unit, self.unit_display, kind);
            if !before.is_empty() {
                spaced(&mut out, &before, "unit");
            }
            if after.is_none() {
                number = None;
            }
            behind = after;
        }
        if !pattern.contains('-') {
            out.extend(sign.take());
        }
        let mut literal = String::new();
        for (i, c) in pattern.char_indices() {
            if !matches!(c, '#' | '¤' | '%' | '\u{66a}' | '-') {
                literal.push(c);
                continue;
            }
            if !literal.is_empty() {
                put(&mut out, "literal", std::mem::take(&mut literal));
            }
            match c {
                '#' => out.extend(number.take().into_iter().flatten()),
                '-' => out.extend(sign.take()),
                '¤' => {
                    let symbol = match self.currency_display {
                        "name" => currency::words(self.data, &self.currency, kind),
                        "code" => self.currency.clone(),
                        display => {
                            currency::symbol(self.data, &self.currency, display == "narrowSymbol")
                        }
                    };
                    // Letters need a space where a sign does not.
                    let after = !by_name
                        && pattern[i + c.len_utf8()..].starts_with('#')
                        && symbol.ends_with(char::is_alphabetic);
                    let before = !by_name && pattern[..i].ends_with('#');
                    if before && symbol.starts_with(char::is_alphabetic) {
                        add(&mut out, "literal", "\u{a0}");
                    }
                    put(&mut out, "currency", symbol);
                    if after {
                        add(&mut out, "literal", "\u{a0}");
                    }
                }
                c => {
                    let latin = !self.numbering.starts_with("arab") && c == '\u{66a}';
                    put(
                        &mut out,
                        "percentSign",
                        if latin { '%' } else { c }.to_string(),
                    );
                }
            }
        }
        if !literal.is_empty() {
            put(&mut out, "literal", literal);
        }
        if let Some(behind) = behind {
            spaced(&mut out, &behind, "unit");
        }
        out
    }

    /// `PartitionNumberRangePattern`: the pieces, and which end each belongs
    /// to.
    #[inline(never)]
    fn range(&self, from: &Decimal, to: &Decimal) -> Range {
        let (x, y) = (self.pieces(from), self.pieces(to));
        if x == y {
            let mut out: Pieces = vec![("approximatelySign", "~".into())];
            out.extend(x);
            let shared = vec!["shared"; out.len()];
            return (out, shared);
        }
        // What stands around both numbers is written once: "3–5 km". A single
        // character is written twice: "$3 – $5".
        let around = |p: &(&str, String)| {
            matches!(
                p.0,
                "currency"
                    | "unit"
                    | "percentSign"
                    | "literal"
                    | "compact"
                    | "minusSign"
                    | "plusSign"
            )
        };
        let count = |x: &Pieces, y: &Pieces, back: bool| {
            let same =
                |(a, b): &(&(&'static str, String), &(&'static str, String))| a == b && around(a);
            let (n, part) = if back {
                let n = x.iter().rev().zip(y.iter().rev()).take_while(same).count();
                (n, &x[x.len() - n..])
            } else {
                let n = x.iter().zip(y).take_while(same).count();
                (n, &x[..n])
            };
            let long = part.iter().map(|p| p.1.chars().count()).sum::<usize>() > 1
                || self.style != Style::Unit;
            if long {
                n
            } else {
                0
            }
        };
        let (mut head, mut tail) = (count(&x, &y, false), count(&x, &y, true));
        // A unit stands by itself; all else around a number goes together.
        if self.style != Style::Unit && head + tail < 2 {
            (head, tail) = (0, 0);
        }
        let bare = |p: Option<&(&str, String)>| matches!(p, Some(("integer" | "fraction", _)));
        let close = bare(x[..x.len() - tail].last()) && bare(y.get(head));
        let between = match self.data.language {
            "pt" => " - ",
            _ if close => "–",
            _ => " – ",
        };
        ranged(&x, &y, head, tail, between)
    }
}

/// `GetBooleanOrStringNumberFormatOption` for `useGrouping`.
fn read_grouping(vm: &mut Vm, options: &Options, usual: &'static str) -> Res<&'static str> {
    let v = options.get(vm, "useGrouping")?;
    if v.is_undefined() {
        return Ok(usual);
    }
    if v == Value::TRUE {
        return Ok("always");
    }
    if !vm.truthy(v) {
        return Ok("");
    }
    let text = vm.to_text(v)?;
    match text.as_str() {
        "true" | "false" => Ok(usual),
        "min2" => Ok("min2"),
        "auto" => Ok("auto"),
        "always" => Ok("always"),
        _ => Err(super::not_a_choice(vm, "useGrouping", &text)),
    }
}

// ---- The object ----

#[inline(never)]
pub fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let proto = super::service_proto(vm, c, |i| i.intl_number_proto)?;
    let format = NumberFormat::read(vm, c.arg(vm, 0), c.arg(vm, 1))?;
    let made = alloc(vm, proto, Rc::new(format));
    construct_old(vm, c, vm.intr.intl_number_proto, made)
}

/// The getter `format`.
#[inline(never)]
pub fn format(vm: &mut Vm, c: &Call) -> Res<Value> {
    let name = "NumberFormat.prototype.format";
    let (this, _): (_, Rc<NumberFormat>) = unwrap_old(vm, c, vm.intr.intl_number_proto, name)?;
    Ok(bound(vm, this, 1, format_bound))
}
fn format_bound(vm: &mut Vm, c: &Call) -> Res<Value> {
    let this = vm.captured(c, 0);
    let x = Decimal::from_value(vm, c.arg(vm, 0))?;
    let Some(f) = held::<NumberFormat>(vm, this) else {
        return Ok(Value::UNDEFINED);
    };
    let text = f.text(&x);
    Ok(vm.new_str(&text))
}

#[inline(never)]
pub fn format_to_parts(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<NumberFormat>(vm, c, "NumberFormat.prototype.formatToParts")?;
    let x = Decimal::from_value(vm, c.arg(vm, 0))?;
    Ok(pieces_to_array(vm, &f.pieces(&x), &|_| None))
}

#[inline(never)]
fn read_range(vm: &mut Vm, c: &Call) -> Res<(Decimal, Decimal)> {
    let (from, to) = (c.arg(vm, 0), c.arg(vm, 1));
    if from.is_undefined() || to.is_undefined() {
        return Err(vm.type_error("A range needs a start and an end"));
    }
    let from = Decimal::from_value(vm, from)?;
    let to = Decimal::from_value(vm, to)?;
    if from.class == Class::NotANumber || to.class == Class::NotANumber {
        return Err(vm.range_error("A range cannot start or end with NaN"));
    }
    Ok((from, to))
}
pub fn format_range(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<NumberFormat>(vm, c, "NumberFormat.prototype.formatRange")?;
    let (from, to) = read_range(vm, c)?;
    let text = join(&f.range(&from, &to).0);
    Ok(vm.new_str(&text))
}
pub fn format_range_to_parts(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<NumberFormat>(vm, c, "NumberFormat.prototype.formatRangeToParts")?;
    let (from, to) = read_range(vm, c)?;
    let (pieces, source) = f.range(&from, &to);
    Ok(pieces_to_array(vm, &pieces, &|i| {
        Some(("source", source[i]))
    }))
}

#[inline(never)]
pub fn resolved_options(vm: &mut Vm, c: &Call) -> Res<Value> {
    let name = "NumberFormat.prototype.resolvedOptions";
    let (_, f): (_, Rc<NumberFormat>) = unwrap_old(vm, c, vm.intr.intl_number_proto, name)?;
    let mut out = Report::new(vm);
    out.text(vm, "locale", &f.locale);
    out.text(vm, "numberingSystem", &f.numbering);
    let style = match f.style {
        Style::Decimal => "decimal",
        Style::Percent => "percent",
        Style::Currency => "currency",
        Style::Unit => "unit",
    };
    out.text(vm, "style", style);
    if f.style == Style::Currency {
        out.text(vm, "currency", &f.currency);
        out.text(vm, "currencyDisplay", f.currency_display);
        out.text(
            vm,
            "currencySign",
            if f.accounting {
                "accounting"
            } else {
                "standard"
            },
        );
    }
    if f.style == Style::Unit {
        out.text(vm, "unit", &f.unit);
        out.text(vm, "unitDisplay", f.unit_display);
    }
    f.digits.report_sizes(vm, &mut out);
    if f.grouping.is_empty() {
        out.value(vm, "useGrouping", Value::FALSE);
    } else {
        out.text(vm, "useGrouping", f.grouping);
    }
    let notation = match f.notation {
        Notation::Standard => "standard",
        Notation::Scientific => "scientific",
        Notation::Engineering => "engineering",
        Notation::Compact => "compact",
    };
    out.text(vm, "notation", notation);
    if f.notation == Notation::Compact {
        out.text(
            vm,
            "compactDisplay",
            if f.compact_long { "long" } else { "short" },
        );
    }
    out.text(vm, "signDisplay", f.sign);
    f.digits.report_rounding(vm, &mut out);
    Ok(out.done())
}

/// `toLocaleString` of a number or BigInt, with the arguments it was given.
#[inline(never)]
pub(crate) fn to_locale_string(
    vm: &mut Vm,
    x: Value,
    locales: Value,
    options: Value,
) -> Res<Value> {
    let f = if locales.is_undefined() && options.is_undefined() {
        // By far the most common call needs nothing to be looked up.
        let data = match &*vm.locale {
            "en-US" => data::english(),
            _ => super::usual(vm).0,
        };
        NumberFormat::plain(data, data.numbering, Digits::fraction(0, 3))
    } else {
        NumberFormat::read(vm, locales, options)?
    };
    let x = Decimal::from_value(vm, x)?;
    let text = f.text(&x);
    Ok(vm.new_str(&text))
}
