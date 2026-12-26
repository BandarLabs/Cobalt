//! What the app remembers: how the office is said, and where the reader was.
//!
//! Plain lines of a word and a value. A line that cannot be understood costs
//! that one setting, not the rest, and a line a later version adds is passed
//! over by this one.

use crate::cal::Day;
use crate::lectionary::{Office, Sharing};
use kobo_read::Memory;
use std::fmt::Write;

/// The choices the Prayer Book leaves open, as this reader has made them.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Settings {
    pub sharing: Sharing,
    /// Whether the psalms and verses the table marks as optional are said.
    pub optional: bool,
    /// Whether the readings carry verse numbers.
    pub numbers: bool,
    pub confession: bool,
    /// Whether the absolution is worded for a priest.
    pub priest: bool,
    pub contemporary: bool,
    pub second_suffrages: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            sharing: Sharing::Three,
            optional: false,
            numbers: true,
            confession: true,
            priest: false,
            contemporary: false,
            second_suffrages: false,
        }
    }
}

/// The screen last looked at.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Place {
    #[default]
    Today,
    Office(Office),
    Calendar,
    Settings,
}

/// Everything kept.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    pub settings: Settings,
    /// The date the clock gave when this was written. On a later date the
    /// app opens on that day instead of the one left open.
    pub clock: Option<Day>,
    /// The day being shown.
    pub day: Option<Day>,
    pub place: Place,
    /// The day an office was last read on.
    pub read: Option<Day>,
    /// Where each office of that day was left, morning first.
    pub offices: [Option<Memory>; 2],
}

fn flag(value: bool) -> char {
    if value {
        '1'
    } else {
        '0'
    }
}

impl Kept {
    pub fn encode(&self) -> Vec<u8> {
        let mut text = String::from("office 1\n");
        let settings = &self.settings;
        let _ = writeln!(text, "readings {}", settings.sharing.name());
        for (name, value) in [
            ("optional", settings.optional),
            ("numbers", settings.numbers),
            ("confession", settings.confession),
            ("priest", settings.priest),
            ("contemporary", settings.contemporary),
            ("suffrages-b", settings.second_suffrages),
        ] {
            let _ = writeln!(text, "{name} {}", flag(value));
        }
        if let Some(clock) = self.clock {
            let _ = writeln!(text, "clock {}", clock.number());
        }
        if let Some(day) = self.day {
            let _ = writeln!(text, "day {}", day.number());
        }
        if let Some(read) = self.read {
            let _ = writeln!(text, "read {}", read.number());
        }
        let place = match self.place {
            Place::Today => "today",
            Place::Office(office) => office.name(),
            Place::Calendar => "calendar",
            Place::Settings => "settings",
        };
        let _ = writeln!(text, "place {place}");
        for (office, memory) in Office::BOTH.into_iter().zip(&self.offices) {
            let Some(memory) = memory else {
                continue;
            };
            for line in String::from_utf8_lossy(&memory.encode()).lines() {
                let _ = writeln!(text, "{} {line}", office.name());
            }
        }
        text.into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Self {
        let mut kept = Self::default();
        let mut memories = [String::new(), String::new()];
        for line in String::from_utf8_lossy(bytes).lines() {
            let Some((name, value)) = line.split_once(' ') else {
                continue;
            };
            let settings = &mut kept.settings;
            let day = || value.parse().ok().and_then(Day::from_number);
            match name {
                "readings" => {
                    if let Some(sharing) = Sharing::ALL
                        .into_iter()
                        .find(|sharing| sharing.name() == value)
                    {
                        settings.sharing = sharing;
                    }
                }
                "optional" => set(&mut settings.optional, value),
                "numbers" => set(&mut settings.numbers, value),
                "confession" => set(&mut settings.confession, value),
                "priest" => set(&mut settings.priest, value),
                "contemporary" => set(&mut settings.contemporary, value),
                "suffrages-b" => set(&mut settings.second_suffrages, value),
                "clock" => kept.clock = day(),
                "day" => kept.day = day(),
                "read" => kept.read = day(),
                "place" => {
                    kept.place = match value {
                        "morning" => Place::Office(Office::Morning),
                        "evening" => Place::Office(Office::Evening),
                        "calendar" => Place::Calendar,
                        "settings" => Place::Settings,
                        _ => Place::Today,
                    }
                }
                "morning" => add(&mut memories[0], value),
                "evening" => add(&mut memories[1], value),
                _ => {}
            }
        }
        for (slot, lines) in kept.offices.iter_mut().zip(&memories) {
            if !lines.is_empty() {
                *slot = Some(Memory::decode(lines.as_bytes()));
            }
        }
        kept
    }
}

/// Takes a switch's value if it is one, and leaves the setting alone if not.
fn set(setting: &mut bool, value: &str) {
    match value {
        "1" => *setting = true,
        "0" => *setting = false,
        _ => {}
    }
}

fn add(lines: &mut String, line: &str) {
    lines.push_str(line);
    lines.push('\n');
}
