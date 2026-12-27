//! The fixed words of the office, and which of them a day calls for.
//!
//! Where the Prayer Book prints several sentences, antiphons or prayers and
//! leaves the choice open, they are taken in turn by the day, so that each is
//! met as often as the others and the same date always reads the same.

use crate::cal::{observe, Observance, Slot};
use crate::lectionary::{Office, Part};
use crate::names::Tide;

static OFFICE: &str = include_str!("data/office.txt");
static CANTICLES: &str = include_str!("data/canticles.txt");
static COLLECTS: &str = include_str!("data/collects.txt");

/// The lines filed under a name. A name nothing is filed under gives nothing,
/// and a test asks for every name this app uses.
fn filed(text: &'static str, name: &str) -> &'static str {
    let heading = format!("@{name}\n");
    let start = if text.starts_with(&heading) {
        0
    } else {
        match text.find(&format!("\n{heading}")) {
            Some(before) => before + 1,
            None => return "",
        }
    };
    let body = &text[start + heading.len()..];
    let end = body.find("\n@").unwrap_or(body.len());
    body[..end].trim_end_matches('\n')
}

/// The fixed words filed under a name.
pub fn fixed(name: &str) -> &'static str {
    filed(OFFICE, name)
}

/// A piece with a title, a Latin name, a source and its lines.
pub struct Titled {
    pub title: &'static str,
    pub latin: &'static str,
    pub source: &'static str,
    pub lines: &'static str,
}

fn titled(mut text: &'static str) -> Titled {
    let mut heads = [""; 3];
    for head in &mut heads {
        let Some(rest) = text.strip_prefix('#') else {
            break;
        };
        let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
        *head = line;
        text = after;
    }
    Titled {
        title: heads[0],
        latin: heads[1],
        source: heads[2],
        lines: text,
    }
}

/// One of the canticles, by the number the Prayer Book gives it.
pub fn canticle(number: u8) -> Titled {
    titled(filed(CANTICLES, &format!("c{number}")))
}

/// A canticle or hymn that stands with the office rather than in the table.
pub fn named(name: &str) -> Titled {
    titled(fixed(name))
}

/// A sentence of Scripture and where it is from.
pub type Sentence = (&'static str, &'static str);

fn cited(line: &'static str) -> Sentence {
    line.split_once('\t').unwrap_or((line, ""))
}

/// Takes the next of several by the day, with the evening one on from the
/// morning so that the two offices of a day rarely open alike.
fn in_turn<T: Copy>(choices: &[T], seen: &Observance, office: Office) -> Option<T> {
    let count = i32::try_from(choices.len()).ok().filter(|n| *n > 0)?;
    let at = seen.day.number() + i32::from(office == Office::Evening);
    choices
        .get(usize::try_from(at.rem_euclid(count)).ok()?)
        .copied()
}

/// The part of the year an office stands in. An evening that is the eve of a
/// great day belongs to the day after.
pub fn tide(seen: &Observance, office: Office) -> Tide {
    Tide::of(match office {
        Office::Morning => seen.morning,
        // A feast keeps its own evening even when the next day is great.
        Office::Evening if seen.feast.is_some() => seen.morning,
        Office::Evening => seen.evening,
    })
}

/// The feast an office belongs to, today's or the one whose eve it is.
fn feast_key(seen: &Observance, office: Office) -> Option<(&'static str, bool)> {
    let feast = match office {
        Office::Morning => seen.feast,
        Office::Evening => seen.feast.or(seen.eve),
    };
    feast.map(|feast| (feast.key, feast.saint))
}

/// The sentence of Scripture that opens the office.
pub fn opening(seen: &Observance, office: Office) -> Option<Sentence> {
    let any = match office {
        Office::Morning => "any",
        Office::Evening => "evening",
    };
    // The sentences for the season, and those for any time where the season is
    // long and its own are few.
    let (first, then) = match feast_key(seen, office) {
        Some(("thanks", _)) => ("thanksgiving", None),
        Some((_, true)) => ("saints", None),
        _ => match tide(seen, office) {
            Tide::Advent => ("advent", None),
            Tide::Christmas => ("christmas", None),
            Tide::Epiphany => ("epiphany", None),
            Tide::AfterEpiphany => ("epiphany", Some(any)),
            Tide::Lent => ("lent", None),
            Tide::HolyWeek => ("holyweek", None),
            Tide::EasterWeek | Tide::Easter => ("easter", None),
            Tide::Ascension => ("ascension", None),
            Tide::Pentecost => ("pentecost", None),
            Tide::Trinity => ("trinity", None),
            Tide::AfterPentecost => (any, None),
        },
    };
    let choices: Vec<Sentence> = std::iter::once(first)
        .chain(then)
        .flat_map(|name| fixed(&format!("sentence.{name}")).lines())
        .map(cited)
        .collect();
    in_turn(&choices, seen, office)
}

/// The antiphon said before and after the Venite.
pub fn antiphon(seen: &Observance) -> String {
    let tide = tide(seen, Office::Morning);
    let name = match seen.feast.map(|feast| (feast.key, feast.saint)) {
        Some(("transfig" | "cross", _)) => "epiphany",
        Some(("present" | "annun" | "visit", _)) => "incarnation",
        Some((_, true)) => "saints",
        _ => match tide {
            Tide::Advent => "advent",
            Tide::Christmas => "christmas",
            Tide::Epiphany => "epiphany",
            Tide::Lent | Tide::HolyWeek => "lent",
            Tide::EasterWeek | Tide::Easter => "easter",
            Tide::Ascension => "ascension",
            Tide::Pentecost => "pentecost",
            Tide::Trinity => "trinity",
            Tide::AfterEpiphany | Tide::AfterPentecost => "any",
        },
    };
    let choices: Vec<&str> = fixed(&format!("antiphon.{name}")).lines().collect();
    let chosen = in_turn(&choices, seen, Office::Morning).unwrap_or_default();
    // "The Alleluias in the following Antiphons are used only in Easter
    // Season", and are printed in brackets for that reason.
    if tide.is_easter() {
        chosen.replace(['[', ']'], "")
    } else {
        chosen.replace("[Alleluia.]", "").trim().to_owned()
    }
}

/// The canticle after a reading, from the Table of Suggested Canticles.
///
/// `alone` is whether the office has only this one reading, when the table
/// asks for the Magnificat on a Sunday or feast.
pub fn canticle_after(seen: &Observance, office: Office, part: Part, alone: bool) -> u8 {
    let tide = tide(seen, office);
    let old = part == Part::Old;
    let choose = |first: u8, second: u8| if old { first } else { second };
    let lent = |usual: u8| if tide.is_lent() { 14 } else { usual };
    let great = matches!(
        seen.morning,
        Slot::ChristmasDay | Slot::January(1 | 6) | Slot::ASCENSION_DAY
    ) || (office == Office::Evening && seen.evening != seen.morning);
    let feast = feast_key(seen, office).is_some() || great;
    let weekday = seen.day.weekday();
    match office {
        Office::Evening if (weekday == 0 || feast) && alone => 15,
        Office::Evening if weekday == 0 || feast => choose(15, 17),
        Office::Evening => match weekday {
            1 => choose(lent(8), 17),
            2 => choose(10, 15),
            3 => choose(12, 17),
            4 => choose(11, 15),
            5 => choose(13, 17),
            _ => choose(9, 15),
        },
        Office::Morning if feast => choose(16, 21),
        Office::Morning => match weekday {
            0 => match tide {
                Tide::Advent => choose(11, 16),
                Tide::Lent | Tide::HolyWeek => choose(14, 16),
                _ if tide.is_easter() => choose(8, 21),
                _ => choose(16, 21),
            },
            1 => choose(9, 19),
            2 => choose(13, 18),
            3 => choose(lent(11), 16),
            4 => choose(
                8,
                if tide == Tide::Advent || tide.is_lent() {
                    19
                } else {
                    20
                },
            ),
            5 => choose(lent(10), 18),
            _ => choose(12, 19),
        },
    }
}

fn collect(key: &str) -> Option<&'static str> {
    COLLECTS.lines().find_map(|line| {
        let (name, words) = line.split_once('\t')?;
        (name == key).then_some(words)
    })
}

/// The collect a place in the seasons is given.
fn collect_key(seen: &Observance, slot: Slot) -> String {
    match slot {
        Slot::Advent(week, _) => format!("a{week}"),
        Slot::ChristmasEve => "a4".to_owned(),
        Slot::ChristmasNight => "xmaseve".to_owned(),
        Slot::ChristmasDay => "xmas".to_owned(),
        Slot::ChristmasSunday(week) => format!("x{week}"),
        Slot::December(_) | Slot::January(2..=5) => between(seen),
        Slot::HolyNameEve | Slot::January(0 | 1) => "hn".to_owned(),
        Slot::EpiphanyEve | Slot::January(_) => "ep".to_owned(),
        Slot::BaptismEve => "e1".to_owned(),
        Slot::Epiphany(week, _) => format!("e{week}"),
        Slot::LastEpiphany(0..=2) => "el".to_owned(),
        // Said on the weekdays after Ash Wednesday as well as on it.
        Slot::LastEpiphany(_) => "aw".to_owned(),
        Slot::Lent(week, _) => format!("l{week}"),
        Slot::HolyWeek(day) => format!("h{day}"),
        Slot::EasterWeek(day) => format!("k{day}"),
        Slot::AscensionEve | Slot::Easter(6, 4..=6) => "asc".to_owned(),
        Slot::Easter(week, _) => format!("s{week}"),
        Slot::PentecostEve | Slot::Pentecost => "pen".to_owned(),
        Slot::TrinityEve | Slot::Trinity => "tri".to_owned(),
        Slot::Proper(week, _) => format!("p{week}"),
    }
}

/// The collect for a weekday between Christmas and the Epiphany: that of the
/// Sunday before it, or Christmas Day's own while no Sunday has come.
fn between(seen: &Observance) -> String {
    let sunday = observe(seen.day.plus(-i32::from(seen.day.weekday())));
    match sunday.morning {
        Slot::ChristmasSunday(week) => format!("x{week}"),
        Slot::January(1) => "hn".to_owned(),
        _ => "xmas".to_owned(),
    }
}

/// The Collect of the Day.
///
/// "The Collect appointed for any Sunday or other Feast may be used at the
/// evening service of the day before." It is on an ordinary Saturday, and on
/// the evenings the lectionary itself treats as eves.
pub fn collect_of_the_day(seen: &Observance, office: Office) -> Option<String> {
    let ordinary_saturday = office == Office::Evening
        && seen.day.weekday() == 6
        && seen.evening == seen.morning
        && !matches!(
            seen.morning,
            Slot::ChristmasDay | Slot::January(1 | 6) | Slot::HolyWeek(_) | Slot::EasterWeek(_)
        );
    let key = if let Some((feast, _)) = feast_key(seen, office) {
        feast.to_owned()
    } else if ordinary_saturday {
        let sunday = observe(seen.day.plus(1));
        collect_key(&sunday, sunday.morning)
    } else {
        collect_key(
            seen,
            match office {
                Office::Morning => seen.morning,
                Office::Evening => seen.evening,
            },
        )
    };
    let words = collect(&key)?;
    // The book brackets "this day" for use on Christmas Day itself.
    Some(if seen.morning == Slot::ChristmasDay {
        words.replace(['[', ']'], "")
    } else {
        words.replace("[this day] ", "")
    })
}

const WEEK: [&str; 7] = [
    "sunday",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
];

/// The collect said after the Collect of the Day, one for each day of the
/// week and office.
pub fn weekday_collect(seen: &Observance, office: Office) -> Titled {
    named(&format!(
        "collect.{}.{}",
        office.name(),
        WEEK[usize::from(seen.day.weekday())]
    ))
}

/// One of the three prayers for mission.
pub fn mission(seen: &Observance, office: Office) -> &'static str {
    let choices: Vec<&str> = fixed(&format!("mission.{}", office.name()))
        .lines()
        .collect();
    // A day of the week meets a different one each week, because three does
    // not divide seven.
    in_turn(&choices, seen, office).unwrap_or_default()
}

/// The sentence that ends the office.
pub fn conclusion(seen: &Observance, office: Office) -> Option<Sentence> {
    let choices: Vec<Sentence> = fixed("conclusion").lines().map(cited).collect();
    in_turn(&choices, seen, office)
}

#[cfg(test)]
pub fn all_collects() -> impl Iterator<Item = &'static str> {
    COLLECTS
        .lines()
        .filter_map(|line| Some(line.split_once('\t')?.1))
}
