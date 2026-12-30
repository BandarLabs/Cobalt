//! The words of each language for lengths of time, units, lists and the dates
//! of other calendars, from the files in `words`.

use super::data::{part, spaces, Locale};
use super::plural::CATEGORIES;

/// A line of one part. What a file leaves out or empty is as in the one it
/// goes back to.
#[inline(never)]
fn line(data: &Locale, name: &'static str, place: usize) -> &'static str {
    let mut lines = data.texts.iter().map(|text| part(text, name).nth(place));
    lines
        .find_map(|l| l.filter(|l| !l.is_empty()))
        .unwrap_or("")
}

/// The form for a plural category.
#[inline(never)]
pub fn form(forms: &'static str, category: &str) -> &'static str {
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
    let line = line(data, "%relative", time * 3 + width_of(style));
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
    let line = line(data, "%relative", time * 3 + width_of(style));
    let forms = line.split(';').nth(1 + usize::from(past));
    form(forms.unwrap_or_default(), category)
}

#[inline(never)]
fn bare(text: &str) -> String {
    text.replacen('#', "", 1).trim().to_owned()
}

/// A number with a unit; `#` is the number. The units go by their place.
#[inline(never)]
pub fn unit(data: &Locale, unit: usize, style: &str, category: &str) -> &'static str {
    form(
        at_width(line(data, "%units", unit), width_of(style)),
        category,
    )
}
/// The same for one unit of another.
pub fn unit_per(data: &Locale, above: usize, below: usize, style: &str, category: &str) -> String {
    let head = line(data, "%per", 0);
    let entry = line(data, "%per", below + 1);
    let own = if entry == "=" {
        "="
    } else {
        entry.split(';').nth(width_of(style)).unwrap_or_default()
    };
    let around = match (own, style) {
        ("=", "long") => {
            // The first form is that of one thing.
            let forms = at_width(line(data, "%units", below), 0);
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
    form(
        at_width(line(data, "%speeds", place), width_of(style)),
        category,
    )
}

/// What stands between two items, before the last of more, and between all the
/// others. A kind of list that is not told is as the one before it.
#[inline(never)]
pub fn list(data: &Locale, kind: usize, style: &str) -> [String; 3] {
    let last = kind * 3 + width_of(style);
    let mut lines = (0..=last).rev().map(|i| line(data, "%lists", i));
    let own = lines.find(|l| *l != "=").unwrap_or_default();
    let mut marks = own.split(';').map(spaces);
    [(); 3].map(|()| marks.next().unwrap_or_default())
}

/// What the files give names to, in this order. A name for each thing in the
/// world would take more room than all the rest.
const NAMED: [&str; 3] = [
    "\
    AE AR AT AU BA BD BE BG BR CA CH CL CN CO CY CZ DE DK DZ EE EG ES ET FI FR GB GR HK HR \
    HU ID IE IL IN IQ IR IS IT JP KE KR LK LT LU LV MA MX MY NG NL NO NP NZ PE PH PK PL PT \
    RO RS RU SA SE SG SI SK TH TN TR TW TZ UA US VE VN ZA",
    "\
    af am ar bg bn ca cs da de el en en-GB en-US es et fa fi fil fr gu he hi hr hu id it ja \
    kn ko lt lv ml mr ms nb nl pa pl pt pt-BR pt-PT ro ru sk sl sr sv sw ta te th tr uk ur \
    vi zh zh-Hans zh-Hant",
    "\
    AUD BRL CAD CHF CNY EUR GBP INR JPY KRW RUB SEK TRY USD",
];
/// Places in [`NAMED`].
pub const REGION: usize = 0;
pub const LANGUAGE: usize = 1;
pub const CURRENCY: usize = 2;

/// The name a language has for a region, a language or a currency. That of a
/// currency may have forms for a count, or the bare name in front of a `=` and
/// then its forms.
#[inline(never)]
pub fn name(data: &Locale, kind: usize, code: &str) -> Option<&'static str> {
    let place = NAMED[kind].split(' ').position(|c| c == code)?;
    data.texts.iter().find_map(|text| {
        let own = part(text, "%names").nth(kind)?.split(';').nth(place)?;
        (!own.is_empty()).then_some(own)
    })
}

/// The names of an era, or those of the months of a calendar.
#[inline(never)]
pub fn date(data: &Locale, key: &str) -> Option<&'static str> {
    let texts = data.texts.iter();
    texts
        .flat_map(|text| part(text, "%dates"))
        .find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name == key).then_some(value)
        })
}

#[cfg(test)]
mod tests {
    use super::super::data::ENTRIES;
    use super::super::units::NAMES;
    use super::*;

    #[test]
    fn every_language_has_all_its_words() {
        for entry in ENTRIES {
            let (data, name) = (entry.locale(), entry.name);
            for (what, count) in [
                ("%relative", 24),
                ("%units", NAMES.len()),
                ("%per", NAMES.len() + 1),
                ("%speeds", 5),
                ("%lists", 9),
            ] {
                for i in 0..count {
                    assert!(!line(data, what, i).is_empty(), "{name} {what} {i}");
                }
                for text in &data.texts {
                    let told = part(text, what).count();
                    assert!(told == 0 || told == count, "{name} {what} {told}");
                }
            }
            for i in 0..NAMES.len() {
                for style in ["long", "short", "narrow"] {
                    assert!(!unit(data, i, style, "other").is_empty(), "{name} {i}");
                    let per = unit_per(data, 0, i, style, "other");
                    assert!(per.contains('#') && !per.contains('@'), "{name} {per}");
                }
            }
        }
        let polish = ENTRIES.iter().find(|e| e.language == "pl");
        let polish = polish.expect("it is in the table").locale();
        assert_eq!(said(polish, 3, "long", 1), Some("jutro"));
        assert_eq!(relative(polish, 0, "long", false, "many"), "za # sekund");
    }
}
