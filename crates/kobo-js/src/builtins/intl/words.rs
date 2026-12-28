//! The words of each language for lengths of time, units and the dates of
//! other calendars.
//!
//! They are packed, a language at a time, and unpacked when a page first asks
//! for one of them. The files they come from are in `words`, and
//! `tools/intl-words` says how those are made.

use super::data::Locale;
use super::plural::CATEGORIES;
use std::sync::Mutex;

static PACKED: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/words.rs"));

/// The languages unpacked so far. There are few and each is kept for good, so
/// that every formatter can point into it.
static UNPACKED: Mutex<Vec<(&str, &str)>> = Mutex::new(Vec::new());

#[inline(never)]
fn all(data: &Locale) -> &'static str {
    let name = match (data.language, data.script) {
        ("zh", "Hant") => "zh-Hant",
        ("no", _) => "nb",
        ("pt", _) if data.regions.starts_with("PT") => "pt-PT",
        (language, _) => language,
    };
    // A panic elsewhere cannot leave the list half changed.
    let mut unpacked = UNPACKED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = unpacked.iter().find(|w| w.0 == name) {
        return found.1;
    }
    let found = PACKED.iter().find(|w| w.0 == name);
    let Some((name, packed)) = found.or(PACKED.iter().find(|w| w.0 == "en")) else {
        return "";
    };
    let bytes = miniz_oxide::inflate::decompress_to_vec(packed).unwrap_or_default();
    let text: &'static str = String::from_utf8(bytes).unwrap_or_default().leak();
    unpacked.push((name, text));
    text
}

const PARTS: [&str; 5] = ["%relative", "%units", "%per", "%speeds", "%dates"];

/// The lines of one part, by the line it starts with.
#[inline(never)]
fn part(data: &Locale, name: &'static str) -> impl Iterator<Item = &'static str> {
    let lines = all(data).lines().skip_while(move |line| *line != name);
    lines.skip(1).take_while(|line| !PARTS.contains(line))
}

/// The form for a plural category.
#[inline(never)]
fn form(forms: &'static str, category: &str) -> &'static str {
    if !forms.contains('|') {
        return forms;
    }
    let number = CATEGORIES.iter().position(|c| *c == category);
    let digit = b'0' + number.unwrap_or(5) as u8;
    let own = |f: &&str| f.as_bytes().first() == Some(&digit);
    let found = forms.split('|').find(own).or(forms.split('|').next_back());
    found.and_then(|f| f.get(1..)).unwrap_or_default()
}

#[inline(never)]
fn width_of(style: &str) -> usize {
    match style {
        "long" => 0,
        "short" => 1,
        _ => 2,
    }
}
/// A width that is not told is as the one before it.
#[inline(never)]
fn at_width(entry: &'static str, width: usize) -> &'static str {
    let given = entry.split(';').take(width + 1);
    given.filter(|w| !w.is_empty()).last().unwrap_or_default()
}

/// What one time is called, such as tomorrow.
pub fn said(data: &Locale, time: usize, style: &str, n: i64) -> Option<&'static str> {
    let line = part(data, "%relative").nth(time * 3 + width_of(style))?;
    line.split(';').next()?.split('|').find_map(|word| {
        let (number, word) = word.split_once('=')?;
        (number.parse() == Ok(n)).then_some(word)
    })
}
/// How a time from now is told; `#` is the number.
pub fn relative(
    data: &Locale,
    time: usize,
    style: &str,
    past: bool,
    category: &str,
) -> &'static str {
    let line = part(data, "%relative").nth(time * 3 + width_of(style));
    let forms = line.and_then(|l| l.split(';').nth(1 + usize::from(past)));
    form(forms.unwrap_or_default(), category)
}

#[inline(never)]
fn bare(text: &str) -> String {
    text.replacen('#', "", 1).trim().to_owned()
}

/// A number with a unit; `#` is the number. The units go by their place.
#[inline(never)]
pub fn unit(data: &Locale, unit: usize, style: &str, category: &str) -> &'static str {
    let entry = part(data, "%units").nth(unit).unwrap_or_default();
    form(at_width(entry, width_of(style)), category)
}
/// The same for one unit of another.
pub fn unit_per(data: &Locale, above: usize, below: usize, style: &str, category: &str) -> String {
    let mut lines = part(data, "%per");
    let head = lines.next().unwrap_or_default();
    let entry = lines.nth(below).unwrap_or_default();
    let own = if entry == "=" {
        "="
    } else {
        entry.split(';').nth(width_of(style)).unwrap_or_default()
    };
    let around = match (own, style) {
        ("=", "long") => {
            // The first form is that of one thing.
            let forms = at_width(part(data, "%units").nth(below).unwrap_or_default(), 0);
            let one = forms.split('|').next().unwrap_or_default();
            let one = if forms.contains('|') { &one[1..] } else { one };
            format!("{head}{}", bare(one))
        }
        ("=", _) => format!("@/{}", bare(unit(data, below, style, "other"))),
        _ => own.to_owned(),
    };
    around.replacen('@', unit(data, above, style, category), 1)
}
/// The same for the five pairs that have forms of their own.
pub fn speed(data: &Locale, place: usize, style: &str, category: &str) -> &'static str {
    let entry = part(data, "%speeds").nth(place).unwrap_or_default();
    form(at_width(entry, width_of(style)), category)
}

/// The names of an era, or those of the months of a calendar.
#[inline(never)]
pub fn date(data: &Locale, key: &str) -> Option<&'static str> {
    part(data, "%dates").find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name == key).then_some(value)
    })
}

#[cfg(test)]
mod tests {
    use super::super::data::LOCALES;
    use super::super::units::NAMES;
    use super::*;

    #[test]
    fn every_language_has_all_its_words() {
        for data in LOCALES {
            let language = data.language;
            assert_eq!(part(data, "%relative").count(), 24, "{language}");
            assert_eq!(part(data, "%units").count(), NAMES.len(), "{language}");
            assert_eq!(part(data, "%per").count(), NAMES.len() + 1, "{language}");
            assert_eq!(part(data, "%speeds").count(), 5, "{language}");
            for i in 0..NAMES.len() {
                for style in ["long", "short", "narrow"] {
                    assert!(!unit(data, i, style, "other").is_empty(), "{language} {i}");
                    let per = unit_per(data, 0, i, style, "other");
                    assert!(per.contains('#') && !per.contains('@'), "{language} {per}");
                }
            }
        }
        let polish = LOCALES.iter().find(|l| l.language == "pl");
        let polish = polish.expect("it is in the table");
        assert_eq!(said(polish, 3, "long", 1), Some("jutro"));
        assert_eq!(relative(polish, 0, "long", false, "many"), "za # sekund");
    }
}
