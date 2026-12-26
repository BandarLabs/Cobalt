//! What a day is called, in the words of the Prayer Book's own Calendar.

use crate::cal::{Day, Observance, Slot};

/// The parts of the year the texts of the office change with.
///
/// Finer than the seasons the calendar prints, because the book gives
/// Ascension Day, Pentecost and Trinity Sunday words of their own.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tide {
    Advent,
    Christmas,
    /// From the Epiphany through the Baptism of Christ.
    Epiphany,
    AfterEpiphany,
    Lent,
    HolyWeek,
    EasterWeek,
    Easter,
    Ascension,
    Pentecost,
    Trinity,
    AfterPentecost,
}

impl Tide {
    pub const fn of(slot: Slot) -> Self {
        match slot {
            Slot::Advent(..) | Slot::ChristmasEve => Self::Advent,
            Slot::ChristmasNight
            | Slot::ChristmasDay
            | Slot::ChristmasSunday(_)
            | Slot::December(_)
            | Slot::January(0..=5)
            | Slot::HolyNameEve => Self::Christmas,
            Slot::EpiphanyEve | Slot::January(_) | Slot::BaptismEve | Slot::Epiphany(1, 0) => {
                Self::Epiphany
            }
            Slot::Epiphany(..) | Slot::LastEpiphany(0..=2) => Self::AfterEpiphany,
            Slot::LastEpiphany(_) | Slot::Lent(..) => Self::Lent,
            Slot::HolyWeek(_) => Self::HolyWeek,
            Slot::EasterWeek(_) => Self::EasterWeek,
            Slot::AscensionEve | Slot::Easter(6, 4..=6) | Slot::Easter(7, _) => Self::Ascension,
            Slot::Easter(..) => Self::Easter,
            Slot::PentecostEve | Slot::Pentecost => Self::Pentecost,
            Slot::TrinityEve | Slot::Trinity => Self::Trinity,
            Slot::Proper(..) => Self::AfterPentecost,
        }
    }

    /// The season as the calendar divides the year.
    pub const fn season(self) -> &'static str {
        match self {
            Self::Advent => "Advent",
            Self::Christmas => "Christmas",
            Self::Epiphany | Self::AfterEpiphany => "Epiphany",
            Self::Lent => "Lent",
            Self::HolyWeek => "Holy Week",
            Self::EasterWeek | Self::Easter | Self::Ascension | Self::Pentecost => "Easter",
            Self::Trinity | Self::AfterPentecost => "After Pentecost",
        }
    }

    /// Whether Alleluia is left out of the opening of the office.
    pub const fn is_lent(self) -> bool {
        matches!(self, Self::Lent | Self::HolyWeek)
    }

    /// From Easter Day through the Day of Pentecost, when Alleluia is added.
    pub const fn is_easter(self) -> bool {
        matches!(
            self,
            Self::EasterWeek | Self::Easter | Self::Ascension | Self::Pentecost
        )
    }
}

const ORDINALS: [&str; 28] = [
    "First",
    "Second",
    "Third",
    "Fourth",
    "Fifth",
    "Sixth",
    "Seventh",
    "Eighth",
    "Ninth",
    "Tenth",
    "Eleventh",
    "Twelfth",
    "Thirteenth",
    "Fourteenth",
    "Fifteenth",
    "Sixteenth",
    "Seventeenth",
    "Eighteenth",
    "Nineteenth",
    "Twentieth",
    "Twenty-first",
    "Twenty-second",
    "Twenty-third",
    "Twenty-fourth",
    "Twenty-fifth",
    "Twenty-sixth",
    "Twenty-seventh",
    "Twenty-eighth",
];

fn ordinal(number: usize) -> &'static str {
    ORDINALS[number.clamp(1, ORDINALS.len()) - 1]
}

/// The title of the day: the feast kept on it, or its place in the season.
pub fn title(seen: &Observance) -> String {
    seen.feast.map_or_else(
        || place_title(seen.day, seen.morning),
        |feast| feast.name.to_owned(),
    )
}

fn place_title(day: Day, slot: Slot) -> String {
    let weekday = day.weekday_name();
    let nth = |week: u8| ordinal(usize::from(week));
    match slot {
        Slot::Advent(week, 0) => format!("{} Sunday of Advent", nth(week)),
        Slot::Advent(week, _) => format!("{weekday}, week of {week} Advent"),
        Slot::ChristmasEve | Slot::ChristmasNight => "Christmas Eve".to_owned(),
        Slot::ChristmasDay => "The Nativity of Our Lord Jesus Christ: Christmas Day".to_owned(),
        Slot::ChristmasSunday(week) => format!("{} Sunday after Christmas Day", nth(week)),
        Slot::January(1) => "The Holy Name of Our Lord Jesus Christ".to_owned(),
        Slot::January(6) => "The Epiphany of Our Lord Jesus Christ".to_owned(),
        Slot::January(7..) => format!("{weekday} after the Epiphany"),
        Slot::December(_) | Slot::January(_) => format!("{weekday} after Christmas Day"),
        Slot::Epiphany(1, 0) => {
            "First Sunday after the Epiphany: The Baptism of Our Lord Jesus Christ".to_owned()
        }
        Slot::Epiphany(week, 0) => format!("{} Sunday after the Epiphany", nth(week)),
        Slot::Epiphany(week, _) => format!("{weekday}, week of {week} Epiphany"),
        Slot::LastEpiphany(0) => "Last Sunday after the Epiphany".to_owned(),
        Slot::LastEpiphany(1 | 2) => format!("{weekday}, week of Last Epiphany"),
        Slot::LastEpiphany(3) => "Ash Wednesday".to_owned(),
        Slot::LastEpiphany(_) => format!("{weekday} after Ash Wednesday"),
        Slot::Lent(week, 0) => format!("{} Sunday in Lent", nth(week)),
        Slot::Lent(week, _) => format!("{weekday}, week of {week} Lent"),
        Slot::HolyWeek(0) => "The Sunday of the Passion: Palm Sunday".to_owned(),
        Slot::HolyWeek(4) => "Maundy Thursday".to_owned(),
        Slot::HolyWeek(5) => "Good Friday".to_owned(),
        Slot::HolyWeek(6) => "Holy Saturday".to_owned(),
        Slot::HolyWeek(_) => format!("{weekday} in Holy Week"),
        Slot::EasterWeek(0) => "The Sunday of the Resurrection: Easter Day".to_owned(),
        Slot::EasterWeek(_) => format!("{weekday} in Easter Week"),
        Slot::ASCENSION_DAY => "Ascension Day".to_owned(),
        Slot::Easter(6, 5 | 6) => format!("{weekday} after Ascension Day"),
        Slot::Easter(7, 0) => "Seventh Sunday of Easter: The Sunday after Ascension Day".to_owned(),
        Slot::Easter(week, 0) => format!("{} Sunday of Easter", nth(week)),
        Slot::Easter(week, _) => format!("{weekday}, week of {week} Easter"),
        Slot::Pentecost => "The Day of Pentecost: Whitsunday".to_owned(),
        Slot::Trinity => "First Sunday after Pentecost: Trinity Sunday".to_owned(),
        Slot::Proper(29, 0) => "Last Sunday after Pentecost".to_owned(),
        Slot::Proper(_, 0) => {
            let pentecost = crate::cal::easter(day.year()).plus(49);
            let week = usize::try_from((day.number() - pentecost.number()) / 7).unwrap_or(1);
            format!("{} Sunday after Pentecost", ordinal(week))
        }
        Slot::Proper(week, _) => format!("{weekday}, week of Proper {week}"),
        // These name an evening, and a day is titled by its morning.
        Slot::HolyNameEve
        | Slot::EpiphanyEve
        | Slot::BaptismEve
        | Slot::AscensionEve
        | Slot::PentecostEve
        | Slot::TrinityEve => weekday.to_owned(),
    }
}

/// What this evening is the eve of, when it has psalms and readings of its
/// own for that reason.
pub fn eve(seen: &Observance) -> Option<String> {
    if let Some(feast) = seen.eve {
        return Some(format!("Eve of {}", in_a_sentence(feast.name)));
    }
    if seen.feast.is_some() {
        return None;
    }
    let of = match seen.evening {
        Slot::ChristmasNight => return Some("Christmas Eve".to_owned()),
        Slot::HolyNameEve => "the Holy Name",
        Slot::EpiphanyEve => "the Epiphany",
        Slot::BaptismEve => "the Baptism of Our Lord",
        Slot::AscensionEve => "the Ascension",
        Slot::PentecostEve => "Pentecost",
        Slot::TrinityEve => "Trinity Sunday",
        _ => return None,
    };
    Some(format!("Eve of {of}"))
}

fn in_a_sentence(name: &str) -> String {
    name.strip_prefix("The ")
        .map_or_else(|| name.to_owned(), |rest| format!("the {rest}"))
}

/// The season, the numbered Proper where there is one, and the year of the
/// lectionary.
pub fn standing(seen: &Observance) -> String {
    let season = Tide::of(seen.morning).season();
    let year = if seen.cycle == 1 {
        "Year One"
    } else {
        "Year Two"
    };
    match seen.morning {
        Slot::Proper(week, _) => format!("{season}, Proper {week}, {year}"),
        _ => format!("{season}, {year}"),
    }
}

/// The days a month's page marks: feasts, and the great days of the seasons
/// that are not ordinary Sundays.
pub fn marked(day: Day) -> Option<String> {
    let seen = crate::cal::observe(day);
    let great = matches!(
        seen.morning,
        Slot::ChristmasDay
            | Slot::January(1 | 6)
            | Slot::LastEpiphany(3)
            | Slot::HolyWeek(0 | 4 | 5)
            | Slot::EasterWeek(0)
            | Slot::ASCENSION_DAY
            | Slot::Pentecost
            | Slot::Trinity
    ) || (seen.morning == Slot::Advent(1, 0));
    (seen.feast.is_some() || great).then(|| title(&seen))
}
