//! What is remembered between one opening and the next.
//!
//! Two records. The small one says where the owner is and is written on every
//! page turn. The larger one has the place reached in each article read
//! lately, and is written when an article is left.

use kobo_read::{LineEnds, Memory};
use kobo_ui::TextScale;

pub(crate) const HERE: &str = "here.v1";
pub(crate) const PLACES: &str = "places.v1";

/// How many articles keep their place.
const MAX_PLACES: usize = 150;
/// The most bytes they may take together, well under what one record holds.
const MAX_BYTES: usize = 180 * 1024;
/// How far back through links the way is remembered.
pub(crate) const MAX_TRAIL: usize = 24;

/// A place in an article.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Stop {
    pub article: u32,
    /// Its title, by which it is found again when the library is sent anew
    /// and every number in it has moved.
    pub title: String,
    pub memory: Memory,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Here {
    /// The file that was open, and what it calls itself. Nothing when the
    /// owner was at the list of files.
    pub file: Option<String>,
    pub library: String,
    pub tab: u8,
    /// The article being read, when one was.
    pub reading: Option<Stop>,
    /// The articles that led to it, oldest first.
    pub trail: Vec<Stop>,
    pub scale: TextScale,
    pub full_page: bool,
    pub ends: LineEnds,
    /// Whether an open page keeps the reader awake.
    pub awake: bool,
}

/// The place reached in one article of one library.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Place {
    pub library: String,
    pub stop: Stop,
}

/// Words that share a line with others, and so may not hold a tab or a break.
fn plain(text: &str) -> String {
    text.split(['\t', '\n', '\r']).collect::<Vec<_>>().join(" ")
}

/// A memory is several lines, and is kept here as one.
fn stop_line(stop: &Stop) -> String {
    let memory = String::from_utf8_lossy(&stop.memory.encode()).into_owned();
    let memory = memory
        .trim_end()
        .replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n");
    format!("{}\t{}\t{memory}", stop.article, plain(&stop.title))
}

fn read_stop(line: &str) -> Option<Stop> {
    let mut parts = line.splitn(3, '\t');
    let article = parts.next()?.parse().ok()?;
    let title = parts.next()?.to_owned();
    let mut memory = String::new();
    let mut characters = parts.next().unwrap_or_default().chars();
    while let Some(character) = characters.next() {
        memory.push(match character {
            '\\' => match characters.next() {
                Some('n') => '\n',
                Some('t') => '\t',
                Some(other) => other,
                None => break,
            },
            other => other,
        });
    }
    Some(Stop {
        article,
        title,
        memory: Memory::decode(memory.as_bytes()),
    })
}

impl Here {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = String::new();
        let mut line = |key: &str, value: &str| {
            out.push_str(key);
            out.push('\t');
            out.push_str(value);
            out.push('\n');
        };
        if let Some(file) = &self.file {
            line("file", &plain(file));
            line("library", &plain(&self.library));
        }
        line("tab", &self.tab.to_string());
        line("scale", &self.scale.wire_value().to_string());
        line("full", if self.full_page { "1" } else { "0" });
        line("ends", &self.ends.wire_value().to_string());
        line("awake", if self.awake { "1" } else { "0" });
        for stop in &self.trail {
            line("trail", &stop_line(stop));
        }
        if let Some(stop) = &self.reading {
            line("reading", &stop_line(stop));
        }
        out.into_bytes()
    }

    /// Reads a record, taking what can be read and leaving the rest at its
    /// ordinary value: losing a place is a small thing, and losing the type
    /// size and the library with it is not.
    pub(crate) fn decode(bytes: &[u8]) -> Self {
        let mut here = Self {
            full_page: true,
            awake: true,
            ..Self::default()
        };
        for line in String::from_utf8_lossy(bytes).lines() {
            let Some((key, value)) = line.split_once('\t') else {
                continue;
            };
            match key {
                "file" => here.file = Some(value.to_owned()),
                "library" => value.clone_into(&mut here.library),
                "tab" => here.tab = value.parse().unwrap_or(0),
                "scale" => {
                    here.scale = value
                        .parse()
                        .ok()
                        .and_then(TextScale::from_wire)
                        .unwrap_or_default();
                }
                "awake" => here.awake = value != "0",
                "full" => here.full_page = value != "0",
                "ends" => here.ends = value.parse().map_or_else(|_| LineEnds::default(), ends),
                "trail" if here.trail.len() < MAX_TRAIL => here.trail.extend(read_stop(value)),
                "reading" => here.reading = read_stop(value),
                _ => {}
            }
        }
        here
    }
}

fn ends(wire: u32) -> LineEnds {
    LineEnds::from_wire(wire)
}

/// Remembers a place as the latest, in front of the others.
pub(crate) fn remember(places: &mut Vec<Place>, library: &str, stop: Stop) {
    places.retain(|place| place.library != library || place.stop.title != stop.title);
    places.insert(
        0,
        Place {
            library: library.to_owned(),
            stop,
        },
    );
    while places.len() > MAX_PLACES {
        // The oldest without a mark goes first: a highlight is the owner's
        // own work, and a page number is not.
        let oldest = places
            .iter()
            .rposition(|place| !has_marks(&place.stop.memory))
            .unwrap_or(places.len() - 1);
        places.remove(oldest);
    }
}

fn has_marks(memory: &Memory) -> bool {
    !(memory.bookmarks.is_empty() && memory.highlights.is_empty() && memory.annotations.is_empty())
}

pub(crate) fn encode_places(places: &[Place]) -> Vec<u8> {
    let mut lines: Vec<(bool, String)> = places
        .iter()
        .map(|place| {
            (
                has_marks(&place.stop.memory),
                format!("{}\t{}\n", plain(&place.library), stop_line(&place.stop)),
            )
        })
        .collect();
    let mut size: usize = lines.iter().map(|(_, line)| line.len()).sum();
    while size > MAX_BYTES {
        let oldest = lines
            .iter()
            .rposition(|(marked, _)| !marked)
            .unwrap_or(lines.len() - 1);
        size -= lines.remove(oldest).1.len();
    }
    lines
        .into_iter()
        .flat_map(|(_, line)| line.into_bytes())
        .collect()
}

pub(crate) fn decode_places(bytes: &[u8]) -> Vec<Place> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|line| {
            let (library, stop) = line.split_once('\t')?;
            Some(Place {
                library: library.to_owned(),
                stop: read_stop(stop)?,
            })
        })
        .take(MAX_PLACES)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stop(article: u32, title: &str) -> Stop {
        Stop {
            article,
            title: title.to_owned(),
            memory: Memory {
                at: article + 1,
                within: 12,
                ..Memory::default()
            },
        }
    }

    #[test]
    fn where_the_owner_is_comes_back_as_it_was() {
        let here = Here {
            file: Some("sent-0011223344556677.pack".to_owned()),
            library: "Knots by Wikipedia".to_owned(),
            tab: 2,
            reading: Some(stop(4, "Reef knot")),
            trail: vec![stop(1, "Bowline"), stop(2, "Bend")],
            scale: TextScale::from_wire(2).unwrap_or_default(),
            full_page: false,
            ends: LineEnds::from_wire(1),
            awake: false,
        };
        assert_eq!(Here::decode(&here.encode()), here);
    }

    #[test]
    fn a_record_with_lines_nobody_knows_is_still_read() {
        let here = Here::decode(b"file\ta.pack\nlater\tsomething\nscale\t99\nnonsense\ntab\tx\n");
        assert_eq!(here.file.as_deref(), Some("a.pack"));
        assert_eq!(here.scale, TextScale::default());
        assert!(
            here.full_page && here.awake,
            "a record that does not say reads as the usual"
        );
        let empty = Here::decode(b"");
        assert_eq!((empty.file, empty.reading), (None, None));
    }

    #[test]
    fn a_note_with_breaks_in_it_keeps_its_place_on_one_line() {
        let mut marked = stop(9, "A\ttitle");
        marked.memory.bookmarks.insert(3);
        marked.memory.bookmarks.insert(8);
        let line = stop_line(&marked);
        assert!(!line.contains('\n'));
        let back = read_stop(&line).expect("the line reads back");
        assert_eq!(back.memory, marked.memory);
        assert_eq!(back.title, "A title");
    }

    #[test]
    fn the_oldest_places_go_first_and_marked_ones_stay() {
        let mut places = Vec::new();
        let mut kept = stop(0, "Marked");
        kept.memory.bookmarks.insert(1);
        remember(&mut places, "Knots", kept);
        for article in 1..=200 {
            remember(
                &mut places,
                "Knots",
                stop(article, &format!("Knot {article}")),
            );
        }
        assert_eq!(places.len(), MAX_PLACES);
        assert_eq!(places[0].stop.title, "Knot 200");
        assert!(places.iter().any(|place| place.stop.title == "Marked"));
        assert!(!places.iter().any(|place| place.stop.title == "Knot 1"));

        remember(&mut places, "Knots", stop(500, "Knot 199"));
        assert_eq!(places.len(), MAX_PLACES);
        assert_eq!((places[0].stop.article, places[1].stop.article), (500, 200));
        assert_eq!(decode_places(&encode_places(&places)), places);
        assert!(decode_places(b"garbage\n\tx\ty\n").is_empty());
    }
}
