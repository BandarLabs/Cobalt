//! How the languages write numbers and dates.
//!
//! What a language needs stands in a file of its own in `words`, and
//! `words/README.md` says how those are written. The files are packed when the
//! program is built; one is unpacked when a page first asks for its language
//! and then kept. Which languages there are is known without unpacking any.

use super::tag::Tag;
use std::sync::{Mutex, OnceLock};

/// A language, or the way some regions write it.
pub struct Entry {
    pub name: &'static str,
    pub language: &'static str,
    /// Given where the language is written in more than one.
    pub script: &'static str,
    /// Every region this holds for; the first is where the numbers are from.
    pub regions: &'static str,
    /// The entry that says all that is left out here.
    pub parent: &'static str,
    pub packed: &'static [u8],
}

/// In the order of their names, so that a language stands before the ways its
/// regions write it.
pub static ENTRIES: &[Entry] = include!(concat!(env!("OUT_DIR"), "/words.rs"));

/// The entries used so far. There are few and each is kept for good, so that
/// every formatter can point into it.
static READY: Mutex<Vec<(&str, &Locale)>> = Mutex::new(Vec::new());

impl Entry {
    /// The words themselves, unpacked at the first call.
    #[inline(never)]
    pub fn locale(&self) -> &'static Locale {
        // A panic elsewhere cannot leave the list half changed.
        let mut ready = READY.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(found) = ready.iter().find(|w| w.0 == self.name) {
            return found.1;
        }
        let locale: &'static Locale = Box::leak(Box::new(Locale::read(self)));
        ready.push((self.name, locale));
        locale
    }
    #[inline(never)]
    fn text(&self) -> &'static str {
        let bytes = miniz_oxide::inflate::decompress_to_vec(self.packed).unwrap_or_default();
        String::from_utf8(bytes).unwrap_or_default().leak()
    }
}

#[inline(never)]
fn named(name: &str) -> Option<&'static Entry> {
    ENTRIES.iter().find(|e| e.name == name)
}

/// The language of all that has no words of its own.
#[inline(never)]
pub fn english() -> &'static Locale {
    static ENGLISH: OnceLock<&'static Locale> = OnceLock::new();
    ENGLISH.get_or_init(|| english_entry().locale())
}
#[inline(never)]
pub fn english_entry() -> &'static Entry {
    named("en").expect("there is a file for it")
}

macro_rules! locale {
    ($($(#[$doc:meta])* $name:ident $key:literal $usual:literal,)*) => {
        /// How one language writes, or one region of it.
        pub struct Locale {
            pub language: &'static str,
            pub script: &'static str,
            pub regions: &'static str,
            /// Its file, then those of the entries it goes back to.
            pub texts: Vec<&'static str>,
            $($(#[$doc])* pub $name: &'static str,)*
        }
        impl Locale {
            #[inline(never)]
            fn new(entry: &Entry) -> Locale {
                Locale {
                    language: entry.language,
                    script: entry.script,
                    regions: entry.regions,
                    texts: Vec::new(),
                    $($name: $usual,)*
                }
            }
            #[inline(never)]
            fn set(&mut self, key: &str, text: &'static str) {
                match key {
                    $($key => self.$name = text,)*
                    _ => debug_assert!(false, "{key} is not a field"),
                }
            }
        }
    };
}
locale! {
    decimal "decimal" ".",
    group "group" ",",
    minus "minus" "-",
    /// Digits before the first separator shows up, less three.
    least_group "least" "1",
    /// `yes` where groups after the first one of three are of two.
    pairs "pairs" "no",
    /// `#` stands for the number, `¤` for the currency and `-` for the sign.
    /// A pattern for negative numbers may follow after a `;`.
    percent "percent" "#%",
    currency "money" "¤#",
    accounts "accounts" "",
    /// The point and the mark between groups in amounts of money.
    money_decimal "money-decimal" "",
    money_group "money-group" "",
    /// Signs of currencies that are written differently here. After a `*` they
    /// are all the signs there are, and other currencies go by their codes.
    symbols "signs" "",
    /// Words for thousands and more.
    compact "compact" "",
    compact_long "compact-long" "",
    /// An amount of money with the currency by its name.
    named_money "named-money" "# ¤",
    nan "nan" "NaN",
    numbering "digits" "latn",
    calendar "calendar" "gregory",
    /// `yes` where clocks run to twelve by custom.
    twelve "twelve" "no",
    /// The time on a clock of 24. A second pattern after a `|` is for times
    /// without seconds; else they are cut out.
    time "time" "HH:mm:ss",
    time12 "time12" "h:mm:ss a",
    /// The same for `timeStyle`, where that differs.
    styled12 "styled12" "",
    /// An hour alone on both clocks.
    hour "hour" "HH",
    hour12 "hour12" "h a",
    am "am" "AM",
    pm "pm" "PM",
    /// Patterns parted by `|`: year, month and day in digits; year and month;
    /// month and day; the same three with a short month name; the same with a
    /// long one; then the full, medium and short styles, and the long one if
    /// it is not the pattern with a long name.
    dates "dates" "",
    /// The first three of these with a month and a day of two digits, where
    /// more changes than the digits.
    two_digits "two-digits" "",
    /// A year, a month in digits and a day, each alone.
    single "single" "y|L|d",
    /// Where the day of the week goes: patterns parted by `^`, of which the
    /// last that fits holds.
    weekday "weekday" "E, @",
    /// Between a date in digits and a time, one with a short month name and
    /// one with a long. After a `<` the time comes first, and what is behind a
    /// `#` goes to the end.
    join "join" ", ",
    join_name "join-name" "",
    join_long "join-long" "",
    months "months" "",
    short_months "short-months" "",
    /// Without a day beside them.
    alone "months-alone" "",
    short_alone "short-alone" "",
    /// Nothing where they are the first letters, as with the days.
    narrow_months "narrow-months" "",
    /// From Sunday.
    days "days" "",
    short_days "short-days" "",
    days_alone "days-alone" "",
    short_days_alone "short-days-alone" "",
    narrow_days "narrow-days" "",
}

/// Places in [`Locale::dates`].
pub mod pattern {
    pub const NUMERIC: usize = 0;
    pub const SHORT_NAME: usize = 3;
    pub const LONG_NAME: usize = 6;
    pub const FULL: usize = 9;
    pub const MEDIUM: usize = 10;
    pub const SHORT: usize = 11;
    pub const LONG: usize = 12;
}

impl Locale {
    #[inline(never)]
    fn read(entry: &Entry) -> Locale {
        let mut locale = Locale::new(entry);
        let (mut child, mut next) = (entry, Some(entry));
        // No entry goes back to itself; a test sees to that.
        while let Some(own) = next {
            let text = own.text();
            let other_script = child.script == "Latn" && own.script.is_empty();
            let text = if other_script {
                latin(text).leak()
            } else {
                text
            };
            locale.texts.push(text);
            (child, next) = (own, named(own.parent));
        }
        for text in locale.texts.clone().into_iter().rev() {
            for line in part(text, "%locale") {
                let (key, value) = line.split_once(' ').unwrap_or((line, ""));
                locale.set(key, value);
            }
        }
        locale.fill();
        locale
    }

    /// What is not told is as something else that is.
    fn fill(&mut self) {
        let follow = |own: &mut &'static str, other: &'static str| {
            if own.is_empty() {
                *own = other;
            }
        };
        follow(&mut self.accounts, self.currency);
        follow(&mut self.money_decimal, self.decimal);
        follow(&mut self.money_group, self.group);
        follow(&mut self.compact_long, self.compact);
        follow(&mut self.styled12, self.time12);
        follow(&mut self.join_name, self.join);
        follow(&mut self.join_long, self.join_name);
        follow(&mut self.alone, self.months);
        follow(&mut self.short_alone, self.short_months);
        follow(&mut self.days_alone, self.days);
        follow(&mut self.short_days_alone, self.short_days);
    }

    #[inline(never)]
    pub fn date(&self, which: usize) -> &'static str {
        let place = |i| self.dates.split('|').nth(i);
        place(which)
            .or(place(pattern::LONG_NAME))
            .unwrap_or("y-MM-dd")
    }
    #[inline(never)]
    pub fn is_english(&self) -> bool {
        self.language == "en"
    }
    /// Portugal and Brazil do not count alike.
    pub fn is_portugal(&self) -> bool {
        self.regions.starts_with("PT")
    }
}

/// Text in which `_` stands for a space, which would not be seen at the end of
/// a line.
#[inline(never)]
pub fn spaces(text: &str) -> String {
    text.replace('_', " ")
}

/// The lines that start the parts of a file. Other lines may start with a `%`
/// too: Turkish puts it in front.
const PARTS: [&str; 8] = [
    "%locale",
    "%lists",
    "%names",
    "%relative",
    "%units",
    "%per",
    "%speeds",
    "%dates",
];

/// The lines of one part of a file.
#[inline(never)]
pub fn part(text: &'static str, name: &'static str) -> impl Iterator<Item = &'static str> {
    let lines = text.lines().skip_while(move |line| *line != name);
    lines.skip(1).take_while(|line| !PARTS.contains(line))
}

/// Serbian in Latin letters: its two scripts go letter by letter.
#[inline(never)]
fn latin(text: &str) -> String {
    const FROM: &str = "абвгдђежзијклљмнњопрстћуфхцчџш";
    const TO: &str = "a,b,v,g,d,đ,e,ž,z,i,j,k,l,lj,m,n,nj,o,p,r,s,t,ć,u,f,h,c,č,dž,š";
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let small = c.to_lowercase().next().unwrap_or(c);
        let Some(place) = FROM.chars().position(|f| f == small) else {
            out.push(c);
            continue;
        };
        let mut letters = nth(TO, place).chars();
        if small != c {
            out.extend(letters.next().into_iter().flat_map(char::to_uppercase));
        }
        out.extend(letters);
    }
    out
}

/// Item `i` of a list parted by commas.
#[inline(never)]
pub fn nth(list: &'static str, i: usize) -> &'static str {
    list.split(',').nth(i).unwrap_or_default()
}

/// The entry for a tag with its extensions left aside, exactly as given: a
/// region that is not in the table is not found.
pub fn exact(tag: &Tag) -> Option<&'static Entry> {
    if !tag.variants.is_empty() {
        return None;
    }
    ENTRIES.iter().find(|l| {
        l.language == tag.language
            && (tag.script.is_empty() || l.script == tag.script)
            && (tag.region.is_empty() || l.regions.split(' ').any(|r| r == tag.region))
    })
}

/// The longest beginning of a tag that is in the table.
#[inline(never)]
pub fn best(tag: &Tag) -> Option<(&'static Entry, Tag)> {
    let mut short = Tag::of(&tag.language, &tag.script, &tag.region);
    short.variants.clone_from(&tag.variants);
    loop {
        if let Some(found) = exact(&short) {
            return Some((found, short));
        }
        if short.variants.pop().is_some() {
        } else if !short.region.is_empty() {
            short.region.clear();
        } else if !short.script.is_empty() {
            short.script.clear();
        } else {
            return None;
        }
    }
}

/// The numbering systems whose digits are ten characters in a row, by the
/// first of them. Sorted.
pub const DIGITS: &[(&str, u32)] = &[
    ("adlm", 0x1E950),
    ("ahom", 0x11730),
    ("arab", 0x660),
    ("arabext", 0x6F0),
    ("bali", 0x1B50),
    ("beng", 0x9E6),
    ("bhks", 0x11C50),
    ("brah", 0x11066),
    ("cakm", 0x11136),
    ("cham", 0xAA50),
    ("deva", 0x966),
    ("diak", 0x11950),
    ("fullwide", 0xFF10),
    ("gara", 0x10D40),
    ("gong", 0x11DA0),
    ("gonm", 0x11D50),
    ("gujr", 0xAE6),
    ("gukh", 0x16130),
    ("guru", 0xA66),
    ("hanidec", 0),
    ("hmng", 0x16B50),
    ("hmnp", 0x1E140),
    ("java", 0xA9D0),
    ("kali", 0xA900),
    ("kawi", 0x11F50),
    ("khmr", 0x17E0),
    ("knda", 0xCE6),
    ("krai", 0x16D70),
    ("lana", 0x1A80),
    ("lanatham", 0x1A90),
    ("laoo", 0xED0),
    ("latn", 0x30),
    ("lepc", 0x1C40),
    ("limb", 0x1946),
    ("mathbold", 0x1D7CE),
    ("mathdbl", 0x1D7D8),
    ("mathmono", 0x1D7F6),
    ("mathsanb", 0x1D7EC),
    ("mathsans", 0x1D7E2),
    ("mlym", 0xD66),
    ("modi", 0x11650),
    ("mong", 0x1810),
    ("mroo", 0x16A60),
    ("mtei", 0xABF0),
    ("mymr", 0x1040),
    ("mymrepka", 0x116DA),
    ("mymrpao", 0x116D0),
    ("mymrshan", 0x1090),
    ("mymrtlng", 0xA9F0),
    ("nagm", 0x1E4F0),
    ("newa", 0x11450),
    ("nkoo", 0x7C0),
    ("olck", 0x1C50),
    ("onao", 0x1E5F1),
    ("orya", 0xB66),
    ("osma", 0x104A0),
    ("outlined", 0x1CCF0),
    ("rohg", 0x10D30),
    ("saur", 0xA8D0),
    ("segment", 0x1FBF0),
    ("shrd", 0x111D0),
    ("sind", 0x112F0),
    ("sinh", 0xDE6),
    ("sora", 0x110F0),
    ("sund", 0x1BB0),
    ("sunu", 0x11BF0),
    ("takr", 0x116C0),
    ("talu", 0x19D0),
    ("tamldec", 0xBE6),
    ("telu", 0xC66),
    ("thai", 0xE50),
    ("tibt", 0xF20),
    ("tirh", 0x114D0),
    ("tnsa", 0x16AC0),
    ("tols", 0x11DE0),
    ("vaii", 0xA620),
    ("wara", 0x118E0),
    ("wcho", 0x1E2F0),
];

pub fn numbering(name: &str) -> Option<&'static str> {
    let i = DIGITS.binary_search_by(|(n, _)| (*n).cmp(name)).ok()?;
    Some(DIGITS[i].0)
}

/// Text with its digits written in another system.
#[inline(never)]
pub fn with_digits(text: String, numbering: &str) -> String {
    if numbering == "latn" {
        return text;
    }
    let zero = DIGITS
        .iter()
        .find(|(n, _)| *n == numbering)
        .map_or(0x30, |d| d.1);
    text.chars()
        .map(|c| match c.to_digit(10) {
            Some(d) if zero == 0 => "〇一二三四五六七八九".chars().nth(d as usize).unwrap_or(c),
            Some(d) => char::from_u32(zero + d).unwrap_or(c),
            None => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_all_its_names_and_patterns() {
        assert!(DIGITS.is_sorted());
        for entry in ENTRIES {
            let what = entry.name;
            assert!(
                entry.parent.is_empty() || named(entry.parent).is_some(),
                "{what}"
            );
            assert!(entry.parent != what, "{what}");
            let l = entry.locale();
            assert!(l.texts.len() < 5, "{what}");
            assert!((12..=13).contains(&l.dates.split('|').count()), "{what}");
            assert_eq!(l.single.split('|').count(), 3, "{what}");
            for months in [l.months, l.short_months, l.alone, l.short_alone] {
                assert_eq!(months.split(',').count(), 12, "{what}: {months}");
            }
            for days in [l.days, l.short_days, l.days_alone, l.short_days_alone] {
                assert_eq!(days.split(',').count(), 7, "{what}");
            }
            for (letters, count) in [(l.narrow_months, 12), (l.narrow_days, 7)] {
                assert!(
                    letters.is_empty() || letters.split(',').count() == count,
                    "{what}"
                );
            }
            for word in l.compact.split(' ').chain(l.compact_long.split(' ')) {
                let (zeros, word) = word.split_once('=').expect("a number and a word");
                let zeros = zeros.split(':');
                assert!(zeros.into_iter().all(|z| z.parse::<u8>().is_ok()), "{what}");
                assert!(!word.is_empty(), "{what}");
            }
        }
    }

    #[test]
    fn serbian_goes_from_one_script_to_the_other() {
        assert_eq!(latin("Љубав, џеп # њ/h"), "Ljubav, džep # nj/h");
    }

    #[test]
    fn a_tag_is_shortened_until_it_is_known() {
        let found = |text: &str| {
            let tag = Tag::parse(text).expect("the tag is valid");
            best(&tag).map(|(e, t)| (e.regions.split(' ').next().unwrap_or(""), t.base()))
        };
        assert_eq!(found("de-DE-1996"), Some(("DE", "de-DE".into())));
        assert_eq!(found("de-US"), Some(("DE", "de".into())));
        assert_eq!(found("zh-TW"), Some(("TW", "zh-TW".into())));
        assert_eq!(found("zh-Hant"), Some(("TW", "zh-Hant".into())));
        assert_eq!(found("en-Latn-GB"), Some(("US", "en".into())));
        assert_eq!(found("tlh"), None);
    }
}
