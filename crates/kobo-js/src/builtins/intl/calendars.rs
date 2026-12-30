//! Dates of other calendars as the languages write them.
//!
//! A language's own pattern is kept wherever it can be; what changes is the
//! year, which gets the name of its era, and the names of the months.

use super::data::{pattern as place, Locale};
use super::pattern::{read, Item};
use super::words;
use crate::builtins::temporal::{Cal, Day};
use crate::date::Fields;

/// Every calendar, in the order of their names.
pub const CALENDARS: [&str; 16] = [
    "buddhist",
    "chinese",
    "coptic",
    "dangi",
    "ethioaa",
    "ethiopic",
    "gregory",
    "hebrew",
    "indian",
    "islamic-civil",
    "islamic-tbla",
    "islamic-umalqura",
    "iso8601",
    "japanese",
    "persian",
    "roc",
];

/// Patterns in the order of [`Locale::dates`], for the calendar of the
/// standard and for those a language never writes in digits.
const ISO: &str =
    "y-MM-dd|y-MM|MM-dd|y MMM d|y MMM|MMM d|y MMMM d|y MMMM|MMMM d|y MMMM d, EEEE|y MMM d|y-MM-dd";
const SPELT: &str = "d MMMM y|MMMM y|d MMMM|d MMMM y|MMMM y|d MMMM|d MMMM y|MMMM y|d MMMM\
                     |EEEE, d MMMM y|d MMMM y|d MMMM y";

/// A day as a calendar shows it.
pub struct Shown {
    pub year: i64,
    pub era: &'static str,
    /// The month as a number, and whether it is a leap month that shares the
    /// number of the one before.
    pub month: i64,
    pub leap: bool,
    /// The place of its name among those of the calendar.
    pub name: usize,
    pub day: i64,
}

#[inline(never)]
fn is_chinese(cal: Cal) -> bool {
    matches!(cal, Cal::Chinese | Cal::Dangi)
}
#[inline(never)]
fn is_islamic(cal: Cal) -> bool {
    matches!(cal, Cal::Civil | Cal::Tbla | Cal::Umalqura)
}
/// Whether the months are January to December.
pub fn is_common(cal: Cal) -> bool {
    matches!(
        cal,
        Cal::Gregory | Cal::Iso | Cal::Buddhist | Cal::Roc | Cal::Japanese
    )
}

pub fn shown(cal: Cal, f: &Fields) -> Shown {
    if matches!(cal, Cal::Gregory | Cal::Iso) {
        let year = i64::from(f.year);
        let before = cal == Cal::Gregory && year < 1;
        return Shown {
            // There is no year nought between the eras.
            year: if before { 1 - year } else { year },
            era: if before { "bce" } else { "ce" },
            month: i64::from(f.month) + 1,
            leap: false,
            name: f.month as usize,
            day: f.date.into(),
        };
    }
    let day = Day::new(f.year.into(), i64::from(f.month) + 1, f.date.into());
    let date = cal.split(&day);
    let (era, year) = cal.era(&day, date.year).unwrap_or(("", date.year));
    let era = match (era, cal) {
        ("am", Cal::Coptic) => "cop",
        ("am", Cal::Hebrew) => "heb",
        _ => era,
    };
    let code = cal.code(date.year, date.month);
    let (month, name) = match (cal, code) {
        // Adar counts as the seventh in all years, so that no number stands
        // for two months.
        (Cal::Hebrew, (m, leap)) => {
            let month = m + i64::from(leap || m > 5);
            let second = m == 6 && cal.months(date.year) == 13;
            (month, if second { 13 } else { month - 1 })
        }
        (_, (m, _)) => (m, m - 1),
    };
    Shown {
        year,
        era,
        month,
        leap: code.1 && is_chinese(cal),
        name: name as usize,
        day: date.day,
    }
}

// ---- Patterns ----

/// The language's pattern at a place, for a calendar. An era is asked for by
/// the length its field has.
pub fn pattern(data: &'static Locale, cal: Cal, which: usize, era: Option<usize>) -> Vec<Item> {
    let spelt = match cal {
        Cal::Hebrew => matches!(data.language, "en" | "he"),
        _ => is_islamic(cal) && data.language == "ar",
    };
    // Neither of these has a pattern of its own for the long style.
    let at = |list: &'static str| {
        let which = if which == place::LONG {
            place::LONG_NAME
        } else {
            which
        };
        list.split('|').nth(which).unwrap_or_default()
    };
    let text = if cal == Cal::Iso {
        at(ISO)
    } else if spelt && data.language == "en" {
        at(SPELT)
    } else if spelt {
        data.date(match which {
            place::NUMERIC..place::SHORT_NAME => which + place::LONG_NAME,
            place::MEDIUM | place::SHORT => place::LONG_NAME,
            _ => which,
        })
    } else {
        data.date(which)
    };
    let mut items = read(text);
    let mut named = matches!(which, place::SHORT_NAME..=place::FULL);
    named |= items
        .iter()
        .any(|i| matches!(i, Item::Field('M' | 'L', 3..)));
    if cal != Cal::Buddhist {
        // The long style of Thai names the era of its own calendar.
        for item in &mut items {
            if let Item::Text(t) = item {
                *t = t.replace("พุทธศักราช ", "");
            }
        }
    }
    with_era(data, cal, items, named, era)
}

/// Puts the era beside the year, or for the Chinese calendars the name the
/// year has in the cycle of sixty.
#[inline(never)]
pub fn with_era(
    data: &'static Locale,
    cal: Cal,
    items: Vec<Item>,
    named: bool,
    era: Option<usize>,
) -> Vec<Item> {
    if is_chinese(cal) {
        return chinese(data, items, named);
    }
    let own = cal.id() == data.calendar && !is_islamic(cal);
    let silent = own
        || matches!(cal, Cal::Gregory | Cal::Iso)
        // Nobody takes a year in the six thousandth for one of the common era.
        || cal == Cal::Hebrew
            && matches!(data.language, "en" | "he" | "de" | "fr" | "es" | "ar");
    let mut items = items;
    for item in &mut items {
        if let Item::Field('y', n) = item {
            // Two digits are for years everybody knows the century of.
            if !own && !matches!(cal, Cal::Gregory | Cal::Iso) {
                *n = 1;
            }
        }
    }
    let has_year = items.iter().any(|i| matches!(i, Item::Field('y', _)));
    if !has_year || silent && era.is_none() {
        return items;
    }
    // The first letter stands for a Japanese era beside digits.
    let narrow = cal == Cal::Japanese && !named && data.language != "zh";
    let g = Item::Field('G', era.unwrap_or(if narrow { 5 } else { 3 }));
    let space = || Item::Text(" ".into());
    let tight = matches!(data.language, "ja" | "zh");
    let before = tight
        || matches!(data.language, "ko" | "hu")
        || data.language == "th" && named
        || cal == Cal::Japanese && matches!(data.language, "en" | "de" | "fr" | "es");
    let mut out = Vec::with_capacity(items.len() + 2);
    if data.language == "tr" {
        out.extend([g.clone(), space()]);
    }
    for item in items {
        if let Item::Field('y', n) = item {
            if before {
                out.push(g.clone());
                if !tight && !narrow {
                    out.push(space());
                }
            }
            out.push(Item::Field('y', n));
            continue;
        }
        out.push(item);
    }
    if !before && data.language != "tr" {
        out.extend([space(), g]);
    }
    out
}

fn chinese(data: &'static Locale, items: Vec<Item>, named: bool) -> Vec<Item> {
    let language = data.language;
    let east = matches!(language, "zh" | "ja" | "ko");
    // Digits of a year say little in China; the month is named all the same.
    let named = named || language == "zh" && items.contains(&Item::Text("年".into()));
    let mut out: Vec<Item> = Vec::with_capacity(items.len() + 3);
    let mut drop = "";
    for item in items {
        match item {
            Item::Field('y', _) if !named => out.push(Item::Field('r', 1)),
            Item::Field('y', _) if language == "zh" => {
                out.extend([Item::Field('r', 1), Item::Field('U', 1)]);
            }
            Item::Field('y', _) if east => out.push(Item::Field('U', 1)),
            Item::Field('y', _) => out.extend([
                Item::Field('r', 1),
                Item::Text("(".into()),
                Item::Field('U', 1),
                Item::Text(")".into()),
            ]),
            Item::Field('M' | 'L', 1 | 2) if named && east => {
                out.push(Item::Field('M', 4));
                drop = if language == "ko" { "월" } else { "月" };
            }
            Item::Field('d', _) if named && language == "zh" => {
                out.push(Item::Field('D', 1));
                drop = "日";
            }
            Item::Text(text) => {
                let rest = text.strip_prefix(drop).unwrap_or(&text);
                super::pattern::push_text(&mut out, rest);
                drop = "";
            }
            other => out.push(other),
        }
    }
    out
}

// ---- Names ----

/// What the language has under a word of the table, or else English.
#[inline(never)]
fn named(data: &'static Locale, key: &str) -> &'static str {
    let english = || words::date(super::data::english(), key);
    words::date(data, key).or_else(english).unwrap_or_default()
}

/// The name of an era: 3 letters of a pattern are short, 4 long, 5 narrow.
#[inline(never)]
pub fn era(data: &'static Locale, key: &str, n: usize) -> &'static str {
    let mut forms = named(data, key).split('/');
    let long = forms.next().unwrap_or_default();
    match n {
        4 => long,
        5 => forms.nth(1).unwrap_or(long),
        _ => forms.next().unwrap_or(long),
    }
}

/// The number of a month, with a mark if it is a leap month.
#[inline(never)]
pub fn month_number(data: &'static Locale, s: &Shown, digits: String) -> String {
    if !s.leap {
        return digits;
    }
    match leap_mark(data) {
        "" => format!("{digits}bis"),
        mark => format!("{mark}{digits}"),
    }
}
fn leap_mark(data: &'static Locale) -> &'static str {
    match (data.language, data.script) {
        ("zh", "Hant") | ("ja", _) => "閏",
        ("zh", _) => "闰",
        ("ko", _) => "윤",
        _ => "",
    }
}

pub fn month_name(data: &'static Locale, cal: Cal, s: &Shown, short: bool) -> String {
    let nth = |list: &'static str| list.split(',').nth(s.name).unwrap_or_default().to_owned();
    if !is_chinese(cal) {
        let key = match cal {
            Cal::Hebrew => "hebrew",
            Cal::Persian => "persian",
            Cal::Indian => "indian",
            Cal::Coptic => "coptic",
            Cal::Ethiopic | Cal::Ethioaa => "ethiopic",
            _ => "islamic",
        };
        if matches!(data.language, "ja" | "zh") {
            return format!("{}月", s.month);
        }
        // Only the longest names have a short form.
        let own = words::date(data, &format!("{key}.short")).filter(|_| short);
        return nth(own.unwrap_or_else(|| named(data, key)));
    }
    let name = match (data.language, data.script) {
        ("ja", _) => nth("正月,二月,三月,四月,五月,六月,七月,八月,九月,十月,十一月,十二月"),
        ("zh", "Hant") => nth("正月,二月,三月,四月,五月,六月,七月,八月,九月,十月,冬月,臘月"),
        ("zh", _) => nth("正月,二月,三月,四月,五月,六月,七月,八月,九月,十月,冬月,腊月"),
        ("ko", _) => format!("{}월", s.month),
        ("en", _) if short => format!("Mo{}", s.month),
        ("en", _) => {
            nth("First,Second,Third,Fourth,Fifth,Sixth,Seventh,Eighth,Ninth,Tenth,Eleventh,Twelfth")
                + " Month"
        }
        _ => format!("M{:02}", s.month),
    };
    month_number(data, s, name)
}

/// A day of the month as Chinese counts them.
pub fn chinese_day(day: i64) -> String {
    let digits: Vec<char> = "十一二三四五六七八九".chars().collect();
    let last = digits[(day % 10) as usize];
    match day {
        1..=10 => format!("初{last}"),
        11..=19 => format!("十{last}"),
        20 => "二十".to_owned(),
        30 => "三十".to_owned(),
        _ => format!("廿{last}"),
    }
}

/// The name of a year in the cycle of sixty.
pub fn year_name(data: &'static Locale, year: i64) -> String {
    let (stems, branches, between) = match data.language {
        "zh" | "ja" => (
            "甲,乙,丙,丁,戊,己,庚,辛,壬,癸",
            "子,丑,寅,卯,辰,巳,午,未,申,酉,戌,亥",
            "",
        ),
        "ko" => (
            "갑,을,병,정,무,기,경,신,임,계",
            "자,축,인,묘,진,사,오,미,신,유,술,해",
            "",
        ),
        _ => (
            "jia,yi,bing,ding,wu,ji,geng,xin,ren,gui",
            "zi,chou,yin,mao,chen,si,wu,wei,shen,you,xu,hai",
            "-",
        ),
    };
    let pick = |list: &'static str, n: i64| {
        let at = (year - 4).rem_euclid(n) as usize;
        list.split(',').nth(at).unwrap_or_default()
    };
    format!("{}{between}{}", pick(stems, 10), pick(branches, 12))
}
