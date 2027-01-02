//! The board itself: what it says, and how that is set on the panel.

use crate::big::{Block, Faces, Line, Weight};
use crate::notes::{self, Manner, Note, Shown};
use crate::settings::Settings;
use crate::time;
use kobo_ics::{Day, Moment};
use kobo_sdk::clock::reader_time_format;

/// The first year a reader with this app can be in. A reader whose battery ran
/// flat starts again years before it.
const FIRST_YEAR: i32 = 2026;

/// Everything the board says at one moment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Face {
    pub day: String,
    pub part: String,
    pub date: String,
    pub clock: Option<String>,
    pub notes: Vec<Shown>,
}

pub fn manner(settings: &Settings) -> Manner {
    Manner {
        parts: settings.parts,
        clock: reader_time_format(),
        tomorrow: settings.tomorrow,
    }
}

/// How many notes there is room for.
pub const fn most_notes(sideways: bool) -> usize {
    if sideways {
        2
    } else {
        3
    }
}

/// What the board says now, or nothing while the reader does not know the day.
///
/// A wrong day is worse than none for the person this is for, so a clock that
/// has plainly been reset is never read out.
pub fn face(now: Moment, notes: &[Note], settings: &Settings) -> Option<Face> {
    if now.day.year < FIRST_YEAR {
        return None;
    }
    let part = settings.parts.at(now.minute);
    // Somebody awake at two in the morning is in the night of the day they
    // went to bed on. The name changes with the morning unless the settings
    // ask for midnight.
    let day = if !settings.at_midnight && now.minute < settings.parts.morning {
        now.day.add(-1)
    } else {
        now.day
    };
    Some(Face {
        day: time::weekday(day).to_owned(),
        part: part.word().to_owned(),
        date: date(day, settings.month_first),
        clock: (!settings.no_clock).then(|| time::time(now.minute, reader_time_format())),
        notes: notes::on_board(
            notes,
            now,
            day,
            manner(settings),
            most_notes(settings.sideways),
        ),
    })
}

pub fn date(day: Day, month_first: bool) -> String {
    let (number, month, year) = (day.day, time::month(day), day.year);
    if month_first {
        format!("{month} {number}, {year}")
    } else {
        format!("{number} {month} {year}")
    }
}

/// The panel, in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    pub width: f32,
    pub height: f32,
}

impl Room {
    fn sideways(self) -> bool {
        self.width > self.height
    }

    /// White at the left and right edges.
    pub fn margin(self) -> f32 {
        self.width * 0.045
    }

    fn line(self) -> f32 {
        self.width - 2.0 * self.margin()
    }
}

/// Blocks for the day, the date, the clock and the notes, top to bottom.
///
/// The size of the day never depends on which day it is or on what else is up.
/// It is the size "Wednesday" fills the panel at, so the word people look for
/// is in the same place and the same shape every morning.
pub fn blocks(faces: &Faces, room: Room, face: &Face) -> Vec<Block> {
    let widest = faces.width("Wednesday", 100.0, Weight::Bold) / 100.0;
    let day = (room.line() / widest).min(room.height * 0.2).floor();
    let top = room.height * 0.03;
    let bold = |words: &str, size: f32| Line {
        words: words.to_owned(),
        size,
        weight: Weight::Bold,
    };
    let regular = |words: &str, size: f32| Line {
        words: words.to_owned(),
        size,
        weight: Weight::Regular,
    };
    let mut blocks = vec![
        block(vec![bold(&face.day, day)], top),
        block(vec![bold(&face.part, day)], 0.0),
    ];
    // Sideways there is no height to spare, so the time shares the date's line.
    let date = day * 0.5;
    match &face.clock {
        Some(clock) if room.sideways() => {
            blocks.push(block(
                vec![regular(&format!("{}, {clock}", face.date), date * 0.84)],
                0.0,
            ));
        }
        Some(clock) => {
            blocks.push(block(vec![regular(&face.date, date)], 0.0));
            blocks.push(block(vec![bold(clock, day * 0.72)], 0.0));
        }
        None => blocks.push(block(vec![regular(&face.date, date)], 0.0)),
    }
    let used = tall(&blocks);
    if face.notes.is_empty() {
        // Nothing to say below, so the day stands in the middle of the panel.
        blocks[0].above += ((room.height - used) / 2.0 - top).max(0.0);
        return blocks;
    }
    let foot = room.height * 0.03;
    let left = room.height - used - foot;
    blocks.extend(note_blocks(faces, room, &face.notes, day, left));
    blocks
}

fn block(lines: Vec<Line>, above: f32) -> Block {
    Block { lines, above }
}

pub fn tall(blocks: &[Block]) -> f32 {
    blocks.iter().map(Block::height).sum()
}

/// The notes, as large as they can all be in the height that is left.
fn note_blocks(faces: &Faces, room: Room, notes: &[Shown], day: f32, left: f32) -> Vec<Block> {
    let label = (day * 0.3).floor();
    let set = |size: f32, most: usize| {
        let mut cut = false;
        let blocks: Vec<Block> = notes
            .iter()
            .map(|note| {
                let mut lines = vec![Line {
                    words: note.when.clone(),
                    size: label,
                    weight: Weight::Regular,
                }];
                let (words, short) = faces.wrap(&note.what, size, Weight::Bold, room.line(), most);
                cut |= short;
                lines.extend(words.into_iter().map(|words| Line {
                    words,
                    size,
                    weight: Weight::Bold,
                }));
                block(lines, day * 0.16)
            })
            .collect();
        let fits = tall(&blocks) <= left;
        (blocks, cut, fits)
    };
    // One note alone can take three lines, which lets it be set larger.
    let most = if notes.len() == 1 { 3 } else { 2 };
    let least = (day * 0.34).floor();
    let mut chosen = None;
    // Down to a third of the size of the day, keeping every word if any size
    // allows it.
    for step in 0_u8..=8 {
        let size = (day * (0.62 - 0.035 * f32::from(step))).floor();
        let (blocks, cut, fits) = set(size, most);
        if fits && !cut {
            chosen = Some(blocks);
            break;
        }
    }
    let mut blocks = chosen.unwrap_or_else(|| {
        let (blocks, _, fits) = set(least, 2);
        if fits {
            blocks
        } else {
            set(least, 1).0
        }
    });
    // What is left over goes between the notes, so that a short day does not
    // end halfway down the panel.
    let spare = (left - tall(&blocks)).max(0.0);
    let count = f32::from(u8::try_from(blocks.len()).unwrap_or(1));
    let apart = (spare / (count + 1.0)).min(day * 0.5);
    for block in &mut blocks {
        block.above += apart;
    }
    blocks
}

/// What the board shows while the reader's clock cannot be trusted.
pub fn unknown(faces: &Faces, room: Room) -> Vec<Block> {
    let size = (room.width.min(room.height) * 0.1).floor();
    let mut blocks = Vec::new();
    let mut paragraph = |words: &str, size: f32, weight: Weight, above: f32| {
        let (lines, _) = faces.wrap(words, size, weight, room.line(), 4);
        blocks.push(block(
            lines
                .into_iter()
                .map(|words| Line {
                    words,
                    size,
                    weight,
                })
                .collect(),
            above,
        ));
    };
    paragraph(
        "This reader does not know the day.",
        size,
        Weight::Bold,
        room.height * 0.12,
    );
    paragraph(
        "Join Wi-Fi to set its clock.",
        (size * 0.6).floor(),
        Weight::Regular,
        size * 0.3,
    );
    blocks
}
