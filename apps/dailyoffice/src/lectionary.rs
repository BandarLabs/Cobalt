//! The daily office lectionary: which psalms and readings a day appoints, and
//! how they are shared between its two offices.

use crate::cal::{Observance, Slot};
use crate::cite::{psalms, Citation, Psalm};

/// A line for each day of each year of the lectionary: the year, the day, the
/// morning's psalms, the evening's, and the readings.
static TABLE: &str = include_str!("data/lectionary.txt");

/// One of the two offices.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Office {
    Morning,
    Evening,
}

impl Office {
    pub const BOTH: [Self; 2] = [Self::Morning, Self::Evening];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Morning => "Morning Prayer",
            Self::Evening => "Evening Prayer",
        }
    }

    /// The name of the button that opens it, and of its place in the record.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Morning => "morning",
            Self::Evening => "evening",
        }
    }
}

/// How the day's three readings are shared out. The Prayer Book allows each
/// of these.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Sharing {
    /// Two in the morning and one in the evening.
    #[default]
    Three,
    /// Two at each office, the evening's first being the Old Testament
    /// reading of the other year.
    Four,
    /// All three at whichever office is said, for a day with only one.
    All,
}

impl Sharing {
    pub const ALL: [Self; 3] = [Self::Three, Self::Four, Self::All];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Three => "three",
            Self::Four => "four",
            Self::All => "all",
        }
    }
}

/// Which part of the Bible a reading comes from, which decides the canticle
/// that follows it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Part {
    /// The Old Testament and the Apocrypha.
    Old,
    New,
    Gospel,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reading {
    pub part: Part,
    pub citation: Citation,
}

/// What one office appoints.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Appointed {
    pub psalms: Vec<Psalm>,
    /// Whether the table gives Psalm 95 as the morning's opening psalm. It is
    /// then said whole, in place of the Venite.
    pub whole_venite: bool,
    pub readings: Vec<Reading>,
}

/// One line of the table.
pub struct Row {
    pub morning: &'static str,
    pub evening: &'static str,
    pub readings: &'static str,
}

/// Finds a day's line in one year of the lectionary. Feasts on fixed days are
/// the same in both years and are filed under neither.
pub fn row(cycle: u8, key: &str) -> Option<Row> {
    TABLE.lines().find_map(|line| {
        let mut fields = line.split('\t');
        let year: u8 = fields.next()?.parse().ok()?;
        if fields.next()? != key || (year != 0 && year != cycle) {
            return None;
        }
        Some(Row {
            morning: fields.next()?,
            evening: fields.next()?,
            readings: fields.next()?,
        })
    })
}

/// The line an office is read from.
pub fn key(seen: &Observance, office: Office) -> String {
    match (office, seen.feast, seen.eve) {
        (Office::Evening, None, Some(eve)) => format!("{}e", eve.key),
        (_, Some(feast), _) => feast.key.to_owned(),
        (Office::Morning, None, _) => seen.morning.key(),
        (Office::Evening, None, None) => seen.evening.key(),
    }
}

/// The readings of a line: those for either office, and those the table marks
/// for one of them.
struct Listed {
    open: Vec<Reading>,
    morning: Vec<Reading>,
    evening: Vec<Reading>,
}

fn listed(line: &str, optional: bool) -> Listed {
    let mut found = Listed {
        open: Vec::new(),
        morning: Vec::new(),
        evening: Vec::new(),
    };
    let mut fixed = None;
    for piece in line.split(';') {
        match piece {
            "am" => fixed = Some(Office::Morning),
            "pm" => fixed = Some(Office::Evening),
            _ => {
                let Some(citation) = Citation::read(piece, optional) else {
                    continue;
                };
                let reading = Reading {
                    part: part(citation.book),
                    citation,
                };
                match fixed {
                    None => found.open.push(reading),
                    Some(Office::Morning) => found.morning.push(reading),
                    Some(Office::Evening) => found.evening.push(reading),
                }
            }
        }
    }
    found
}

fn part(book: &str) -> Part {
    const NEW: [&str; 23] = [
        "Acts",
        "Romans",
        "1 Corinthians",
        "2 Corinthians",
        "Galatians",
        "Ephesians",
        "Philippians",
        "Colossians",
        "1 Thessalonians",
        "2 Thessalonians",
        "1 Timothy",
        "2 Timothy",
        "Titus",
        "Philemon",
        "Hebrews",
        "James",
        "1 Peter",
        "2 Peter",
        "1 John",
        "2 John",
        "3 John",
        "Jude",
        "Revelation",
    ];
    if ["Matthew", "Mark", "Luke", "John"].contains(&book) {
        Part::Gospel
    } else if NEW.contains(&book) {
        Part::New
    } else {
        Part::Old
    }
}

/// Shares an ordinary day's three readings between its offices.
///
/// The Prayer Book suggests that the Gospel be read in the evening in Year
/// One and in the morning in Year Two.
fn shared(open: Vec<Reading>, cycle: u8, office: Office) -> Vec<Reading> {
    let evening_part = if cycle == 1 { Part::Gospel } else { Part::New };
    open.into_iter()
        .filter(|reading| (reading.part == evening_part) == (office == Office::Evening))
        .collect()
}

/// What an office of a day appoints.
pub fn appointed(seen: &Observance, office: Office, sharing: Sharing, optional: bool) -> Appointed {
    let key = key(seen, office);
    let Some(row) = row(seen.cycle, &key) else {
        return Appointed::default();
    };
    let column = match office {
        Office::Morning => row.morning,
        Office::Evening => saturday_psalms(seen).unwrap_or(row.evening),
    };
    let mut psalms = psalms(column, optional);
    // Printed in the table as "95 for the Invitatory", always first and only
    // in the morning.
    let whole_venite =
        office == Office::Morning && psalms.len() > 1 && psalms.first() == Some(&Psalm::whole(95));
    if whole_venite {
        psalms.remove(0);
    }
    Appointed {
        psalms,
        whole_venite,
        readings: readings(seen, office, sharing, optional, &row),
    }
}

/// The psalms for a Saturday evening in the days that go by their date, where
/// two notes under the table give the evening before a Sunday its own.
fn saturday_psalms(seen: &Observance) -> Option<&'static str> {
    if seen.day.weekday() != 6 || seen.feast.is_some() || seen.eve.is_some() {
        return None;
    }
    match seen.evening {
        Slot::December(29) => Some("23,27"),
        Slot::January(3 | 4) => Some("136"),
        _ => None,
    }
}

fn readings(
    seen: &Observance,
    office: Office,
    sharing: Sharing,
    optional: bool,
    row: &Row,
) -> Vec<Reading> {
    let Listed {
        mut open,
        morning,
        evening,
    } = listed(row.readings, optional);
    let own = match office {
        Office::Morning => morning.clone(),
        Office::Evening => evening.clone(),
    };
    // Every reading of a day whose evening belongs to the day after is read
    // in the morning, or one of them would never be read at all. The evening
    // has readings of its own.
    let evening_is_apart = key(seen, Office::Morning) != key(seen, Office::Evening);
    if open.is_empty() || evening_is_apart {
        return if own.is_empty() { open } else { own };
    }
    if sharing == Sharing::All {
        open.extend(own);
        return open;
    }
    if morning.is_empty() && evening.is_empty() {
        let mut found = shared(open, seen.cycle, office);
        if sharing == Sharing::Four && office == Office::Evening {
            if let Some(first) = of_the_other_year(seen, optional) {
                found.insert(0, first);
            }
        }
        return found;
    }
    // Good Friday and Holy Saturday, where the table says which office the
    // last readings belong to. The first of the others goes to the morning
    // and any more to the evening.
    let mut found: Vec<Reading> = match office {
        Office::Morning => open.into_iter().take(1).collect(),
        Office::Evening => open.into_iter().skip(1).collect(),
    };
    found.extend(own);
    if office == Office::Evening && sharing == Sharing::Four && found.len() < 2 {
        if let Some(first) = of_the_other_year(seen, optional) {
            found.insert(0, first);
        }
    }
    found
}

/// The Old Testament reading the same day has in the other year.
fn of_the_other_year(seen: &Observance, optional: bool) -> Option<Reading> {
    let other = row(3 - seen.cycle, &seen.evening.key())?;
    listed(other.readings, optional)
        .open
        .into_iter()
        .find(|reading| reading.part == Part::Old)
}
