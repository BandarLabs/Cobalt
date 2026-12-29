//! Which form of a word goes with a number, and `Intl.PluralRules`.

use super::decimal::{Class, Decimal, Digits, Shown};
use super::{alloc, instance, proto_for_new, read_locales, resolve_among, Reach};
use crate::value::{Res, Value};
use crate::vm::{Call, Vm};
use std::rc::Rc;

/// What the rules look at: the number as it is written, `1.0` differing from
/// `1`.
pub struct Operands {
    /// The whole part. Of a very long one only the end, which is all the rules
    /// ask of numbers that size.
    i: u64,
    /// Digits after the point, with and without zeros at the end.
    v: usize,
    f: u64,
    t: u64,
    /// The power of ten a compact number leaves out.
    e: u32,
}

impl Operands {
    #[inline(never)]
    pub fn of(shown: &Shown, exponent: u32) -> Operands {
        let tail = |s: &str| -> u64 {
            let from = s.len().saturating_sub(17);
            let n = s[from..].parse().unwrap_or(0);
            if from > 0 && s.bytes().any(|b| b != b'0') {
                n + 100_000_000_000_000_000
            } else {
                n
            }
        };
        let mut whole = shown.whole.clone();
        let mut fraction = shown.fraction.as_str();
        // 1.2 thousand is 1200 to the rules.
        for _ in 0..exponent {
            let (digit, rest) = fraction.split_at(fraction.len().min(1));
            whole.push_str(if digit.is_empty() { "0" } else { digit });
            fraction = rest;
        }
        Operands {
            i: tail(&whole),
            v: fraction.len(),
            f: tail(fraction),
            t: tail(fraction.trim_end_matches('0')),
            e: exponent,
        }
    }
    #[inline(never)]
    fn is(&self, n: u64) -> bool {
        self.i == n && self.t == 0
    }
}

pub const CATEGORIES: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

/// Languages whose way of counting is known although their words are not.
pub const MORE: &str = "\
    af am az be bn bs cy et eu fil ga gl gu gv is ka kk km kn lo lt lv mk ml mr ms mt my pa sl sq sw \
    ta te ur uz";

/// The form for a count.
#[inline(never)]
pub fn cardinal(language: &str, portugal: bool, n: &Operands) -> &'static str {
    let Operands { i, v, f, t, e } = *n;
    let (ten, hundred) = (i % 10, i % 100);
    let teens = (12..=14).contains(&hundred);
    let tens = (11..=19).contains(&hundred);
    // A whole number, whatever zeros are written behind its point.
    let whole = t == 0;
    let one = match language {
        "en" | "de" | "nl" | "sv" | "fi" | "it" | "ca" | "pl" | "cs" | "sk" | "ro" | "et"
        | "gl" | "sw" | "ur" => i == 1 && v == 0,
        "sl" => v == 0 && hundred == 1,
        "gv" => v == 0 && ten == 1,
        "lt" => whole && ten == 1 && !tens,
        "lv" => {
            let written = f % 10 == 1 && (v != 2 || f % 100 != 11);
            whole && ten == 1 && hundred != 11 || written
        }
        "be" => whole && ten == 1 && hundred != 11,
        "is" => whole && ten == 1 && hundred != 11 || t % 10 == 1 && t % 100 != 11,
        "pt" if portugal => i == 1 && v == 0,
        "fr" | "pt" => i < 2,
        "da" => n.is(1) || t != 0 && i < 2,
        "hi" | "fa" | "bn" | "gu" | "kn" | "am" => i == 0 || n.is(1),
        "pa" => whole && i < 2,
        "fil" => {
            v == 0 && ((1..=3).contains(&i) || !matches!(ten, 4 | 6 | 9))
                || v != 0 && !matches!(f % 10, 4 | 6 | 9)
        }
        "ru" | "uk" => v == 0 && ten == 1 && hundred != 11,
        "hr" | "sr" | "bs" | "mk" => {
            v == 0 && ten == 1 && hundred != 11 || f % 10 == 1 && f % 100 != 11
        }
        "he" => i == 1 && v == 0 || i == 0 && v != 0,
        "es" | "hu" | "tr" | "el" | "bg" | "nb" | "no" | "ar" | "af" | "eu" | "ka" | "ml"
        | "mr" | "az" | "kk" | "uz" | "sq" | "ta" | "te" | "ga" | "cy" | "mt" => n.is(1),
        _ => false,
    };
    if one {
        return "one";
    }
    let round_million = e == 0 && i != 0 && i % 1_000_000 == 0 && v == 0 || e > 5;
    match language {
        "fr" | "pt" | "it" | "es" | "ca" if round_million => "many",
        "pl" if v == 0 && (2..=4).contains(&ten) && !teens => "few",
        "pl" if v == 0 => "many",
        "ru" | "uk" if v == 0 && (2..=4).contains(&ten) && !teens => "few",
        "ru" | "uk" if v == 0 => "many",
        "cs" | "sk" if v == 0 && (2..=4).contains(&i) => "few",
        "cs" | "sk" if v != 0 => "many",
        "hr" | "sr" | "bs"
            if v == 0 && (2..=4).contains(&ten) && !teens
                || (2..=4).contains(&(f % 10)) && !(12..=14).contains(&(f % 100)) =>
        {
            "few"
        }
        "ro" if v != 0 || i == 0 || (1..=19).contains(&hundred) => "few",
        "he" if i == 2 && v == 0 => "two",
        "sl" if v == 0 && hundred == 2 => "two",
        "sl" if v != 0 || (3..=4).contains(&hundred) => "few",
        "gv" if v != 0 => "many",
        "gv" if ten == 2 => "two",
        "gv" if hundred % 20 == 0 => "few",
        "lt" if !whole => "many",
        "lt" if ten >= 2 && !tens => "few",
        "lv" if whole && (ten == 0 || tens) || v == 2 && (11..=19).contains(&(f % 100)) => "zero",
        "be" if whole && (2..=4).contains(&ten) && !teens => "few",
        "be" if whole => "many",
        "cy" if n.is(0) => "zero",
        "ga" | "cy" | "mt" if n.is(2) => "two",
        "ga" if whole && (3..=6).contains(&i) => "few",
        "ga" if whole && (7..=10).contains(&i) => "many",
        "cy" if n.is(3) => "few",
        "cy" if n.is(6) => "many",
        "mt" if whole && (i == 0 || (3..=10).contains(&hundred)) => "few",
        "mt" if whole && tens => "many",
        "ar" if n.is(0) => "zero",
        "ar" if n.is(2) => "two",
        "ar" if t == 0 && (3..=10).contains(&hundred) => "few",
        "ar" if t == 0 && hundred >= 11 => "many",
        _ => "other",
    }
}

/// The form for a place in a row: first, second.
pub fn ordinal(language: &str, n: &Operands) -> &'static str {
    let (i, ten, hundred) = (n.i, n.i % 10, n.i % 100);
    // These look at the whole part alone.
    if n.t != 0 && !matches!(language, "az" | "ka" | "mk") {
        return "other";
    }
    match (language, i) {
        ("az", _) if matches!(ten, 1 | 2 | 5 | 7 | 8) => "one",
        ("az", _) if matches!(hundred, 20 | 50 | 70 | 80) => "one",
        ("az", _) if matches!(ten, 3 | 4) || hundred == 0 && i % 1000 != 0 => "few",
        ("az", _) if i == 0 || ten == 6 || matches!(hundred, 40 | 60 | 90) => "many",
        ("kk", _) if matches!(ten, 6 | 9) || ten == 0 && i != 0 => "many",
        ("en", _) if ten == 1 && hundred != 11 => "one",
        ("en", _) if ten == 2 && hundred != 12 => "two",
        ("en", _) if ten == 3 && hundred != 13 => "few",
        ("sv", _) if matches!(ten, 1 | 2) && !matches!(hundred, 11 | 12) => "one",
        ("uk", _) if ten == 3 && hundred != 13 => "few",
        ("cy", 0 | 7..=9) => "zero",
        ("cy", 3 | 4) | ("mr", 4) => "few",
        ("cy", 5 | 6) => "many",
        ("bn", 1 | 5 | 7..=10) => "one",
        ("be", _) if matches!(ten, 2 | 3) && !matches!(hundred, 12 | 13) => "few",
        ("mk", _) if ten == 1 && hundred != 11 => "one",
        ("mk", _) if ten == 2 && hundred != 12 => "two",
        ("mk", _) if matches!(ten, 7 | 8) && !matches!(hundred, 17 | 18) => "many",
        ("sq", _) if ten == 4 && hundred != 14 => "many",
        ("ka", 0) => "many",
        ("ka", _) if (2..=20).contains(&hundred) || matches!(hundred, 40 | 60 | 80) => "many",
        ("cy" | "ga" | "gu" | "mr" | "ms" | "lo" | "sq" | "ka" | "fil", 1) => "one",
        ("cy", 2) | ("bn" | "gu" | "mr", 2 | 3) => "two",
        ("bn" | "gu", 4) => "few",
        ("bn" | "gu", 6) => "many",
        ("fr" | "vi" | "ro" | "hi", 1) | ("ca", 1 | 3) | ("hu", 1 | 5) => "one",
        ("ca", 2) | ("hi", 2 | 3) => "two",
        ("ca" | "hi", 4) => "few",
        ("it", 8 | 11 | 80 | 800) | ("hi", 6) => "many",
        _ => "other",
    }
}

/// The forms a language tells apart.
fn categories(language: &str, by_place: bool) -> &'static [&'static str] {
    if by_place {
        return match language {
            "en" => &["one", "two", "few", "other"],
            "sv" | "fr" | "vi" | "ro" | "hu" => &["one", "other"],
            "uk" => &["few", "other"],
            "it" => &["many", "other"],
            "ca" => &["one", "two", "few", "other"],
            "hi" | "bn" | "gu" => &["one", "two", "few", "many", "other"],
            "cy" => &CATEGORIES,
            "mr" => &["one", "two", "few", "other"],
            "be" => &["few", "other"],
            "mk" => &["one", "two", "many", "other"],
            "az" => &["one", "few", "many", "other"],
            "kk" => &["many", "other"],
            "sq" | "ka" => &["one", "many", "other"],
            "ga" | "ms" | "lo" | "fil" => &["one", "other"],
            _ => &["other"],
        };
    }
    match language {
        "fr" | "pt" | "it" | "es" | "ca" => &["one", "many", "other"],
        "pl" | "ru" | "uk" | "cs" | "sk" | "lt" | "be" => &["one", "few", "many", "other"],
        "hr" | "ro" | "sr" | "bs" => &["one", "few", "other"],
        "he" => &["one", "two", "other"],
        "sl" => &["one", "two", "few", "other"],
        "lv" => &["zero", "one", "other"],
        "gv" | "ga" | "mt" => &["one", "two", "few", "many", "other"],
        "ar" | "cy" => &CATEGORIES,
        "km" | "lo" | "ms" | "my" | "id" | "vi" | "th" | "ja" | "zh" | "ko" => &["other"],
        _ => &["one", "other"],
    }
}

pub struct Rules {
    locale: String,
    language: &'static str,
    portugal: bool,
    by_place: bool,
    notation: &'static str,
    compact: &'static str,
    digits: Digits,
}

#[inline(never)]
pub fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let proto = proto_for_new(vm, c, "PluralRules", |i| i.intl_plural_proto)?;
    let requested = read_locales(vm, c.arg(vm, 0))?;
    let options = super::coerce_options(vm, c.arg(vm, 1))?;
    options.matcher(vm)?;
    let by_place = options.choice(vm, "type", &["cardinal", "ordinal"], "cardinal")? == "ordinal";
    let notations = ["standard", "scientific", "engineering", "compact"];
    let notation = options.choice(vm, "notation", &notations, "standard")?;
    let compact = options.choice(vm, "compactDisplay", &["short", "long"], "short")?;
    let digits = Digits::read(vm, &options, 0, 3, notation == "compact")?;
    let found = resolve_among(vm, &requested, &[], Reach::Counted);
    let own = found.locale.split('-').next();
    let more = MORE.split(' ').find(|l| Some(*l) == own);
    let rules = Rules {
        language: more.unwrap_or(found.data.language),
        portugal: found.data.regions.starts_with("PT"),
        locale: found.locale,
        by_place,
        notation,
        compact,
        digits,
    };
    Ok(alloc(vm, proto, Rc::new(rules)))
}

impl Rules {
    #[inline(never)]
    fn category(&self, x: &Decimal) -> &'static str {
        if x.class != Class::Finite {
            return "other";
        }
        let (shown, exponent) = match self.notation {
            "standard" => (self.digits.show(x), 0),
            // Only the languages with a form for millions look at the power.
            _ => {
                let power = match self.notation {
                    "scientific" => x.magnitude(),
                    _ => x.magnitude().max(0) / 3 * 3,
                };
                (self.digits.show(&x.shifted(-power)), power.max(0) as u32)
            }
        };
        let n = Operands::of(&shown, exponent);
        if self.by_place {
            ordinal(self.language, &n)
        } else {
            cardinal(self.language, self.portugal, &n)
        }
    }
}

pub fn select(vm: &mut Vm, c: &Call) -> Res<Value> {
    let rules = instance::<Rules>(vm, c, "PluralRules.prototype.select")?;
    let x = Decimal::from_value(vm, c.arg(vm, 0))?;
    let word = rules.category(&x);
    Ok(vm.new_str(word))
}

pub fn select_range(vm: &mut Vm, c: &Call) -> Res<Value> {
    let rules = instance::<Rules>(vm, c, "PluralRules.prototype.selectRange")?;
    let (from, to) = (c.arg(vm, 0), c.arg(vm, 1));
    if from.is_undefined() || to.is_undefined() {
        return Err(vm.type_error("selectRange needs a start and an end"));
    }
    let from = Decimal::from_value(vm, from)?;
    let to = Decimal::from_value(vm, to)?;
    if from.class == Class::NotANumber || to.class == Class::NotANumber {
        return Err(vm.range_error("A range cannot start or end with NaN"));
    }
    let end = rules.category(&to);
    // "1 to 2 days": English and its neighbours have only the plural after a
    // range, the others go by its end.
    let one_form = matches!(
        rules.language,
        "en" | "nl" | "sv" | "nb" | "no" | "es" | "it" | "ca"
    );
    let word = if one_form && !rules.by_place && from != to {
        "other"
    } else {
        end
    };
    Ok(vm.new_str(word))
}

#[inline(never)]
pub fn resolved_options(vm: &mut Vm, c: &Call) -> Res<Value> {
    let rules = instance::<Rules>(vm, c, "PluralRules.prototype.resolvedOptions")?;
    let mut out = super::Report::new(vm);
    out.text(vm, "locale", &rules.locale);
    out.text(
        vm,
        "type",
        if rules.by_place {
            "ordinal"
        } else {
            "cardinal"
        },
    );
    out.text(vm, "notation", rules.notation);
    if rules.notation == "compact" {
        out.text(vm, "compactDisplay", rules.compact);
    }
    rules.digits.report_sizes(vm, &mut out);
    let words = categories(rules.language, rules.by_place)
        .iter()
        .map(|word| vm.new_str(word))
        .collect();
    let list = vm.new_array(words);
    out.value(vm, "pluralCategories", list.into());
    rules.digits.report_rounding(vm, &mut out);
    Ok(out.done())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(language: &str, text: &str) -> &'static str {
        let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
        let shown = Shown {
            whole: whole.into(),
            fraction: fraction.into(),
            negative: false,
        };
        cardinal(language, false, &Operands::of(&shown, 0))
    }

    #[test]
    fn languages_count_in_their_own_way() {
        assert_eq!(form("en", "1"), "one");
        assert_eq!(form("en", "1.0"), "other");
        assert_eq!(form("fr", "0.5"), "one");
        assert_eq!(form("ru", "21"), "one");
        assert_eq!(form("ru", "22"), "few");
        assert_eq!(form("ru", "11"), "many");
        assert_eq!(form("ru", "1.5"), "other");
        assert_eq!(form("pl", "112"), "many");
        assert_eq!(form("ar", "103"), "few");
        assert_eq!(form("ar", "0"), "zero");
        assert_eq!(form("ja", "1"), "other");
        assert_eq!(form("es", "1000000"), "many");
        assert_eq!(form("lv", "10"), "zero");
        assert_eq!(form("lt", "22"), "few");
        assert_eq!(form("gv", "40"), "few");
        assert_eq!(form("sl", "102"), "two");
    }

    #[test]
    fn languages_of_central_asia_and_the_philippines_count_in_their_own_way() {
        assert_eq!(form("fil", "4"), "other");
        assert_eq!(form("fil", "5"), "one");
        assert_eq!(form("am", "0.5"), "one");
        assert_eq!(form("pa", "0"), "one");
        assert_eq!(form("uz", "2"), "other");
        let place = |language, text: &str| {
            let x = Decimal::parse(text).expect("a number");
            ordinal(language, &Operands::of(&Digits::fraction(0, 3).show(&x), 0))
        };
        assert_eq!(place("az", "3"), "few");
        assert_eq!(place("az", "20"), "one");
        assert_eq!(place("kk", "10"), "many");
        assert_eq!(place("fil", "1"), "one");
    }

    #[test]
    fn a_long_number_still_counts_by_its_last_digits() {
        let x = Decimal::parse("100000000000000000000000000000021").expect("a number");
        let shown = Digits::fraction(0, 0).show(&x);
        assert_eq!(cardinal("ru", false, &Operands::of(&shown, 0)), "one");
        assert_eq!(cardinal("en", false, &Operands::of(&shown, 0)), "other");
    }
}
