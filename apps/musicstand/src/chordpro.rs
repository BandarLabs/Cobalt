//! `ChordPro`: words with the chords written between them in square brackets,
//! and everything else in braces.
//!
//! Written from the public description of the format. What this application
//! cannot draw, such as pictures and staff notation, is left out by name
//! rather than printed as gibberish.

use crate::chord::Key;
use crate::song::{heading, Line, Mark, Section, Song};

/// Files that hold several songs start each one with a directive.
pub fn split_songs(text: &str) -> Vec<String> {
    let mut songs = vec![String::new()];
    for line in text.lines() {
        if matches!(
            directive(line).map(|(name, _)| name).as_deref(),
            Some("new_song" | "ns")
        ) {
            songs.push(String::new());
            continue;
        }
        if let Some(song) = songs.last_mut() {
            song.push_str(line);
            song.push('\n');
        }
    }
    songs.retain(|song| !song.trim().is_empty());
    songs
}

/// Whether a text is `ChordPro` rather than chords on lines of their own.
///
/// One directive is enough. Without any, a chord in brackets beside words is
/// what tells the two apart: chord-over-lyric sheets put part names in
/// brackets too, but never in the middle of a line.
pub fn looks_like(text: &str) -> bool {
    text.lines().any(|line| {
        directive(line).is_some_and(|(name, _)| is_known(&name))
            || (heading(line).is_none() && has_bracketed_chord(line))
    })
}

fn has_bracketed_chord(line: &str) -> bool {
    line.split('[').skip(1).any(|part| {
        part.split_once(']')
            .is_some_and(|(name, _)| crate::chord::is_chord(name.trim()))
    })
}

fn is_known(name: &str) -> bool {
    name.starts_with("start_of_")
        || name.starts_with("end_of_")
        || matches!(
            name,
            "title"
                | "t"
                | "subtitle"
                | "st"
                | "artist"
                | "composer"
                | "lyricist"
                | "key"
                | "capo"
                | "tempo"
                | "time"
                | "meta"
                | "comment"
                | "c"
                | "ci"
                | "cb"
                | "comment_italic"
                | "comment_box"
                | "chorus"
                | "define"
                | "soc"
                | "eoc"
                | "sov"
                | "eov"
                | "sob"
                | "eob"
                | "sot"
                | "eot"
                | "sog"
                | "eog"
                | "new_song"
                | "ns"
                | "new_page"
                | "np"
        )
}

/// `{name: value}` or `{name value}`, with the name in small letters.
fn directive(line: &str) -> Option<(String, String)> {
    let inside = line.trim().strip_prefix('{')?.strip_suffix('}')?.trim();
    let end = inside
        .find(|character: char| character == ':' || character.is_whitespace())
        .unwrap_or(inside.len());
    let name = inside[..end].to_ascii_lowercase();
    let value = inside[end..]
        .trim_start()
        .strip_prefix(':')
        .unwrap_or(&inside[end..])
        .trim()
        .to_owned();
    (!name.is_empty()).then_some((name, value))
}

/// What the lines inside an environment are.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Inside {
    #[default]
    Words,
    Tab,
    Grid,
    /// Notation in a language of its own, which is not shown.
    Foreign,
}

#[derive(Default)]
struct Reader {
    song: Song,
    section: Section,
    inside: Inside,
    in_chorus: bool,
    /// The last chorus, kept so that a recall can print it whole.
    chorus: Vec<Section>,
    page_wanted: bool,
}

pub fn read(text: &str) -> Song {
    let mut reader = Reader::default();
    for line in text.lines() {
        reader.line(line);
    }
    reader.close_section();
    reader.song
}

impl Reader {
    fn line(&mut self, line: &str) {
        if line.starts_with('#') {
            return;
        }
        if let Some((name, value)) = directive(line) {
            self.directive(&name, &value);
            return;
        }
        match self.inside {
            Inside::Foreign => {}
            Inside::Tab => {
                if line.trim().is_empty() {
                    self.section.lines.push(Line::Tab(String::new()));
                } else {
                    self.section
                        .lines
                        .push(Line::Tab(line.trim_end().to_owned()));
                }
            }
            Inside::Grid => {
                let cells: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
                if !cells.is_empty() {
                    self.section.lines.push(Line::Grid(cells));
                }
            }
            Inside::Words => {
                if line.trim().is_empty() {
                    self.close_section();
                } else if let Some(label) = heading(line) {
                    self.open_section(label);
                } else {
                    let (words, marks) = sung(line);
                    self.section.lines.push(Line::Sung { words, marks });
                }
            }
        }
    }

    fn directive(&mut self, name: &str, value: &str) {
        // `{title-ukulele: ...}` applies only when the ukulele version was
        // asked for, and nobody has asked for one here.
        if name.contains('-') {
            return;
        }
        match name {
            "comment" | "c" | "comment_italic" | "ci" | "comment_box" | "cb" | "highlight" => {
                if let Some(label) = heading(value) {
                    self.open_section(label);
                } else if !value.is_empty() {
                    self.section.lines.push(Line::Remark(value.to_owned()));
                }
            }
            "chorus" => self.recall(value),
            "new_page" | "np" | "new_physical_page" | "npp" => {
                self.close_section();
                self.page_wanted = true;
            }
            "image" => {
                self.song.left_out.insert("pictures");
            }
            "meta" => {
                if let Some((name, value)) = value.split_once(char::is_whitespace) {
                    self.fact(&name.to_ascii_lowercase(), value.trim());
                }
            }
            "soc" => self.start("chorus", value),
            "sov" => self.start("verse", value),
            "sob" => self.start("bridge", value),
            "sot" => self.start("tab", value),
            "sog" => self.start("grid", value),
            "eoc" | "eov" | "eob" | "eot" | "eog" => self.end(),
            _ => {
                if let Some(part) = name.strip_prefix("start_of_") {
                    self.start(part, value);
                } else if name.starts_with("end_of_") {
                    self.end();
                } else {
                    self.fact(name, value);
                }
            }
        }
    }

    /// Something the file says about the song.
    fn fact(&mut self, name: &str, value: &str) {
        if value.is_empty() {
            return;
        }
        match name {
            "title" | "t" => value.clone_into(&mut self.song.title),
            "subtitle" | "st" => value.clone_into(&mut self.song.subtitle),
            "artist" => value.clone_into(&mut self.song.artist),
            // Whoever wrote it stands in only when nobody is named as
            // performing it.
            "composer" | "lyricist" => {
                if self.song.artist.is_empty() {
                    value.clone_into(&mut self.song.artist);
                }
            }
            "key" => {
                // A second key marks a change of key later in the song. The
                // song is known by its first.
                if self.song.key.is_none() {
                    self.song.key = Key::read(value);
                }
            }
            "capo" => {
                let digits: String = value.chars().take_while(char::is_ascii_digit).collect();
                if let Ok(fret) = digits.parse::<i32>() {
                    self.song.capo = fret.clamp(0, 11);
                }
            }
            "tempo" => value.clone_into(&mut self.song.tempo),
            "time" => {
                if self.song.time.is_empty() {
                    value.clone_into(&mut self.song.time);
                }
            }
            "copyright" => value.clone_into(&mut self.song.copyright),
            _ => {}
        }
    }

    fn start(&mut self, part: &str, value: &str) {
        self.close_section();
        self.inside = match part {
            "tab" => Inside::Tab,
            "grid" => Inside::Grid,
            "abc" | "ly" | "svg" | "musicxml" => {
                self.song.left_out.insert("staff notation");
                Inside::Foreign
            }
            _ => Inside::Words,
        };
        self.in_chorus = part == "chorus";
        if self.in_chorus {
            self.chorus.clear();
        }
        let given = label_of(value);
        self.section.label = if given.is_empty() {
            match part {
                "chorus" => "Chorus".to_owned(),
                "bridge" => "Bridge".to_owned(),
                // A verse is what a song is made of, so one that the file
                // does not number needs no word over it. The rest say what
                // they are by looking like it.
                "verse" | "tab" | "grid" | "textblock" => String::new(),
                other => capitalised(&other.replace('_', " ")),
            }
        } else {
            given
        };
    }

    fn end(&mut self) {
        self.close_section();
        // An empty part leaves no name behind for whatever follows it.
        self.section = Section::default();
        self.inside = Inside::Words;
        self.in_chorus = false;
    }

    /// Prints the last chorus again, whole.
    ///
    /// On paper a recall is one word and a player turns back to find the
    /// chorus. Turning back is what a player with both hands on an instrument
    /// cannot do.
    fn recall(&mut self, value: &str) {
        self.close_section();
        let given = label_of(value);
        let mut again = self.chorus.clone();
        match again.first_mut() {
            Some(first) => {
                if !given.is_empty() {
                    first.label = given;
                }
                first.starts_page = std::mem::take(&mut self.page_wanted);
                self.song.sections.append(&mut again);
            }
            None => self.section.lines.push(Line::Remark(if given.is_empty() {
                "Chorus".to_owned()
            } else {
                given
            })),
        }
    }

    fn open_section(&mut self, label: String) {
        self.close_section();
        self.section.label = label;
    }

    fn close_section(&mut self) {
        if self.section.lines.is_empty() {
            // A label with nothing under it yet waits for the lines that
            // follow a blank one.
            return;
        }
        let mut section = std::mem::take(&mut self.section);
        while matches!(section.lines.last(), Some(Line::Tab(text)) if text.is_empty()) {
            section.lines.pop();
        }
        section.starts_page = std::mem::take(&mut self.page_wanted);
        if self.in_chorus {
            self.chorus.push(section.clone());
        }
        self.song.sections.push(section);
    }
}

/// The label of an environment, which newer files write as `label="Verse 1"`.
fn label_of(value: &str) -> String {
    let value = value.trim();
    let Some((_, rest)) = value.split_once("label=") else {
        // Any other setting is about how the block looks on paper.
        return if value.contains('=') {
            String::new()
        } else {
            value.to_owned()
        };
    };
    let label = match rest.chars().next() {
        Some(quote @ ('"' | '\'')) => rest[1..].split(quote).next(),
        _ => rest.split_whitespace().next(),
    };
    label.unwrap_or_default().to_owned()
}

fn capitalised(text: &str) -> String {
    let mut characters = text.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}

/// Takes the chords out of a line of words and remembers where they stood.
fn sung(line: &str) -> (String, Vec<Mark>) {
    let line = without_markup(line.trim_end());
    let mut words = String::new();
    let mut marks = Vec::new();
    let mut rest = line.trim_start();
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find(']') else {
            break;
        };
        words.push_str(&rest[..open]);
        let name = rest[open + 1..open + close].trim();
        if let Some(note) = name.strip_prefix('*') {
            marks.push(Mark {
                at: words.len(),
                text: note.trim().to_owned(),
                chord: false,
            });
        } else if !name.is_empty() {
            marks.push(Mark {
                at: words.len(),
                text: name.to_owned(),
                chord: true,
            });
        }
        rest = &rest[open + close + 1..];
    }
    words.push_str(rest);
    (words, marks)
}

/// Removes the text markup newer files allow, such as `<b>` and
/// `<span color="red">`. An angle bracket that is not one of those is a
/// character like any other.
fn without_markup(line: &str) -> String {
    const TAGS: [&str; 10] = [
        "b", "big", "i", "s", "small", "span", "sub", "sup", "tt", "u",
    ];
    let mut plain = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('<') {
        plain.push_str(&rest[..open]);
        let inside = rest[open + 1..].split_once('>').map(|(inside, _)| inside);
        let tag = inside.map(|inside| {
            inside
                .trim_start_matches('/')
                .split(|character: char| character.is_whitespace() || character == '/')
                .next()
                .unwrap_or_default()
        });
        match (inside, tag) {
            (Some(inside), Some(tag)) if TAGS.contains(&tag) => {
                rest = &rest[open + inside.len() + 2..];
            }
            _ => {
                plain.push('<');
                rest = &rest[open + 1..];
            }
        }
    }
    plain.push_str(rest);
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &Line) -> &str {
        match line {
            Line::Sung { words, .. } => words,
            Line::Remark(text) | Line::Tab(text) => text,
            Line::Grid(_) => "grid",
        }
    }

    #[test]
    fn a_chord_is_taken_out_of_the_words_and_remembers_its_syllable() {
        let song = read("[G]Where the [C]deer and the an[G]telope");
        let Line::Sung { words, marks } = &song.sections[0].lines[0] else {
            panic!("a sung line");
        };
        assert_eq!(words, "Where the deer and the antelope");
        let under: Vec<_> = marks
            .iter()
            .map(|mark| (mark.text.as_str(), &words[mark.at..mark.at + 3]))
            .collect();
        assert_eq!(under, [("G", "Whe"), ("C", "dee"), ("G", "tel")]);
    }

    #[test]
    fn facts_come_from_directives_in_either_way_of_writing_them() {
        let song = read("{title: Home}\n{ARTIST: Anon}\n{key C}\n{capo: 2nd fret}\n{meta: tempo 90}\n{time: 3/4}\n[C]La");
        assert_eq!(song.title, "Home");
        assert_eq!(song.artist, "Anon");
        assert_eq!(song.key.map(Key::name).as_deref(), Some("C"));
        assert_eq!(song.capo, 2);
        assert_eq!(song.tempo, "90");
        assert_eq!(song.time, "3/4");
    }

    #[test]
    fn a_recalled_chorus_is_printed_whole_with_its_own_label() {
        let song = read(
            "{soc}\n[C]Home\non the range\n{eoc}\n\nVerse words\n\n{chorus}\n{chorus: Last time}\n",
        );
        let labels: Vec<_> = song
            .sections
            .iter()
            .map(|section| (section.label.as_str(), section.lines.len()))
            .collect();
        assert_eq!(
            labels,
            [("Chorus", 2), ("", 1), ("Chorus", 2), ("Last time", 2)]
        );
    }

    #[test]
    fn a_recall_with_no_chorus_before_it_still_says_chorus() {
        let song = read("[C]One\n{chorus}\n");
        assert_eq!(words(&song.sections[1].lines[0]), "Chorus");
    }

    #[test]
    fn blank_lines_divide_sections_and_labels_wait_for_their_lines() {
        let song = read("[Verse 1]\n\n[C]One\nTwo\n\n\nThree\n");
        assert_eq!(song.sections.len(), 2);
        assert_eq!(song.sections[0].label, "Verse 1");
        assert_eq!(song.sections[0].lines.len(), 2);
        assert_eq!(song.sections[1].label, "");
    }

    #[test]
    fn tab_and_grid_keep_their_columns_and_foreign_notation_is_left_out_by_name() {
        let song = read("{sot}\ne|--0--|\nB|--1--|\n{eot}\n{start_of_grid}\n| G . | C . |\n{end_of_grid}\n{start_of_abc}\nX:1\n{end_of_abc}\n{image: a.png}\n");
        assert_eq!(song.sections[0].lines[1], Line::Tab("B|--1--|".to_owned()));
        assert_eq!(
            song.sections[1].lines[0],
            Line::Grid(
                ["|", "G", ".", "|", "C", ".", "|"]
                    .map(str::to_owned)
                    .to_vec()
            )
        );
        assert_eq!(song.sections.len(), 2);
        assert_eq!(
            song.left_out.iter().copied().collect::<Vec<_>>(),
            ["pictures", "staff notation"]
        );
    }

    #[test]
    fn remarks_annotations_comments_and_markup_are_each_told_apart() {
        let song = read(
            "# not shown\n{c: Slowly}\n[*let ring]<b>Oh</b> [Am]my < love\n{define: G 320003}\n",
        );
        assert_eq!(song.sections[0].lines.len(), 2);
        assert_eq!(words(&song.sections[0].lines[0]), "Slowly");
        let Line::Sung { words, marks } = &song.sections[0].lines[1] else {
            panic!("a sung line");
        };
        assert_eq!(words, "Oh my < love");
        assert!(!marks[0].chord && marks[1].chord);
    }

    #[test]
    fn a_file_of_several_songs_is_divided_at_each_new_song() {
        let songs = split_songs("{t: One}\nla\n{new_song}\n{t: Two}\nlo\n{ns}\n");
        assert_eq!(songs.len(), 2);
        assert_eq!(read(&songs[1]).title, "Two");
    }

    #[test]
    fn labels_are_read_in_the_older_and_the_newer_way() {
        assert_eq!(label_of("Verse 1"), "Verse 1");
        assert_eq!(label_of("label=\"Verse 1\""), "Verse 1");
        assert_eq!(label_of("shape=\"1+4x4\" label='Intro'"), "Intro");
        assert_eq!(label_of("shape=\"1+4x4\""), "");
    }

    #[test]
    fn a_page_break_in_the_file_starts_the_next_section_on_a_page() {
        let song = read("[C]One\n{np}\n[C]Two\n");
        assert!(!song.sections[0].starts_page);
        assert!(song.sections[1].starts_page);
    }

    #[test]
    fn damaged_lines_are_kept_as_words_and_never_lose_the_rest() {
        let song = read("{t: A\n[G Never closed\n[]Fine [\n{soc\n[C]End\n");
        let all: Vec<_> = song.sections[0].lines.iter().map(words).collect();
        assert_eq!(all, ["{t: A", "[G Never closed", "Fine [", "{soc", "End"]);
    }

    #[test]
    fn the_format_is_told_from_the_text_and_not_from_the_name() {
        assert!(looks_like("{title: X}\n"));
        assert!(looks_like("Oh [G]my\n"));
        assert!(!looks_like("[Chorus]\nG    C\nOh my\n"));
        assert!(!looks_like("G    C\nOh my\n"));
    }
}
