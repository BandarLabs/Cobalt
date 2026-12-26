//! Units of measure.

use super::data::Locale;
use super::words;

/// The units there are, sorted.
pub const NAMES: [&str; 45] = [
    "acre",
    "bit",
    "byte",
    "celsius",
    "centimeter",
    "day",
    "degree",
    "fahrenheit",
    "fluid-ounce",
    "foot",
    "gallon",
    "gigabit",
    "gigabyte",
    "gram",
    "hectare",
    "hour",
    "inch",
    "kilobit",
    "kilobyte",
    "kilogram",
    "kilometer",
    "liter",
    "megabit",
    "megabyte",
    "meter",
    "microsecond",
    "mile",
    "mile-scandinavian",
    "milliliter",
    "millimeter",
    "millisecond",
    "minute",
    "month",
    "nanosecond",
    "ounce",
    "percent",
    "petabyte",
    "pound",
    "second",
    "stone",
    "terabit",
    "terabyte",
    "week",
    "yard",
    "year",
];
/// Pairs with forms of their own in some languages.
const SPEEDS: [&str; 5] = [
    "kilometer-per-hour",
    "liter-per-kilometer",
    "meter-per-second",
    "mile-per-gallon",
    "mile-per-hour",
];

#[inline(never)]
fn place(unit: &str) -> Option<usize> {
    NAMES.binary_search(&unit).ok()
}

/// `IsWellFormedUnitIdentifier`
pub fn is_unit(unit: &str) -> bool {
    match unit.split_once("-per-") {
        Some((above, below)) => place(above).is_some() && place(below).is_some(),
        None => place(unit).is_some(),
    }
}

/// What a language writes before and behind a number that counts a unit. The
/// number itself is left out where a word says it all.
#[inline(never)]
pub fn around(data: &Locale, unit: &str, style: &str, category: &str) -> (String, Option<String>) {
    let text = if let Some(i) = SPEEDS.iter().position(|s| *s == unit) {
        words::speed(data, i, style, category).to_owned()
    } else if let Some((above, below)) = unit.split_once("-per-") {
        let (above, below) = (place(above).unwrap_or(0), place(below).unwrap_or(0));
        words::unit_per(data, above, below, style, category)
    } else {
        words::unit(data, place(unit).unwrap_or(0), style, category).to_owned()
    };
    match text.split_once('#') {
        Some((before, behind)) => (before.to_owned(), Some(behind.to_owned())),
        None => (text, None),
    }
}

#[cfg(test)]
mod tests {
    use super::super::data::LOCALES;
    use super::*;

    #[test]
    fn units_are_put_together() {
        assert!(NAMES.is_sorted());
        let english = |unit, style, category| {
            let (before, behind) = around(&LOCALES[0], unit, style, category);
            format!("{before}#{}", behind.unwrap_or_default())
        };
        let long = "kilometer-per-hour";
        assert_eq!(english(long, "long", "other"), "# kilometers per hour");
        assert_eq!(english("mile", "long", "one"), "# mile");
        assert_eq!(english(long, "narrow", "other"), "#km/h");
        assert_eq!(english("liter-per-day", "short", "other"), "# L/d");
        assert!(is_unit("meter-per-second") && !is_unit("furlong") && !is_unit("per-hour"));
    }
}
