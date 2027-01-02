//! `Intl.DateTimeFormat`, and the same for the methods of dates.
//!
//! A formatter is a pattern put together from what the caller asked for and
//! the order its language uses. Formatting only fills the pattern in.

use super::data::{self, nth, pattern as place, Locale};
use super::pattern::{append, push_text, read, Item};
use super::{
    alloc, bound, calendars, coerce_options, construct_old, held, instance, join, known_numbering,
    pieces_to_array, ranged, read_locales, resolve, tag, unwrap_old, zones, Key, Pieces, Range,
    Report,
};
use crate::builtins::temporal::{self, Cal, Class, Thing};
use crate::data::Kind;
use crate::date::{self, fields, Fields, Zone};
use crate::value::{Res, Value};
use crate::vm::{Call, Vm};
use calendars::Shown;
use std::borrow::Cow;
use std::rc::Rc;

/// Which parts of a date a caller needs, and which it gets without asking.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Parts {
    All,
    Date,
    Time,
}

const TEXT: [&str; 3] = ["narrow", "short", "long"];
const DIGITS: [&str; 2] = ["2-digit", "numeric"];
const MONTHS: [&str; 5] = ["2-digit", "numeric", "narrow", "short", "long"];
const ZONE_NAMES: [&str; 6] = [
    "short",
    "long",
    "shortOffset",
    "longOffset",
    "shortGeneric",
    "longGeneric",
];
const STYLES: [&str; 4] = ["full", "long", "medium", "short"];

/// What the caller asked for, by the names of the options.
#[derive(Clone, Default)]
struct Asked {
    weekday: Option<&'static str>,
    era: Option<&'static str>,
    year: Option<&'static str>,
    month: Option<&'static str>,
    day: Option<&'static str>,
    day_period: Option<&'static str>,
    hour: Option<&'static str>,
    minute: Option<&'static str>,
    second: Option<&'static str>,
    fraction: usize,
    zone_name: Option<&'static str>,
}

pub(crate) struct DateFormat {
    locale: String,
    data: &'static Locale,
    calendar: Cal,
    numbering: String,
    zone: Rc<Zone>,
    zone_id: String,
    /// `h11`, `h12`, `h23` or `h24`.
    cycle: &'static str,
    /// Without what is shown when nothing was asked for.
    asked: Asked,
    date_style: Option<&'static str>,
    time_style: Option<&'static str>,
    items: Vec<Item>,
}

// ---- Time zones ----

/// The zone's name in its proper case and the rule it goes by now.
fn known_zone(name: &str) -> Option<(String, &'static str)> {
    zones::RULES.iter().find_map(|(rule, names)| {
        let mut before = "";
        names.split(' ').filter(|w| !w.is_empty()).find_map(|word| {
            if let Some(region) = word.strip_suffix('/') {
                before = if region.is_empty() { "" } else { word };
                return None;
            }
            let word = word.trim_end_matches('*');
            let (head, tail) = name.split_at_checked(before.len())?;
            (head.eq_ignore_ascii_case(before) && tail.eq_ignore_ascii_case(word))
                .then(|| (format!("{before}{word}"), *rule))
        })
    })
}

/// Older host databases can keep a separate history for a name that
/// is now a link. Use the same transitions for both spellings.
fn primary(name: &str) -> &str {
    for group in zones::LINKS.split('|') {
        let mut names = group.split(' ');
        if let Some(first) = names.next() {
            if names.any(|n| n == name) {
                return first;
            }
        }
    }
    name
}

/// Whether two names stand for one zone.
pub(crate) fn same_place(a: &str, b: &str) -> bool {
    a == b || primary(a) == primary(b)
}

/// Every zone under its first name.
pub fn zone_names() -> Vec<String> {
    let mut out = Vec::with_capacity(450);
    for (_, names) in zones::RULES {
        let mut before = "";
        for word in names.split(' ') {
            if let Some(region) = word.strip_suffix('/') {
                before = if region.is_empty() { "" } else { word };
            } else if !word.ends_with('*') {
                out.push(format!("{before}{word}"));
            }
        }
    }
    tag::sort(&mut out);
    out
}

/// `+05:30` and its shorter spellings, as minutes.
fn offset_zone(text: &str) -> Option<i32> {
    let sign = match text.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let rest = &text[1..];
    let digits = match rest.len() {
        5 if rest.as_bytes()[2] == b':' => rest.replacen(':', "", 1),
        2 | 4 => rest.to_owned(),
        _ => return None,
    };
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hours: i32 = digits[..2].parse().ok()?;
    let minutes: i32 = digits
        .get(2..)
        .filter(|s| !s.is_empty())
        .map_or(Some(0), |s| s.parse().ok())?;
    (hours < 24 && minutes < 60).then_some(sign * (hours * 60 + minutes))
}
#[inline(never)]
fn offset_text(minutes: i32) -> String {
    let sign = if minutes < 0 { '-' } else { '+' };
    let n = minutes.unsigned_abs();
    format!("{sign}{:02}:{:02}", n / 60, n % 60)
}

#[inline(never)]
pub(crate) fn find_zone(vm: &mut Vm, name: &str) -> Res<(Rc<Zone>, String)> {
    if let Some(minutes) = offset_zone(name) {
        let id = offset_text(minutes);
        return Ok((Rc::new(Zone::fixed("", minutes * 60, "")), id));
    }
    let Some((id, rule)) = known_zone(name) else {
        return Err(vm.range_error(&format!("Invalid time zone specified: {name}")));
    };
    if let Some(zone) = vm.zones.iter().find(|z| z.id() == id) {
        return Ok((zone.clone(), id));
    }
    // Preserve the requested identifier for Temporal and Intl, even
    // when the transitions come from the primary name.
    let first = primary(&id);
    let read = |name| (vm.zone_data)(name).and_then(|bytes| Zone::parse_tzif(&bytes));
    let zone = read(first)
        .or_else(|| if first == id { None } else { read(&id) })
        .or_else(|| Zone::parse_posix(rule))
        .unwrap_or_else(Zone::utc)
        .with_id(&id);
    let zone = Rc::new(zone);
    // A page that shows many times shows them in one or two zones.
    if vm.zones.len() == 4 {
        vm.zones.remove(0);
    }
    vm.zones.push(zone.clone());
    Ok((zone, id))
}

/// The host's own zone and what to call it.
#[inline(never)]
pub(crate) fn own_zone(vm: &Vm) -> (Rc<Zone>, String) {
    let zone = vm.zone.clone();
    let id = if !zone.id().is_empty() {
        zone.id().to_owned()
    } else {
        offset_text((zone.offset_utc((vm.clock)()) / 60_000.0) as i32)
    };
    (zone, id)
}

// ---- Reading the options ----

impl DateFormat {
    /// `CreateDateTimeFormat`
    #[inline(never)]
    fn read(
        vm: &mut Vm,
        locales: Value,
        options: Value,
        required: Parts,
        defaults: Parts,
        given: Option<(Rc<Zone>, String)>,
    ) -> Res<DateFormat> {
        let requested = read_locales(vm, locales)?;
        let options = coerce_options(vm, options)?;
        options.matcher(vm)?;
        let calendar = options.keyword(vm, "calendar")?;
        let numbering = options.keyword(vm, "numberingSystem")?;
        let h12 = options.switch(vm, "hour12")?;
        let cycles = ["h11", "h12", "h23", "h24"];
        let cycle = options.one_of(vm, "hourCycle", &cycles)?;
        let cycle = if h12.is_some() { None } else { cycle };
        let known_calendar =
            |_: &'static Locale, v: &str| Cal::find(v).map(|cal| cal.id().to_owned());
        let known_cycle = |_: &'static Locale, v: &str| cycles.contains(&v).then(|| v.to_owned());
        let keys = [
            Key {
                name: "ca",
                option: calendar.as_deref(),
                known: &known_calendar,
            },
            Key {
                name: "hc",
                option: cycle,
                known: &known_cycle,
            },
            Key {
                name: "nu",
                option: numbering.as_deref(),
                known: &known_numbering,
            },
        ];
        let mut found = resolve(vm, &requested, &keys);
        let numbering = found.values.pop().unwrap_or_default();
        let asked_cycle = found.values.pop().unwrap_or_default();
        let calendar = found.values.pop().unwrap_or_default();
        let data = found.data;
        let own = |given: String, own: &str| {
            if given.is_empty() {
                own.to_owned()
            } else {
                given
            }
        };
        if h12.is_some() && !asked_cycle.is_empty() {
            // The option speaks last, so the tag must not claim otherwise.
            let mut tag = super::tag::Tag::parse(&found.locale).unwrap_or_else(super::english);
            tag.keywords.retain(|(k, _)| k != "hc");
            found.locale = tag.to_string();
        }

        let zone = options.get(vm, "timeZone")?;
        let zoned = given.is_some();
        let (zone, zone_id) = if let Some(given) = given {
            if !zone.is_undefined() {
                return Err(vm.type_error("The object has a time zone of its own"));
            }
            given
        } else if zone.is_undefined() {
            own_zone(vm)
        } else {
            let name = vm.to_text(zone)?;
            find_zone(vm, &name)?
        };

        let asked = Asked {
            weekday: options.one_of(vm, "weekday", &TEXT)?,
            era: options.one_of(vm, "era", &TEXT)?,
            year: options.one_of(vm, "year", &DIGITS)?,
            month: options.one_of(vm, "month", &MONTHS)?,
            day: options.one_of(vm, "day", &DIGITS)?,
            day_period: options.one_of(vm, "dayPeriod", &TEXT)?,
            hour: options.one_of(vm, "hour", &DIGITS)?,
            minute: options.one_of(vm, "minute", &DIGITS)?,
            second: options.one_of(vm, "second", &DIGITS)?,
            fraction: options
                .number(vm, "fractionalSecondDigits", 1, 3)?
                .unwrap_or(0),
            zone_name: options.one_of(vm, "timeZoneName", &ZONE_NAMES)?,
        };
        options.one_of(vm, "formatMatcher", &["basic", "best fit"])?;
        let date_style = options.one_of(vm, "dateStyle", &STYLES)?;
        let time_style = options.one_of(vm, "timeStyle", &STYLES)?;

        let has_date = asked.has_date();
        let has_time = asked.has_time();
        let styled = date_style.is_some() || time_style.is_some();
        if styled {
            if has_date || has_time || asked.era.is_some() || asked.zone_name.is_some() {
                return Err(vm.type_error(
                    "dateStyle and timeStyle cannot be used together with single parts of a date",
                ));
            }
            let wrong = match required {
                Parts::Date => time_style.is_some(),
                Parts::Time => date_style.is_some(),
                Parts::All => false,
            };
            if wrong {
                return Err(vm.type_error("This method cannot show the style asked for"));
            }
        }
        let own_cycle = if data.twelve == "yes" { "h12" } else { "h23" };
        let cycle = match h12 {
            Some(true) if data.language == "ja" => "h11",
            Some(true) => "h12",
            Some(false) => "h23",
            None => cycles
                .into_iter()
                .find(|c| *c == asked_cycle)
                .unwrap_or(own_cycle),
        };
        let mut format = DateFormat {
            locale: found.locale,
            data,
            calendar: Cal::find(&own(calendar, data.calendar)).unwrap_or(Cal::Gregory),
            numbering: own(numbering, data.numbering),
            zone,
            zone_id,
            cycle,
            asked,
            date_style,
            time_style,
            items: Vec::new(),
        };
        format.items = if styled {
            format.styled()
        } else {
            let (has_date, has_time) = (format.asked.has_date(), format.asked.has_time());
            let enough = match required {
                Parts::Date => has_date,
                Parts::Time => has_time,
                Parts::All => has_date || has_time,
            };
            let mut asked = format.asked.clone();
            if !enough {
                asked.fill(defaults);
                if zoned {
                    asked.zone_name = asked.zone_name.or(Some("short"));
                }
            }
            format.composed(&asked)
        };
        Ok(format)
    }

    #[inline(never)]
    fn h12(&self) -> bool {
        matches!(self.cycle, "h11" | "h12")
    }

    /// A pattern of the language, in this calendar.
    #[inline(never)]
    fn date(&self, which: usize, asked: &Asked) -> Vec<Item> {
        let era = asked.era.map(text_width);
        calendars::pattern(self.data, self.calendar, which, era)
    }

    /// The pattern for `dateStyle` and `timeStyle`.
    fn styled(&self) -> Vec<Item> {
        self.styles_joined(true)
    }
    #[inline(never)]
    fn styles_joined(&self, with_zone: bool) -> Vec<Item> {
        let date = self.date_style.map(|style| self.styled_date(style));
        let time = self
            .time_style
            .map(|style| self.styled_time(style, with_zone));
        let between = match self.date_style {
            Some("full" | "long") => self.data.join_long,
            Some("medium") => self.data.join_name,
            _ => self.data.join,
        };
        joined(date.unwrap_or_default(), time.unwrap_or_default(), between)
    }
    #[inline(never)]
    fn styled_date(&self, style: &str) -> Vec<Item> {
        let which = match style {
            "full" => place::FULL,
            "long" => place::LONG,
            "medium" => place::MEDIUM,
            _ => place::SHORT,
        };
        self.date(which, &Asked::default())
    }
    #[inline(never)]
    fn styled_time(&self, style: &str, with_zone: bool) -> Vec<Item> {
        let asked = Asked {
            hour: Some("numeric"),
            minute: Some("numeric"),
            second: (style != "short").then_some("numeric"),
            zone_name: match style {
                "full" if with_zone => Some("long"),
                "long" if with_zone => Some("short"),
                _ => None,
            },
            ..Asked::default()
        };
        self.time_pattern(&asked, self.data.styled12)
    }

    /// The pattern for single parts.
    #[inline(never)]
    fn composed(&self, asked: &Asked) -> Vec<Item> {
        let date = self.date_pattern(asked);
        let time = self.time_pattern(asked, self.data.time12);
        let between = match asked.month {
            Some("long") => self.data.join_long,
            Some("short" | "narrow") => self.data.join_name,
            _ => self.data.join,
        };
        joined(date, time, between)
    }

    /// The pattern for objects of a class, which may lack parts that were
    /// asked for. Nothing if they have none of them.
    fn items_for(&self, class: Class) -> Option<Vec<Item>> {
        let whole = matches!(class, Class::Instant | Class::Zoned | Class::DateTime);
        let mut asked = self.asked.clone();
        if class == Class::DateTime {
            asked.zone_name = None;
        } else if !whole {
            asked = asked.only(class);
        }
        if self.date_style.is_none() && self.time_style.is_none() {
            if !asked.has_date() && !asked.has_time() {
                if self.asked.has_date() || self.asked.has_time() {
                    return None;
                }
                asked.fill(match class {
                    Class::Time => Parts::Time,
                    _ if whole => Parts::All,
                    _ => Parts::Date,
                });
                if !whole {
                    asked = asked.only(class);
                }
            }
            return Some(self.composed(&asked));
        }
        match class {
            Class::Time => Some(self.styled_time(self.time_style?, false)),
            Class::Date => Some(self.styled_date(self.date_style?)),
            Class::DateTime => Some(self.styles_joined(false)),
            Class::YearMonth | Class::MonthDay => {
                // The same widths, less the parts it does not have.
                let mut like = Asked::default();
                for item in self.styled_date(self.date_style?) {
                    let Item::Field(letter, n) = item else {
                        continue;
                    };
                    let digits = Some(if n == 2 { "2-digit" } else { "numeric" });
                    match letter {
                        'y' | 'r' => like.year = digits,
                        'd' | 'D' => like.day = digits,
                        'M' | 'L' if n == 3 => like.month = Some("short"),
                        'M' | 'L' if n > 3 => like.month = Some("long"),
                        'M' | 'L' => like.month = digits,
                        _ => {}
                    }
                }
                Some(self.composed(&like.only(class)))
            }
            _ => Some(self.items.clone()),
        }
    }

    fn date_pattern(&self, asked: &Asked) -> Vec<Item> {
        let named = matches!(asked.month, Some("short" | "long" | "narrow"));
        let base = match asked.month {
            Some("long") => place::LONG_NAME,
            _ if named => place::SHORT_NAME,
            _ => place::NUMERIC,
        };
        let single = |which| self.data.single.split('|').nth(which).unwrap_or("y");
        let alone = |pattern: &str| {
            let era = asked.era.map(text_width);
            calendars::with_era(self.data, self.calendar, read(pattern), true, era)
        };
        let parts = (
            asked.year.is_some(),
            asked.month.is_some(),
            asked.day.is_some(),
        );
        let place = match parts {
            (true, true, true) => 0,
            (true, true, false) => 1,
            (_, true, true) => 2,
            _ => 3,
        };
        let mut two = self.data.two_digits.split('|');
        let all_two = asked.month == Some("2-digit") && asked.day != Some("numeric");
        let two = two.nth(place).filter(|p| all_two && !p.is_empty());
        let mut items = match parts {
            (_, true, _) if two.is_some() => alone(two.unwrap_or_default()),
            (true, true, true) => self.date(base, asked),
            (true, true, false) => self.date(base + 1, asked),
            (false, true, true) => self.date(base + 2, asked),
            (true, false, true) => alone(&format!("{} {}", single(2), single(0))),
            (true, false, false) => alone(single(0)),
            (false, true, false) if asked.month == Some("long") => read("LLLL"),
            (false, true, false) if named => read("LLL"),
            (false, true, false) => read(single(1)),
            (false, false, true) => read(single(2)),
            (false, false, false) => Vec::new(),
        };
        if let Some(width) = asked.weekday {
            items = self.with_weekday(items, asked, width);
        }
        let common = calendars::is_common(self.calendar);
        for item in &mut items {
            let Item::Field(letter, n) = item else {
                continue;
            };
            *n = match (*letter, asked.month) {
                ('y', _) if asked.year == Some("2-digit") => 2,
                ('d' | 'M' | 'L', _) if two.is_some() => *n,
                ('d', _) if asked.day == Some("2-digit") => 2,
                ('M' | 'L', Some("2-digit")) if *n < 3 => 2,
                ('M' | 'L', Some("narrow")) if *n > 2 => 5,
                // What a calendar spells out in full stays short here.
                ('M' | 'L', Some("short")) if *n > 3 && !common => 3,
                _ => *n,
            };
        }
        // An era that has no year to stand beside goes to the end.
        let told = items
            .iter()
            .any(|i| matches!(i, Item::Field('G' | 'r' | 'U', _)));
        if let Some(width) = asked.era.filter(|_| !told && !items.is_empty()) {
            push_text(&mut items, " ");
            items.push(Item::Field('G', text_width(width)));
        }
        items
    }

    /// Puts the day of the week beside a date, by the last pattern of the
    /// language that fits. In front of its `=` a pattern says what it is for:
    /// months in digits `n`, by a short name `s` or a long one `l`; dates with
    /// a year `3` and without `2`; short days `S` and long ones `L`; and `d`
    /// for a day of no month. The date itself is `@`, where it does not change.
    fn with_weekday(&self, items: Vec<Item>, asked: &Asked, width: &str) -> Vec<Item> {
        let n = text_width(width);
        if items.is_empty() {
            return vec![Item::Field('c', n)];
        }
        let month = match asked.month {
            Some("long") => 'l',
            Some("short" | "narrow") => 's',
            Some(_) => 'n',
            None => 'd',
        };
        let year = if asked.year.is_some() { '3' } else { '2' };
        let day = if width == "long" { 'L' } else { 'S' };
        let fits = |what: &str| {
            let one_of =
                |all: &str, own: char| !what.contains(|c| all.contains(c)) || what.contains(own);
            (month != 'd' || what.contains('d'))
                && one_of("nsld", month)
                && one_of("32", year)
                && one_of("SL", day)
        };
        let mut patterns = self.data.weekday.split('^');
        let usual = patterns.next().unwrap_or("E, @");
        let own = patterns.filter_map(|p| p.split_once('=').filter(|(what, _)| fits(what)));
        let pattern = own.last().map_or(usual, |(_, pattern)| pattern);
        let mut out = match pattern.split_once('@') {
            Some((before, after)) => {
                let mut out = read(before);
                append(&mut out, items);
                append(&mut out, read(after));
                out
            }
            None => {
                let era = asked.era.map(text_width);
                calendars::with_era(self.data, self.calendar, read(pattern), true, era)
            }
        };
        for item in &mut out {
            if let Item::Field('E', width @ 1) = item {
                *width = n;
            }
        }
        out
    }

    /// `time12` is the pattern for a clock of twelve hours.
    #[inline(never)]
    fn time_pattern(&self, asked: &Asked, time12: &'static str) -> Vec<Item> {
        let parts = (
            asked.hour.is_some(),
            asked.minute.is_some(),
            asked.second.is_some(),
        );
        let mut items = match parts {
            (true, false, false) if self.h12() => read(self.data.hour12),
            (true, false, false) => read(self.data.hour),
            (true, ..) => {
                let whole = if self.h12() { time12 } else { self.data.time };
                let (whole, short) = whole.split_once('|').unwrap_or((whole, whole));
                let whole = read(if parts.2 { whole } else { short });
                let mut kept: Vec<Item> = Vec::new();
                for item in whole {
                    let unwanted = matches!(item, Item::Field('m', _)) && !parts.1
                        || matches!(item, Item::Field('s', _)) && !parts.2;
                    if unwanted {
                        // The colon in front goes too.
                        if matches!(kept.last(), Some(Item::Text(_))) {
                            kept.pop();
                        }
                    } else {
                        append(&mut kept, vec![item]);
                    }
                }
                kept
            }
            (false, true, true) => read("mm:ss"),
            (false, true, false) => read("m"),
            (false, false, true) => read("s"),
            (false, false, false) => Vec::new(),
        };
        // A clock of 24 hours that is not asked for by its own pattern drops the
        // nought in front of the hour.
        let bare = self.data.twelve != "yes"
            && (asked.minute == Some("2-digit") || asked.second == Some("2-digit"));
        for item in &mut items {
            if let Item::Field(letter, n) = item {
                if *letter == 'H' && bare {
                    *n = 1;
                }
                let wide = match letter {
                    'h' | 'H' => asked.hour,
                    'm' => asked.minute,
                    's' => asked.second,
                    _ => None,
                };
                if wide == Some("2-digit") {
                    *n = 2;
                }
            }
        }
        if asked.fraction > 0 {
            let field = Item::Field('S', asked.fraction);
            match items.iter().position(|i| matches!(i, Item::Field('s', _))) {
                Some(at) => {
                    let point = match (self.numbering.as_str(), self.data.numbering) {
                        ("arab", _) => "\u{66b}",
                        (_, "arab") => ".",
                        _ => self.data.decimal,
                    };
                    items.insert(at + 1, Item::Text(point.into()));
                    items.insert(at + 2, field);
                }
                None => {
                    if !items.is_empty() {
                        push_text(&mut items, " ");
                    }
                    items.push(field);
                }
            }
        }
        if let Some(width) = asked.day_period {
            let n = text_width(width);
            if asked.hour.is_none() {
                if !items.is_empty() {
                    push_text(&mut items, " ");
                }
                items.push(Item::Field('B', n));
            }
            for item in &mut items {
                if matches!(item, Item::Field('a', _)) {
                    *item = Item::Field('B', n);
                }
            }
        }
        if let Some(name) = asked.zone_name {
            if !items.is_empty() {
                push_text(&mut items, " ");
            }
            let n = ZONE_NAMES.iter().position(|z| *z == name).unwrap_or(0);
            items.push(Item::Field('z', n));
        }
        items
    }
}

/// A date and a time with text between them, see [`Locale::join`].
#[inline(never)]
fn joined(date: Vec<Item>, time: Vec<Item>, between: &str) -> Vec<Item> {
    if date.is_empty() {
        return time;
    }
    if time.is_empty() {
        return date;
    }
    let between = data::spaces(between);
    let mut out = Vec::new();
    // Where a text has a `#` the time stands there, whichever comes first.
    if let Some(text) = between.strip_prefix('<') {
        let (before, between) = text.split_once('#').unwrap_or(("", text));
        push_text(&mut out, before);
        append(&mut out, time);
        push_text(&mut out, between);
        append(&mut out, date);
    } else {
        let (between, behind) = between.split_once('#').unwrap_or((&between, ""));
        append(&mut out, date);
        push_text(&mut out, between);
        append(&mut out, time);
        push_text(&mut out, behind);
    }
    out
}

/// How many letters stand for a width in a pattern.
#[inline(never)]
fn text_width(width: &str) -> usize {
    match width {
        "long" => 4,
        "narrow" => 5,
        _ => 3,
    }
}

impl Asked {
    /// What is shown when nothing was asked for.
    #[inline(never)]
    fn fill(&mut self, defaults: Parts) {
        if defaults != Parts::Time {
            self.year = Some("numeric");
            self.month = Some("numeric");
            self.day = Some("numeric");
        }
        if defaults != Parts::Date {
            self.hour = Some("numeric");
            self.minute = Some("numeric");
            self.second = Some("numeric");
        }
    }
    /// The parts that objects of a class have, without a zone.
    #[inline(never)]
    fn only(self, class: Class) -> Asked {
        let none = Asked::default();
        match class {
            Class::Time => Asked {
                day_period: self.day_period,
                hour: self.hour,
                minute: self.minute,
                second: self.second,
                fraction: self.fraction,
                ..none
            },
            Class::MonthDay => Asked {
                month: self.month,
                day: self.day,
                ..none
            },
            _ => Asked {
                weekday: self.weekday.filter(|_| class == Class::Date),
                day: self.day.filter(|_| class == Class::Date),
                era: self.era,
                year: self.year,
                month: self.month,
                ..none
            },
        }
    }
    #[inline(never)]
    fn has_date(&self) -> bool {
        self.weekday
            .or(self.year)
            .or(self.month)
            .or(self.day)
            .is_some()
    }
    #[inline(never)]
    fn has_time(&self) -> bool {
        self.day_period
            .or(self.hour)
            .or(self.minute)
            .or(self.second)
            .is_some()
            || self.fraction > 0
    }
}

// ---- Formatting ----

/// How much a field weighs when two dates are compared: the first that
/// differs decides what is written twice.
#[inline(never)]
fn weight(letter: char) -> u8 {
    match letter {
        'G' => 0,
        'y' | 'r' | 'U' => 1,
        'M' | 'L' => 2,
        'd' | 'D' | 'E' | 'c' => 3,
        'a' | 'B' => 4,
        'h' | 'H' => 5,
        'm' => 6,
        's' => 7,
        'S' => 8,
        _ => u8::MAX,
    }
}

/// A moment taken apart by the calendar and the clock.
struct Moment {
    /// For the name of the zone. Objects without a zone never show one.
    t: f64,
    clock: Fields,
    date: Shown,
}

impl DateFormat {
    #[inline(never)]
    fn moment(&self, t: f64) -> Moment {
        self.seen(t, self.zone.to_local(t))
    }
    #[inline(never)]
    fn seen(&self, t: f64, local: f64) -> Moment {
        let clock = fields(local);
        let date = calendars::shown(self.calendar, &clock);
        Moment { t, clock, date }
    }

    #[inline(never)]
    pub fn text(&self, t: f64) -> String {
        join(&self.pieces(&self.items, &self.moment(t)))
    }
    #[inline(never)]
    fn pieces(&self, items: &[Item], m: &Moment) -> Pieces {
        let mut out = Pieces::with_capacity(items.len());
        for (i, item) in items.iter().enumerate() {
            out.push(match item {
                Item::Text(text) => ("literal", text.clone()),
                Item::Field('y', _) if self.first_year(items.get(i + 1), m) => {
                    ("year", "元".to_owned())
                }
                Item::Field(letter, n) => self.field(*letter, *n, m),
            });
        }
        out
    }
    /// The first year of a Japanese era has a word of its own.
    fn first_year(&self, next: Option<&Item>, m: &Moment) -> bool {
        self.calendar == Cal::Japanese
            && self.data.language == "ja"
            && m.date.year == 1
            && matches!(next, Some(Item::Text(t)) if t.starts_with('年'))
    }

    fn field(&self, letter: char, n: usize, m: &Moment) -> (&'static str, String) {
        let f = &m.clock;
        let digits = |x: u32| data::with_digits(format!("{x:0n$}"), &self.numbering);
        let long_digits = |x: i64| data::with_digits(format!("{x:0n$}"), &self.numbering);
        let names = self.data;
        let narrow = |own: &'static str, usual: &'static str, i| {
            if own.is_empty() {
                first_letter(nth(usual, i))
            } else {
                nth(own, i).to_owned()
            }
        };
        match letter {
            'G' => {
                let era = calendars::era(self.data, m.date.era, n);
                ("era", era.to_owned())
            }
            'y' if n == 2 => ("year", long_digits(m.date.year.abs() % 100)),
            'y' => ("year", long_digits(m.date.year)),
            'r' => ("relatedYear", long_digits(m.date.year)),
            'U' => ("yearName", calendars::year_name(self.data, m.date.year)),
            'M' | 'L' if !calendars::is_common(self.calendar) => {
                let text = match n {
                    3 | 4 => calendars::month_name(self.data, self.calendar, &m.date, n == 3),
                    2 => calendars::month_number(self.data, &m.date, long_digits(m.date.month)),
                    _ => {
                        let plain = m.date.month.to_string();
                        let own = data::with_digits(plain, &self.numbering);
                        calendars::month_number(self.data, &m.date, own)
                    }
                };
                ("month", text)
            }
            'M' | 'L' => {
                let month = m.date.name;
                let text = match (n, letter) {
                    (1 | 2, _) => digits(f.month + 1),
                    (3, 'L') => nth(names.short_alone, month).to_owned(),
                    (3, _) => nth(names.short_months, month).to_owned(),
                    (4, 'L') => nth(names.alone, month).to_owned(),
                    (4, _) => nth(names.months, month).to_owned(),
                    _ => narrow(names.narrow_months, names.alone, month),
                };
                ("month", text)
            }
            'd' => ("day", long_digits(m.date.day)),
            'D' => ("day", calendars::chinese_day(m.date.day)),
            'E' | 'c' => {
                let day = f.week_day as usize;
                let text = match (n, letter) {
                    (4, 'c') => nth(names.days_alone, day).to_owned(),
                    (4, _) => nth(names.days, day).to_owned(),
                    (3, 'c') => nth(names.short_days_alone, day).to_owned(),
                    (3, _) => nth(names.short_days, day).to_owned(),
                    _ => narrow(names.narrow_days, names.short_days_alone, day),
                };
                ("weekday", text)
            }
            'a' => (
                "dayPeriod",
                if f.hour < 12 {
                    self.data.am
                } else {
                    self.data.pm
                }
                .to_owned(),
            ),
            'B' => ("dayPeriod", self.day_period(f, n).to_owned()),
            'h' | 'H' => {
                let hour = match self.cycle {
                    "h11" => f.hour % 12,
                    "h12" => (f.hour + 11) % 12 + 1,
                    "h24" => (f.hour + 23) % 24 + 1,
                    _ => f.hour,
                };
                ("hour", digits(hour))
            }
            'm' => ("minute", digits(f.minute)),
            's' => ("second", digits(f.second)),
            'S' => ("fractionalSecond", digits(f.ms / 10_u32.pow(3 - n as u32))),
            _ => ("timeZoneName", self.zone_name(m.t, ZONE_NAMES[n])),
        }
    }

    fn day_period(&self, f: &Fields, n: usize) -> &'static str {
        if !self.data.is_english() {
            return if f.hour < 12 {
                self.data.am
            } else {
                self.data.pm
            };
        }
        match f.hour {
            6..=11 => "in the morning",
            // Noon is a moment, unless minutes are not told.
            12 if f.minute == 0 || !shows(&self.items, &['m']) => {
                if n == 5 {
                    "n"
                } else {
                    "noon"
                }
            }
            12..=17 => "in the afternoon",
            18..=20 => "in the evening",
            _ => "at night",
        }
    }
    fn zone_name(&self, t: f64, kind: &str) -> String {
        let minutes = (self.zone.offset_utc(t) / 60_000.0) as i32;
        let offset = |long: bool| {
            let n = minutes.unsigned_abs();
            let sign = if minutes < 0 { '-' } else { '+' };
            match (minutes, long) {
                (0, _) => "GMT".to_owned(),
                (_, true) => format!("GMT{sign}{:02}:{:02}", n / 60, n % 60),
                _ if n % 60 == 0 => format!("GMT{sign}{}", n / 60),
                _ => format!("GMT{sign}{}:{:02}", n / 60, n % 60),
            }
        };
        let plain = |s: String| data::with_digits(s, &self.numbering);
        if !matches!(kind, "shortOffset" | "longOffset") {
            let utc = matches!(
                &*self.zone_id,
                "UTC" | "Etc/UTC" | "Etc/UCT" | "UCT" | "Zulu"
            );
            if utc || self.zone_id == "Etc/Zulu" {
                return if kind.starts_with("long") {
                    "Coordinated Universal Time"
                } else {
                    "UTC"
                }
                .to_owned();
            }
        }
        match kind {
            "longOffset" => plain(offset(true)),
            "shortOffset" => plain(offset(false)),
            "long" | "longGeneric" => {
                let Some(name) = self.zone.known_name(t) else {
                    return plain(offset(true));
                };
                if kind == "long" {
                    return name;
                }
                let cuts = [" Standard Time", " Daylight Time", " Summer Time"];
                match cuts.iter().find_map(|cut| name.strip_suffix(cut)) {
                    Some(bare) => format!("{bare} Time"),
                    None => name,
                }
            }
            _ => {
                // Letters are only understood at home: CST is also China's.
                let letters = self.zone.letters(t);
                let home = match self.data.regions.split(' ').next() {
                    Some("US" | "CA") => {
                        [
                            "EST", "EDT", "CST", "CDT", "MST", "MDT", "PST", "PDT", "AKST", "AKDT",
                            "HST", "HDT",
                        ]
                        .contains(&&*letters)
                            && (-600..=-240).contains(&minutes)
                    }
                    Some("GB" | "IE") => {
                        ["BST", "CET", "CEST", "EET", "EEST", "WET", "WEST"].contains(&&*letters)
                            && (0..=180).contains(&minutes)
                    }
                    Some("AU") => letters.starts_with('A') && (480..=660).contains(&minutes),
                    Some("NZ") => letters.starts_with("NZ"),
                    Some("IN") => letters == "IST" && minutes == 330,
                    Some(
                        "DE" | "AT" | "CH" | "FR" | "IT" | "ES" | "NL" | "PL" | "SE" | "DK" | "NO"
                        | "CZ" | "SK" | "HU" | "HR",
                    ) => matches!(&*letters, "CET" | "CEST"),
                    _ => false,
                };
                match (home, kind) {
                    (true, "shortGeneric") if minutes < 0 && letters.len() == 3 => {
                        format!("{}T", &letters[..1])
                    }
                    (true, _) => letters,
                    _ => plain(offset(false)),
                }
            }
        }
    }

    /// `PartitionDateTimeRangePattern`: the pieces, and which end each
    /// belongs to.
    #[inline(never)]
    fn range(&self, items: &[Item], from: &Moment, to: &Moment) -> Range {
        let (a, b) = (&from.clock, &to.clock);
        let (c, d) = (&from.date, &to.date);
        let (x, y) = (self.pieces(items, from), self.pieces(items, to));
        // Fields that are not shown count too: January 1 of two years are two
        // dates even where only the day is written.
        let finest = items
            .iter()
            .filter_map(|i| match i {
                Item::Field(l, _) => Some(weight(*l)).filter(|w| *w != u8::MAX),
                Item::Text(_) => None,
            })
            .max()
            .unwrap_or(0);
        let differs = [
            (c.era != d.era, 0),
            (c.year != d.year, 1),
            ((c.month, c.leap) != (d.month, d.leap), 2),
            (c.day != d.day, 3),
            ((a.hour < 12) != (b.hour < 12), 4),
            (a.hour != b.hour, 5),
            (a.minute != b.minute, 6),
            (a.second != b.second, 7),
            (a.ms != b.ms, 8),
        ];
        let first = differs.iter().find(|d| d.0).map_or(u8::MAX, |d| d.1);
        if first > finest || x == y {
            let shared = vec!["shared"; x.len()];
            return (x, shared);
        }
        // Dates in digits are not cut up; `1/3 – 5/2027` could be anything.
        let named = items
            .iter()
            .any(|i| matches!(i, Item::Field('M' | 'L', 3..)));
        // Nor are times without an hour, where nothing says what is what.
        let may_share = named || first > 3 && shows(items, &['h', 'H', 'd', 'E', 'c', 'y']);
        let shares = |i: usize| match &items[i] {
            _ if !may_share || x[i] != y[i] => false,
            Item::Text(_) => true,
            Item::Field(l, _) => weight(*l) < first || *l == 'z',
        };
        let n = x.len();
        let mut head = (0..n).take_while(|&i| shares(i)).count();
        let mut tail = (0..n).rev().take_while(|&i| i >= head && shares(i)).count();
        // A shared part has to be more than the punctuation beside a number.
        let is_text = |i: usize| matches!(items[i], Item::Text(_));
        if head > 0 && (0..head).all(is_text) {
            head = 0;
        }
        if tail > 0 && (n - tail..n).all(is_text) {
            tail = 0;
        }
        ranged(&x, &y, head, tail, " – ")
    }
}

#[inline(never)]
fn shows(items: &[Item], letters: &[char]) -> bool {
    items
        .iter()
        .any(|i| matches!(i, Item::Field(l, _) if letters.contains(l)))
}

#[inline(never)]
fn first_letter(word: &str) -> String {
    word.chars().take(1).collect()
}

// ---- The object ----

#[inline(never)]
pub fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let proto = super::service_proto(vm, c, |i| i.intl_date_proto)?;
    let format = DateFormat::read(
        vm,
        c.arg(vm, 0),
        c.arg(vm, 1),
        Parts::All,
        Parts::Date,
        None,
    )?;
    let made = alloc(vm, proto, Rc::new(format));
    construct_old(vm, c, vm.intr.intl_date_proto, made)
}

/// What there is to format: a time in milliseconds or an object of `Temporal`.
enum Given {
    Time(f64),
    Thing(Thing),
}
impl Given {
    /// `ToDateTimeFormattable`
    #[inline(never)]
    fn read(vm: &mut Vm, v: Value) -> Res<Given> {
        if let Some(thing) = temporal::held(vm, v).filter(|t| t.class() != Class::Duration) {
            return Ok(Given::Thing(thing));
        }
        let own = v.as_object().and_then(|o| match vm.heap.obj(o).kind {
            Kind::Date(t) => Some(t.0),
            _ => None,
        });
        Ok(Given::Time(match own {
            Some(t) => t,
            None => vm.to_number(v)?,
        }))
    }
    #[inline(never)]
    fn class(&self) -> Option<Class> {
        match self {
            Given::Time(_) => None,
            Given::Thing(thing) => Some(thing.class()),
        }
    }
}

type Ready<'a> = (Cow<'a, [Item]>, Moment);

impl DateFormat {
    /// The pattern that fits what was given, and the moment to fill in.
    #[inline(never)]
    fn ready(&self, vm: &mut Vm, given: &Given) -> Res<Ready<'_>> {
        let thing = match given {
            Given::Time(t) => {
                let t = date::time_clip(*t);
                if t.is_nan() {
                    return Err(vm.range_error("Invalid time value"));
                }
                return Ok((Cow::Borrowed(&self.items), self.moment(t)));
            }
            Given::Thing(thing) => thing,
        };
        let class = thing.class();
        if class == Class::Zoned {
            return Err(vm.type_error("Use the toLocaleString of a ZonedDateTime to format it"));
        }
        self.ready_thing(vm, thing, class)
    }
    #[inline(never)]
    fn ready_thing(&self, vm: &mut Vm, thing: &Thing, class: Class) -> Res<Ready<'_>> {
        if let Some(cal) = thing.calendar() {
            // Months of one calendar are not those of another, while a whole
            // day of the common calendar can be shown in any.
            let part = matches!(class, Class::YearMonth | Class::MonthDay);
            if cal != self.calendar && (part || cal != Cal::Iso) {
                return Err(vm.range_error(&format!(
                    "A date of the calendar {} cannot be shown in the calendar {}",
                    cal.id(),
                    self.calendar.id()
                )));
            }
        }
        let Some(items) = self.items_for(class) else {
            return Err(vm.type_error("The object has none of the parts to be shown"));
        };
        let moment = match thing.moment() {
            Some(t) => self.moment(t),
            None => self.seen(0.0, thing.local()),
        };
        Ok((Cow::Owned(items), moment))
    }
}

/// The getter `format`.
#[inline(never)]
pub fn format(vm: &mut Vm, c: &Call) -> Res<Value> {
    let name = "DateTimeFormat.prototype.format";
    let (this, _): (_, Rc<DateFormat>) = unwrap_old(vm, c, vm.intr.intl_date_proto, name)?;
    Ok(bound(vm, this, 1, format_bound))
}
fn format_bound(vm: &mut Vm, c: &Call) -> Res<Value> {
    let this = vm.captured(c, 0);
    let given = read_time(vm, c.arg(vm, 0))?;
    let Some(f) = held::<DateFormat>(vm, this) else {
        return Ok(Value::UNDEFINED);
    };
    let (items, moment) = f.ready(vm, &given)?;
    let text = join(&f.pieces(&items, &moment));
    Ok(vm.new_str(&text))
}

#[inline(never)]
pub fn format_to_parts(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<DateFormat>(vm, c, "DateTimeFormat.prototype.formatToParts")?;
    let given = read_time(vm, c.arg(vm, 0))?;
    let (items, moment) = f.ready(vm, &given)?;
    Ok(pieces_to_array(vm, &f.pieces(&items, &moment), &|_| None))
}
/// Now, when nothing was given.
#[inline(never)]
fn read_time(vm: &mut Vm, v: Value) -> Res<Given> {
    if v.is_undefined() {
        return Ok(Given::Time((vm.clock)().floor()));
    }
    Given::read(vm, v)
}

/// The two ends of a range, and the formatter it is for.
#[inline(never)]
fn range_of(vm: &mut Vm, c: &Call, name: &str) -> Res<Range> {
    let f = instance::<DateFormat>(vm, c, name)?;
    let (from, to) = (c.arg(vm, 0), c.arg(vm, 1));
    if from.is_undefined() || to.is_undefined() {
        return Err(vm.type_error("A range needs a start and an end"));
    }
    let from = Given::read(vm, from)?;
    let to = Given::read(vm, to)?;
    if from.class() != to.class() {
        return Err(vm.type_error("Both ends of a range have to be of one kind"));
    }
    let (items, first) = f.ready(vm, &from)?;
    let (_, last) = f.ready(vm, &to)?;
    Ok(f.range(&items, &first, &last))
}
pub fn format_range(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (pieces, _) = range_of(vm, c, "DateTimeFormat.prototype.formatRange")?;
    let text = join(&pieces);
    Ok(vm.new_str(&text))
}
pub fn format_range_to_parts(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (pieces, source) = range_of(vm, c, "DateTimeFormat.prototype.formatRangeToParts")?;
    Ok(pieces_to_array(vm, &pieces, &|i| {
        Some(("source", source[i]))
    }))
}

#[inline(never)]
pub fn resolved_options(vm: &mut Vm, c: &Call) -> Res<Value> {
    let name = "DateTimeFormat.prototype.resolvedOptions";
    let (_, f): (_, Rc<DateFormat>) = unwrap_old(vm, c, vm.intr.intl_date_proto, name)?;
    let mut out = Report::new(vm);
    out.text(vm, "locale", &f.locale);
    out.text(vm, "calendar", f.calendar.id());
    out.text(vm, "numberingSystem", &f.numbering);
    out.text(vm, "timeZone", &f.zone_id);
    if shows(&f.items, &['h', 'H']) {
        out.text(vm, "hourCycle", f.cycle);
        out.value(vm, "hour12", f.h12().into());
    }
    let width = |letters: &[char]| {
        f.items.iter().find_map(|i| match i {
            Item::Field(l, n) if letters.contains(l) => Some(*n),
            _ => None,
        })
    };
    let name_of = |n: usize| match n {
        1 => "numeric",
        2 => "2-digit",
        3 => "short",
        4 => "long",
        _ => "narrow",
    };
    if f.date_style.is_none() && f.time_style.is_none() {
        let mut tell = |vm: &mut Vm, name: &str, letters: &[char]| {
            if let Some(n) = width(letters) {
                out.text(vm, name, name_of(n));
            }
        };
        tell(vm, "weekday", &['E', 'c']);
        tell(vm, "era", &['G']);
        tell(vm, "year", &['y', 'r', 'U']);
        tell(vm, "month", &['M', 'L']);
        tell(vm, "day", &['d', 'D']);
        tell(vm, "dayPeriod", &['B']);
        tell(vm, "hour", &['h', 'H']);
        tell(vm, "minute", &['m']);
        tell(vm, "second", &['s']);
        if let Some(n) = width(&['S']) {
            out.number(vm, "fractionalSecondDigits", n);
        }
        if let Some(n) = width(&['z']) {
            out.text(vm, "timeZoneName", ZONE_NAMES[n]);
        }
    }
    if let Some(style) = f.date_style {
        out.text(vm, "dateStyle", style);
    }
    if let Some(style) = f.time_style {
        out.text(vm, "timeStyle", style);
    }
    Ok(out.done())
}

/// `toLocaleString` of a date and its two sisters.
pub(crate) fn date_to_locale_string(
    vm: &mut Vm,
    t: f64,
    locales: Value,
    options: Value,
    parts: Parts,
) -> Res<Value> {
    let f = DateFormat::read(vm, locales, options, parts, parts, None)?;
    let text = f.text(t);
    Ok(vm.new_str(&text))
}

/// `toLocaleString` of the objects of `Temporal` that tell a time.
pub(crate) fn thing_to_locale_string(
    vm: &mut Vm,
    thing: &Thing,
    locales: Value,
    options: Value,
) -> Res<Value> {
    let class = thing.class();
    let parts = match class {
        Class::Time => Parts::Time,
        Class::Date | Class::YearMonth | Class::MonthDay => Parts::Date,
        _ => Parts::All,
    };
    let zone = thing.zone();
    let f = DateFormat::read(vm, locales, options, parts, parts, zone)?;
    let (mut items, moment) = f.ready_thing(vm, thing, class)?;
    if class == Class::Zoned {
        items = Cow::Borrowed(&f.items);
    }
    let text = join(&f.pieces(&items, &moment));
    Ok(vm.new_str(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zones_are_found_in_any_case_and_offsets_are_read() {
        let name = |text| known_zone(text).map(|z| z.0);
        assert_eq!(name("europe/PARIS").as_deref(), Some("Europe/Paris"));
        assert_eq!(name("utc").as_deref(), Some("UTC"));
        assert_eq!(
            name("America/Argentina/Ushuaia").as_deref(),
            Some("America/Argentina/Ushuaia")
        );
        assert_eq!(name("Europe/Nowhere"), None);
        assert_eq!(name("Europe/"), None);
        assert_eq!(offset_zone("+0530"), Some(330));
        assert_eq!(offset_zone("-08"), Some(-480));
        assert_eq!(offset_zone("+24:00"), None);
        assert_eq!(offset_zone("+5"), None);
        assert_eq!(offset_text(-90), "-01:30");
    }

    #[test]
    fn links_read_the_primary_history_and_keep_their_names() {
        let mut vm = Vm::new(crate::Limits::default());
        thread_local! {
            static READ: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        vm.zone_data = |id| {
            READ.with(|all| all.borrow_mut().push(id.to_owned()));
            None
        };
        let (_, id) = find_zone(&mut vm, "cet").ok().unwrap();
        // If the primary file is absent an older system may only have the alias.
        assert_eq!(READ.with(|all| all.take()), ["Europe/Brussels", "CET"]);
        assert_eq!(id, "CET");
        assert!(same_place("MET", &id));
        assert!(!same_place("Europe/Paris", &id));
        assert_eq!(primary("Asia/Calcutta"), "Asia/Kolkata");
    }

    #[test]
    fn every_rule_in_the_table_can_be_read() {
        for (rule, _) in zones::RULES {
            assert!(Zone::parse_posix(rule).is_some(), "{rule}");
        }
    }
}
