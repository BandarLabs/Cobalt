//! What the app remembers between openings.
//!
//! Three small records: the calendars, the settings and the place the owner
//! was at. The timetables have their own, in `timetable::keep`. Each is lines
//! of text. A line nobody can read is left out rather than taking the rest
//! down with it, and a field missing from the end of a line, as from an older
//! version, gets its usual value.

use crate::link::{self, Secret};
use crate::words::drawable;
use kobo_ics::Day;

pub const CALENDARS: &str = "calendars-v1";
pub const SETTINGS: &str = "settings-v1";
pub const PLACE: &str = "place-v1";

/// More calendars than this do not fit a week in a way anyone could read.
pub const MOST: usize = 12;

/// Where a calendar comes from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Origin {
    /// Asked for again as time goes by.
    Link(Secret),
    /// A calendar file sent from the computer, under this title.
    File(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Source {
    pub id: u32,
    /// The name the owner gave it, or nothing.
    pub name: String,
    /// The name the calendar gives itself.
    pub own_name: String,
    pub origin: Origin,
    pub shown: bool,
    /// When the copy on the reader was made, in milliseconds since 1970.
    pub copied: Option<u64>,
    /// Which of its two files on the shelf holds the copy.
    pub slot: Option<u8>,
    /// A mark of what is in the copy, to tell whether a new one differs.
    pub mark: u64,
}

impl Source {
    pub fn title(&self) -> String {
        for name in [&self.name, &self.own_name] {
            if !name.is_empty() {
                return drawable(name);
            }
        }
        match &self.origin {
            Origin::File(title) if !title.is_empty() => drawable(title),
            _ => format!("Calendar {}", self.id),
        }
    }

    /// The name of a file for this calendar. It is made from a number and
    /// never from the link, because a list of files is easily seen.
    pub fn file(&self, slot: u8) -> String {
        file_name(self.id, slot)
    }

    pub const fn is_linked(&self) -> bool {
        matches!(self.origin, Origin::Link(_))
    }
}

pub fn file_name(id: u32, slot: u8) -> String {
    format!("cal-{id}-{slot}.ics")
}

/// The calendars, in the order they were added.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Book {
    pub sources: Vec<Source>,
    /// The number the last calendar was given. Numbers are not used twice, so
    /// a file left over from a removed calendar is never taken for another's.
    last_id: u32,
}

impl Book {
    pub fn find(&self, id: u32) -> Option<&Source> {
        self.sources.iter().find(|source| source.id == id)
    }

    pub fn find_mut(&mut self, id: u32) -> Option<&mut Source> {
        self.sources.iter_mut().find(|source| source.id == id)
    }

    pub fn is_full(&self) -> bool {
        self.sources.len() >= MOST
    }

    /// Adds a calendar unless the list is full.
    pub fn add(&mut self, name: String, origin: Origin) -> Option<u32> {
        if self.is_full() {
            return None;
        }
        self.last_id = self.last_id.wrapping_add(1).max(1);
        self.sources.push(Source {
            id: self.last_id,
            name,
            own_name: String::new(),
            origin,
            shown: true,
            copied: None,
            slot: None,
            mark: 0,
        });
        Some(self.last_id)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut text = format!("calendars\t{}\n", self.last_id);
        for source in &self.sources {
            let (kind, from) = match &source.origin {
                Origin::Link(link) => ("link", link.expose().to_owned()),
                Origin::File(title) => ("file", field(title)),
            };
            let copied = source.copied.map_or_else(String::new, |at| at.to_string());
            let slot = source
                .slot
                .map_or_else(String::new, |slot| slot.to_string());
            text.push_str(&format!(
                "{}\t{kind}\t{from}\t{}\t{}\t{}\t{copied}\t{slot}\t{:x}\n",
                source.id,
                u8::from(source.shown),
                field(&source.name),
                field(&source.own_name),
                source.mark,
            ));
        }
        text.into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Self {
        let text = String::from_utf8_lossy(bytes);
        let mut lines = text.lines();
        let mut book = Self::default();
        let Some(last) = lines
            .next()
            .and_then(|line| line.strip_prefix("calendars\t"))
        else {
            return book;
        };
        book.last_id = last.trim().parse().unwrap_or(0);
        for line in lines {
            if book.is_full() {
                break;
            }
            if let Some(source) = source(line) {
                if book.find(source.id).is_none() {
                    book.last_id = book.last_id.max(source.id);
                    book.sources.push(source);
                }
            }
        }
        book
    }
}

/// Text that can stand in a line of the record without ending it.
fn field(text: &str) -> String {
    text.chars()
        .map(|letter| if letter.is_control() { ' ' } else { letter })
        .collect()
}

fn source(line: &str) -> Option<Source> {
    let mut fields = line.split('\t');
    let id = fields.next()?.parse().ok()?;
    let kind = fields.next()?;
    let from = fields.next()?;
    let origin = match kind {
        "link" => Origin::Link(Secret::read(from).ok()?),
        "file" => Origin::File(from.to_owned()),
        _ => return None,
    };
    let mut next = || fields.next().unwrap_or_default();
    Some(Source {
        id,
        origin,
        shown: next() != "0",
        name: link::name(next()),
        own_name: link::name(next()),
        copied: next().parse().ok(),
        slot: next().parse().ok().filter(|slot| *slot < 2),
        mark: u64::from_str_radix(next(), 16).unwrap_or(0),
    })
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Settings {
    /// Weeks begin on Sunday instead of Monday.
    pub sunday: bool,
    /// Times on a 12-hour clock.
    pub twelve: bool,
    /// The page is kept on show like a calendar on a wall.
    pub stay: bool,
}

impl Settings {
    /// The first day of a week, as the calendar crate counts days.
    pub const fn first_weekday(self) -> u8 {
        if self.sunday {
            6
        } else {
            0
        }
    }

    pub fn encode(self) -> Vec<u8> {
        let on = u8::from;
        format!(
            "sunday={}\ntwelve={}\nstay={}\n",
            on(self.sunday),
            on(self.twelve),
            on(self.stay)
        )
        .into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Self {
        let mut settings = Self::default();
        for line in String::from_utf8_lossy(bytes).lines() {
            let on = line.ends_with("=1");
            match line.split('=').next() {
                Some("sunday") => settings.sunday = on,
                Some("twelve") => settings.twelve = on,
                Some("stay") => settings.stay = on,
                _ => {}
            }
        }
        settings
    }
}

/// The pages named in the bar at the foot of the screen.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Tab {
    #[default]
    Day,
    Week,
    Month,
    Timetable,
    Calendars,
}

impl Tab {
    pub const ALL: [Self; 5] = [
        Self::Day,
        Self::Week,
        Self::Month,
        Self::Timetable,
        Self::Calendars,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Day => "today",
            Self::Week => "week",
            Self::Month => "month",
            Self::Timetable => "timetable",
            Self::Calendars => "calendars",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Day => "Today",
            Self::Week => "Week",
            Self::Month => "Month",
            Self::Timetable => "Timetable",
            Self::Calendars => "Calendars",
        }
    }
}

/// Where the owner is.
///
/// A page that shows the present is remembered as that and not by its date, so
/// opening the app the next morning shows the new day.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Place {
    pub tab: Tab,
    /// The day the page is about, if it is not today.
    pub anchor: Option<Day>,
    /// The day opened from a week or a month.
    pub opened: Option<Day>,
    /// The page of a long day, or of a long list.
    pub page: usize,
    /// The event opened on that day, by its position in the day.
    pub event: Option<usize>,
}

impl Place {
    pub fn encode(self) -> Vec<u8> {
        let day = |day: Option<Day>| day.map_or_else(String::new, |day| day.number().to_string());
        let event = self.event.map_or_else(String::new, |at| at.to_string());
        format!(
            "{}\t{}\t{}\t{}\t{event}",
            self.tab.name(),
            day(self.anchor),
            day(self.opened),
            self.page,
        )
        .into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Self {
        let text = String::from_utf8_lossy(bytes);
        let mut fields = text.trim_end().split('\t');
        let tab = fields.next().unwrap_or_default();
        let Some(tab) = Tab::ALL.into_iter().find(|known| known.name() == tab) else {
            return Self::default();
        };
        let mut next = || fields.next().unwrap_or_default();
        let day = |field: &str| {
            let number: i64 = field.parse().ok()?;
            // A damaged number must not send the owner to the year 9000.
            (0..=80_000)
                .contains(&number)
                .then(|| Day::from_number(number))
        };
        Self {
            tab,
            anchor: day(next()),
            opened: day(next()),
            page: next().parse().unwrap_or(0),
            event: next().parse().ok(),
        }
    }
}

/// A mark of what a calendar file says, without the line that only says when
/// it was asked for. Servers write that line anew each time, and the reader
/// need not store the same calendar twenty times a day because of it.
pub fn mark(text: &[u8]) -> u64 {
    let mut mark = 0xcbf2_9ce4_8422_2325_u64;
    for line in text.split(|byte| *byte == b'\n') {
        if line.starts_with(b"DTSTAMP") {
            continue;
        }
        for byte in line {
            mark = (mark ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
        mark = mark.wrapping_mul(0x0100_0000_01b3);
    }
    mark
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(address: &str) -> Origin {
        Origin::Link(Secret::read(address).expect("a link"))
    }

    fn book() -> Book {
        let mut book = Book::default();
        book.add("Family".to_owned(), link("https://a.example/one"));
        book.add(String::new(), Origin::File("School\tterms".to_owned()));
        let family = &mut book.sources[0];
        family.own_name = "home@a.example".to_owned();
        family.copied = Some(1_798_000_000_000);
        family.slot = Some(1);
        family.mark = 0xabc;
        book.sources[1].shown = false;
        book
    }

    #[test]
    fn the_calendars_come_back_as_they_were_kept() {
        let mut kept = book();
        let read = Book::decode(&kept.encode());
        // A tab in a file's title would end the field, so it is kept as a space.
        kept.sources[1].origin = Origin::File("School terms".to_owned());
        assert_eq!(read, kept);
    }

    #[test]
    fn a_record_without_the_later_fields_is_still_read() {
        let read = Book::decode(b"calendars\t2\n1\tlink\thttps://a.example/one\n2\tfile\tTerms\t0");
        assert_eq!(read.sources.len(), 2);
        assert!(read.sources[0].shown);
        assert_eq!(read.sources[0].slot, None);
        assert!(!read.sources[1].shown);
        assert_eq!(read.sources[1].title(), "Terms");
    }

    #[test]
    fn a_damaged_line_costs_only_its_own_calendar() {
        let read = Book::decode(
            b"calendars\tx\n1\tlink\tnot a link\t1\n\xff\xfe\n7\tfile\tKept\t1\t\t\t\t9\tzz\n7\tfile\tTwice",
        );
        assert_eq!(read.sources.len(), 1);
        assert_eq!(read.sources[0].title(), "Kept");
        assert_eq!(read.sources[0].slot, None);
        let mut read = read;
        assert_eq!(
            read.add(String::new(), Origin::File(String::new())),
            Some(8)
        );
        assert_eq!(Book::decode(b""), Book::default());
        assert_eq!(Book::decode(b"something else"), Book::default());
    }

    #[test]
    fn a_number_is_not_given_to_a_second_calendar() {
        let mut book = book();
        book.sources.clear();
        let mut book = Book::decode(&book.encode());
        assert_eq!(
            book.add(String::new(), Origin::File(String::new())),
            Some(3)
        );
    }

    #[test]
    fn a_calendar_is_called_by_the_best_name_there_is() {
        let mut book = book();
        assert_eq!(book.sources[0].title(), "Family");
        book.sources[0].name.clear();
        assert_eq!(book.sources[0].title(), "home@a.example");
        book.sources[0].own_name.clear();
        assert_eq!(book.sources[0].title(), "Calendar 1");
    }

    #[test]
    fn nothing_printed_or_named_on_the_shelf_gives_a_link_away() {
        let book = book();
        assert!(!format!("{book:?}").contains("a.example/one"));
        assert_eq!(book.sources[0].file(1), "cal-1-1.ics");
    }

    #[test]
    fn settings_and_place_come_back_as_they_were_kept() {
        let settings = Settings {
            sunday: true,
            twelve: false,
            stay: true,
        };
        assert_eq!(Settings::decode(&settings.encode()), settings);
        assert_eq!(Settings::decode(b"sunday=1\nlater=3"), {
            Settings {
                sunday: true,
                ..Settings::default()
            }
        });
        let place = Place {
            tab: Tab::Month,
            anchor: Day::new(2026, 11, 3),
            opened: Day::new(2026, 11, 9),
            page: 2,
            event: Some(4),
        };
        assert_eq!(Place::decode(&place.encode()), place);
        assert_eq!(Place::decode(&Place::default().encode()), Place::default());
        for damaged in [&b""[..], b"\xff", b"elsewhere\t1", b"\t\t\t"] {
            assert_eq!(Place::decode(damaged), Place::default());
        }
        assert_eq!(Place::decode(b"week\t99999999").anchor, None);
    }

    #[test]
    fn only_the_time_of_asking_leaves_a_calendars_mark_alone() {
        let one = b"BEGIN:VEVENT\nDTSTAMP:20261225T070000Z\nSUMMARY:Tea\n";
        let two = b"BEGIN:VEVENT\nDTSTAMP:20261225T080000Z\nSUMMARY:Tea\n";
        let three = b"BEGIN:VEVENT\nDTSTAMP:20261225T080000Z\nSUMMARY:Cake\n";
        assert_eq!(mark(one), mark(two));
        assert_ne!(mark(two), mark(three));
    }
}
