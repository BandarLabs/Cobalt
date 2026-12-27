//! The church calendar: which day a date is, and what is kept on it.
//!
//! Everything here is worked out from the date alone, by the rules printed in
//! the Prayer Book's own Calendar of the Church Year. No table of years is
//! carried, so no year is ever missing from one.

/// The first and last years a date may be chosen in.
///
/// The book itself dates from 1979, and the rule for Easter has been checked
/// to the end of the twenty-second century.
pub const FIRST_YEAR: i32 = 1980;
pub const LAST_YEAR: i32 = 2199;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// A date, held as the number of days since the first of January 1970.
///
/// Counting days is what makes the rest of this file short: almost every rule
/// in the calendar is a number of weeks before or after another day.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Day(i32);

impl Day {
    /// The day with this number, if it falls in the years this app covers.
    pub fn from_number(number: i64) -> Option<Self> {
        let day = Self(i32::try_from(number).ok()?);
        (FIRST_YEAR..=LAST_YEAR)
            .contains(&day.year())
            .then_some(day)
    }

    /// The day with this date, or nothing when no such day exists.
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        if !(FIRST_YEAR..=LAST_YEAR).contains(&year) || !(1..=12).contains(&month) || day == 0 {
            return None;
        }
        let found = Self::on(year, month, day);
        (found.date() == (year, month, day)).then_some(found)
    }

    /// The same without the checks, for dates the rules themselves name.
    ///
    /// The year is counted from March, so that the leap day comes last and
    /// every month before it has the same length in every year.
    fn on(year: i32, month: u8, day: u8) -> Self {
        let month = i32::from(month);
        let year = if month <= 2 { year - 1 } else { year };
        let era = year.div_euclid(400);
        let of_era = year.rem_euclid(400);
        let from_march = (month + 9) % 12;
        let of_year = (153 * from_march + 2) / 5 + i32::from(day) - 1;
        Self(era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468)
    }

    pub const fn number(self) -> i32 {
        self.0
    }

    pub fn date(self) -> (i32, u8, u8) {
        let shifted = self.0 + 719_468;
        let era = shifted.div_euclid(146_097);
        let of_era = shifted.rem_euclid(146_097);
        let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year + year / 4 - year / 100);
        let from_march = (5 * of_year + 2) / 153;
        let day = of_year - (153 * from_march + 2) / 5 + 1;
        let month = if from_march < 10 {
            from_march + 3
        } else {
            from_march - 9
        };
        let year = year + era * 400 + i32::from(month <= 2);
        (
            year,
            u8::try_from(month).unwrap_or(1),
            u8::try_from(day).unwrap_or(1),
        )
    }

    pub fn year(self) -> i32 {
        self.date().0
    }

    /// The day of the week, with Sunday as nought.
    pub fn weekday(self) -> u8 {
        // The first of January 1970 was a Thursday.
        u8::try_from((self.0 + 4).rem_euclid(7)).unwrap_or(0)
    }

    pub fn weekday_name(self) -> &'static str {
        WEEKDAYS[usize::from(self.weekday())]
    }

    pub const fn plus(self, days: i32) -> Self {
        Self(self.0 + days)
    }

    /// The day some days away, stopping at the ends of the years covered.
    pub fn moved(self, days: i32) -> Self {
        Self::from_number(i64::from(self.0) + i64::from(days)).unwrap_or(self)
    }

    /// "Monday, December 21, 2026", written the way the book's own country
    /// writes a date.
    pub fn in_full(self) -> String {
        let (year, month, day) = self.date();
        format!(
            "{}, {} {day}, {year}",
            self.weekday_name(),
            month_name(month)
        )
    }
}

pub fn month_name(month: u8) -> &'static str {
    MONTHS[usize::from(month.clamp(1, 12)) - 1]
}

/// Easter Day, by the usual arithmetic for the Gregorian calendar.
pub fn easter(year: i32) -> Day {
    let golden = year % 19;
    let (century, rest) = (year / 100, year % 100);
    let (leaps, spare) = (century / 4, century % 4);
    let correction = (century - (century + 8) / 25 + 1) / 3;
    let moon = (19 * golden + century - leaps - correction + 15) % 30;
    let week = (32 + 2 * spare + 2 * (rest / 4) - moon - rest % 4) % 7;
    let late = (golden + 11 * moon + 22 * week) / 451;
    // Days after the last of February, so that March and April are one run.
    let after = moon + week - 7 * late + 22;
    Day::on(year, 3, 1).plus(after - 1)
}

/// The First Sunday of Advent: the fourth Sunday before Christmas Day.
pub fn advent(year: i32) -> Day {
    let eve = Day::on(year, 12, 24);
    eve.plus(-i32::from(eve.weekday()) - 21)
}

/// The Sunday on or after a day.
fn sunday_from(day: Day) -> Day {
    day.plus((7 - i32::from(day.weekday())) % 7)
}

/// A feast that has its own psalms and readings in the table of Holy Days.
#[derive(Debug, Eq, PartialEq)]
pub struct Feast {
    /// What its lines are filed under in the tables.
    pub key: &'static str,
    pub name: &'static str,
    month: u8,
    day: u8,
    /// Whether it is kept when it falls on a Sunday. Every other feast gives
    /// way and moves into the week.
    keeps_sunday: bool,
    /// Whether the table gives psalms and readings for the evening before.
    has_eve: bool,
    /// Whether it honours a saint, which decides the opening sentence and the
    /// antiphon.
    pub saint: bool,
}

const fn saint(key: &'static str, name: &'static str, month: u8, day: u8) -> Feast {
    Feast {
        key,
        name,
        month,
        day,
        keeps_sunday: false,
        has_eve: false,
        saint: true,
    }
}

const fn feast(
    key: &'static str,
    name: &'static str,
    month: u8,
    day: u8,
    keeps_sunday: bool,
    has_eve: bool,
) -> Feast {
    Feast {
        key,
        name,
        month,
        day,
        keeps_sunday,
        has_eve,
        saint: false,
    }
}

/// The feasts appointed on fixed days, in the order of the calendar year.
static FIXED: [Feast; 27] = [
    saint(
        "peterconf",
        "The Confession of Saint Peter the Apostle",
        1,
        18,
    ),
    saint(
        "paulconv",
        "The Conversion of Saint Paul the Apostle",
        1,
        25,
    ),
    feast(
        "present",
        "The Presentation of Our Lord Jesus Christ in the Temple",
        2,
        2,
        true,
        true,
    ),
    saint("matthias", "Saint Matthias the Apostle", 2, 24),
    saint("joseph", "Saint Joseph", 3, 19),
    feast(
        "annun",
        "The Annunciation of Our Lord Jesus Christ to the Blessed Virgin Mary",
        3,
        25,
        false,
        true,
    ),
    saint("mark", "Saint Mark the Evangelist", 4, 25),
    saint("philip", "Saint Philip and Saint James, Apostles", 5, 1),
    feast(
        "visit",
        "The Visitation of the Blessed Virgin Mary",
        5,
        31,
        false,
        true,
    ),
    saint("barnabas", "Saint Barnabas the Apostle", 6, 11),
    Feast {
        has_eve: true,
        ..saint("baptist", "The Nativity of Saint John the Baptist", 6, 24)
    },
    saint("peterpaul", "Saint Peter and Saint Paul, Apostles", 6, 29),
    feast("independence", "Independence Day", 7, 4, false, false),
    saint("magdalene", "Saint Mary Magdalene", 7, 22),
    saint("james", "Saint James the Apostle", 7, 25),
    feast(
        "transfig",
        "The Transfiguration of Our Lord Jesus Christ",
        8,
        6,
        true,
        true,
    ),
    saint(
        "mary",
        "Saint Mary the Virgin, Mother of Our Lord Jesus Christ",
        8,
        15,
    ),
    saint("barthol", "Saint Bartholomew the Apostle", 8, 24),
    feast("cross", "Holy Cross Day", 9, 14, false, true),
    saint("matthew", "Saint Matthew, Apostle and Evangelist", 9, 21),
    saint("michael", "Saint Michael and All Angels", 9, 29),
    saint("luke", "Saint Luke the Evangelist", 10, 18),
    saint(
        "jamesj",
        "Saint James of Jerusalem, Brother of Our Lord Jesus Christ, and Martyr",
        10,
        23,
    ),
    saint("simon", "Saint Simon and Saint Jude, Apostles", 10, 28),
    Feast {
        keeps_sunday: true,
        has_eve: true,
        ..saint("saints", "All Saints\u{2019} Day", 11, 1)
    },
    saint("andrew", "Saint Andrew the Apostle", 11, 30),
    saint("thomas", "Saint Thomas the Apostle", 12, 21),
];

/// The three days after Christmas, which move together.
static AFTER_CHRISTMAS: [Feast; 3] = [
    saint("stephen", "Saint Stephen, Deacon and Martyr", 12, 26),
    saint("john", "Saint John, Apostle and Evangelist", 12, 27),
    saint("innocents", "The Holy Innocents", 12, 28),
];

static THANKSGIVING: Feast = feast("thanks", "Thanksgiving Day", 11, 0, false, false);

/// Every feast of a year on the day it is kept, moved where the rules move
/// it, in order of date.
///
/// Feasts are not observed in Holy Week or Easter Week, and most of them give
/// way to a Sunday, to Ash Wednesday and to Ascension Day. Those that keep
/// their own day are set down first, so that a displaced feast looks for an
/// open day and never pushes another along. The displaced ones follow in the
/// order they fell.
pub fn feasts(year: i32) -> Vec<(Day, &'static Feast)> {
    let easter = easter(year);
    let (palm, low) = (easter.plus(-7), easter.plus(7));
    let (ash, ascension) = (easter.plus(-46), easter.plus(39));
    let mut kept: Vec<(Day, &'static Feast)> = Vec::with_capacity(32);
    let mut displaced = Vec::new();
    for feast in &FIXED {
        let day = Day::on(year, feast.month, feast.day);
        let gives_way =
            (palm..=low).contains(&day) || day.weekday() == 0 || day == ash || day == ascension;
        if gives_way && !feast.keeps_sunday {
            displaced.push((day, feast));
        } else {
            kept.push((day, feast));
        }
    }
    for (mut day, feast) in displaced {
        if (palm..=low).contains(&day) {
            day = low.plus(1);
        }
        while day.weekday() == 0
            || day == ash
            || day == ascension
            || kept.iter().any(|(taken, _)| *taken == day)
        {
            day = day.plus(1);
        }
        kept.push((day, feast));
    }
    // The fourth Thursday of November.
    let november = Day::on(year, 11, 1);
    let first = november.plus((4 - i32::from(november.weekday())).rem_euclid(7));
    kept.push((first.plus(21), &THANKSGIVING));
    // A Sunday among the three days after Christmas is kept as the First
    // Sunday after Christmas Day, and what is left of the three moves on by
    // a day.
    let mut moved = 0;
    for feast in &AFTER_CHRISTMAS {
        let day = Day::on(year, feast.month, feast.day);
        if day.weekday() == 0 {
            moved = 1;
        }
        kept.push((day.plus(moved), feast));
    }
    kept.sort_by_key(|(day, _)| *day);
    kept
}

/// A day's place in the seasons, which is where the lectionary keeps its
/// psalms and readings. The second number of a pair is the day of the week.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Slot {
    Advent(u8, u8),
    ChristmasEve,
    ChristmasDay,
    /// The First or Second Sunday after Christmas Day.
    ChristmasSunday(u8),
    /// A day between Christmas and the Epiphany that goes by its date.
    December(u8),
    January(u8),
    Epiphany(u8, u8),
    LastEpiphany(u8),
    Lent(u8, u8),
    HolyWeek(u8),
    EasterWeek(u8),
    Easter(u8, u8),
    Pentecost,
    Trinity,
    Proper(u8, u8),
    /// The evenings before a great day, which have psalms and readings of
    /// their own.
    ChristmasNight,
    HolyNameEve,
    EpiphanyEve,
    BaptismEve,
    AscensionEve,
    PentecostEve,
    TrinityEve,
}

impl Slot {
    /// What the lectionary table files this day under.
    pub fn key(self) -> String {
        match self {
            Self::Advent(week, day) => format!("a{week}.{day}"),
            Self::ChristmasEve => "d1224".to_owned(),
            Self::ChristmasDay => "d1225".to_owned(),
            Self::ChristmasSunday(week) => format!("x{week}"),
            Self::December(day) => format!("d12{day:02}"),
            Self::January(day) => format!("d01{day:02}"),
            Self::Epiphany(week, day) => format!("e{week}.{day}"),
            Self::LastEpiphany(day) => format!("el.{day}"),
            Self::Lent(week, day) => format!("l{week}.{day}"),
            Self::HolyWeek(day) => format!("h.{day}"),
            Self::EasterWeek(day) => format!("k.{day}"),
            Self::Easter(week, day) => format!("s{week}.{day}"),
            Self::Pentecost => "pen".to_owned(),
            Self::Trinity => "tri".to_owned(),
            Self::Proper(week, day) => format!("p{week}.{day}"),
            Self::ChristmasNight => "d1224e".to_owned(),
            Self::HolyNameEve => "d1231e".to_owned(),
            Self::EpiphanyEve => "d0105e".to_owned(),
            Self::BaptismEve => "e1e".to_owned(),
            Self::AscensionEve => "asce".to_owned(),
            Self::PentecostEve => "pene".to_owned(),
            Self::TrinityEve => "trie".to_owned(),
        }
    }

    pub const ASCENSION_DAY: Self = Self::Easter(6, 4);
}

/// Everything the calendar says about one date.
#[derive(Clone, Copy, Debug)]
pub struct Observance {
    pub day: Day,
    /// One in the years whose Advent opens Year One of the lectionary, two in
    /// the others.
    pub cycle: u8,
    pub morning: Slot,
    pub evening: Slot,
    /// The feast kept today, which has its own psalms and readings at both
    /// offices.
    pub feast: Option<&'static Feast>,
    /// The feast whose eve this evening is.
    pub eve: Option<&'static Feast>,
}

/// The numbered Proper of a week after Pentecost.
///
/// Each Proper belongs to the Sunday closest to a printed date. The first is
/// the one closest to May 11, and the rest follow a week apart.
fn proper(sunday: Day) -> u8 {
    let start = Day::on(sunday.year(), 5, 11);
    let weeks = (sunday.0 - start.0 + 3).div_euclid(7) + 1;
    u8::try_from(weeks.clamp(1, 29)).unwrap_or(1)
}

fn weeks_since(day: Day, start: Day) -> u8 {
    u8::try_from((day.0 - start.0).div_euclid(7) + 1).unwrap_or(1)
}

fn december(day: Day, date: u8) -> (Slot, Option<Slot>) {
    let weekday = day.weekday();
    match date {
        // The Fourth Sunday of Advent can fall on Christmas Eve, and is
        // still that Sunday until the evening.
        24 if weekday == 0 => (Slot::Advent(4, 0), Some(Slot::ChristmasNight)),
        24 => (Slot::ChristmasEve, Some(Slot::ChristmasNight)),
        25 => (Slot::ChristmasDay, None),
        _ => {
            let morning = if weekday == 0 {
                Slot::ChristmasSunday(1)
            } else {
                // The three feasts after Christmas lie over the days before
                // the twenty-ninth, so these lines are never read then.
                Slot::December(date.max(29))
            };
            (morning, (date == 31).then_some(Slot::HolyNameEve))
        }
    }
}

fn january(day: Day, date: u8) -> (Slot, Option<Slot>) {
    let weekday = day.weekday();
    let morning = if weekday == 0 && (2..=5).contains(&date) {
        Slot::ChristmasSunday(2)
    } else {
        Slot::January(date)
    };
    let evening = if date == 5 {
        Some(Slot::EpiphanyEve)
    } else {
        (date > 6 && weekday == 6).then_some(Slot::BaptismEve)
    };
    (morning, evening)
}

/// The day's place in the seasons, and the evening's where it differs.
fn place(day: Day) -> (Slot, Option<Slot>) {
    let (year, month, date) = day.date();
    let weekday = day.weekday();
    let advent = advent(year);
    if day >= advent {
        if month == 12 && date >= 24 {
            return december(day, date);
        }
        return (Slot::Advent(weeks_since(day, advent), weekday), None);
    }
    let baptism = sunday_from(Day::on(year, 1, 7));
    if day < baptism {
        return january(day, date);
    }
    let easter = easter(year);
    let ash = easter.plus(-46);
    let pentecost = easter.plus(49);
    if day < ash.plus(-3) {
        return (Slot::Epiphany(weeks_since(day, baptism), weekday), None);
    }
    if day < ash.plus(4) {
        return (Slot::LastEpiphany(weekday), None);
    }
    if day < easter.plus(-7) {
        return (Slot::Lent(weeks_since(day, ash.plus(4)), weekday), None);
    }
    if day < easter {
        return (Slot::HolyWeek(weekday), None);
    }
    if day < easter.plus(7) {
        return (Slot::EasterWeek(weekday), None);
    }
    if day < pentecost {
        let evening = if day == easter.plus(38) {
            Some(Slot::AscensionEve)
        } else {
            (day == pentecost.plus(-1)).then_some(Slot::PentecostEve)
        };
        return (Slot::Easter(weeks_since(day, easter), weekday), evening);
    }
    if day == pentecost {
        return (Slot::Pentecost, None);
    }
    if day == pentecost.plus(7) {
        return (Slot::Trinity, None);
    }
    let sunday = day.plus(-i32::from(weekday));
    (
        Slot::Proper(proper(sunday), weekday),
        (day == pentecost.plus(6)).then_some(Slot::TrinityEve),
    )
}

/// What is kept on a date.
pub fn observe(day: Day) -> Observance {
    let year = day.year();
    // Year One begins on the First Sunday of Advent before an odd year.
    let church_year = if day >= advent(year) { year + 1 } else { year };
    let (morning, evening) = place(day);
    let kept = feasts(year);
    let on = |wanted: Day| {
        kept.iter()
            .find(|(day, _)| *day == wanted)
            .map(|(_, feast)| *feast)
    };
    let feast = on(day);
    let eve = on(day.plus(1)).filter(|next| {
        next.has_eve
            && feast.is_none()
            // A feast that would give way to a Sunday does not take its
            // evening either, and Ascension Day keeps its own evening.
            && (day.weekday() != 0 || next.keeps_sunday)
            && morning != Slot::ASCENSION_DAY
    });
    Observance {
        day,
        cycle: if church_year % 2 == 0 { 2 } else { 1 },
        morning,
        evening: evening.unwrap_or(morning),
        feast,
        eve,
    }
}
