//! Plain chord sheets: a line of chords above a line of words, lined up by
//! hand with spaces in a typeface where every letter is as wide as the next.
//!
//! The column a chord starts in says which letter it belongs to. That letter
//! is all that is kept. Where it lands on the page is worked out again from
//! the width of the words as they are drawn here, because the spaces that
//! lined up in a typewriter face line up with nothing in any other.

use crate::chord::{is_chord, is_filler, Key};
use crate::song::{heading, is_tab, Line, Mark, Section, Song};

pub fn read(text: &str) -> Song {
    let lines: Vec<String> = text.lines().map(expand_tabs).collect();
    let mut song = Song::default();
    let mut section = Section::default();
    let mut index = facts(&lines, &mut song);
    while index < lines.len() {
        let line = &lines[index];
        index += 1;
        if line.trim().is_empty() {
            close(&mut song, &mut section);
        } else if let Some((label, rest)) = heading_and_rest(line) {
            close(&mut song, &mut section);
            section.label = label;
            if !rest.is_empty() {
                section.lines.push(chords_alone(rest));
            }
        } else if is_tab(line) {
            section.lines.push(Line::Tab(line.trim_end().to_owned()));
        } else if is_chord_line(line) {
            let under = lines
                .get(index)
                .filter(|next| is_words(next))
                .map(String::as_str);
            section.lines.push(match under {
                Some(words) => {
                    index += 1;
                    over(line, words)
                }
                None => chords_alone(line),
            });
        } else {
            section.lines.push(Line::Sung {
                words: line.trim().to_owned(),
                marks: Vec::new(),
            });
        }
    }
    close(&mut song, &mut section);
    song
}

fn close(song: &mut Song, section: &mut Section) {
    if !section.lines.is_empty() {
        song.sections.push(std::mem::take(section));
    }
}

/// A line of words that chords above it can belong to.
fn is_words(line: &str) -> bool {
    !line.trim().is_empty()
        && !is_chord_line(line)
        && !is_tab(line)
        && heading_and_rest(line).is_none()
}

/// The `Title: ...` lines a sheet may open with. Returns the first line that
/// is not one of them.
///
/// Only labelled lines are read. The first line of a sheet without any is
/// often its title and just as often its first line of words, so it is left
/// where it is.
fn facts(lines: &[String], song: &mut Song) -> usize {
    let mut index = 0;
    while let Some(line) = lines.get(index) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            index += 1;
            continue;
        }
        let (name, value) = match trimmed.split_once(':') {
            Some((name, value)) => (name.trim().to_ascii_lowercase(), value.trim()),
            None => match trimmed.split_once(' ') {
                Some((name, value)) if name.eq_ignore_ascii_case("capo") => {
                    ("capo".to_owned(), value.trim())
                }
                _ => break,
            },
        };
        match name.as_str() {
            "title" | "song" => value.clone_into(&mut song.title),
            "artist" | "by" => value.clone_into(&mut song.artist),
            "key" => song.key = Key::read(value),
            "tempo" | "bpm" => value.clone_into(&mut song.tempo),
            "time" => value.clone_into(&mut song.time),
            "capo" => {
                let digits: String = value
                    .chars()
                    .skip_while(|character| !character.is_ascii_digit())
                    .take_while(char::is_ascii_digit)
                    .collect();
                song.capo = digits.parse::<i32>().unwrap_or(0).clamp(0, 11);
            }
            "tuning" | "album" | "year" => {}
            _ => break,
        }
        index += 1;
    }
    index
}

/// A part name, and any chords written after it on the same line, as in
/// `Intro: G C D`.
fn heading_and_rest(line: &str) -> Option<(String, &str)> {
    if let Some(label) = heading(line) {
        return Some((label, ""));
    }
    let (name, rest) = line.split_once([':', ']'])?;
    let rest = rest.trim();
    let label = heading(&format!("{}:", name.trim().trim_start_matches('[')))?;
    is_chord_line(rest).then_some((label, rest))
}

/// Whether every word on a line is a chord or stands in for one.
fn is_chord_line(line: &str) -> bool {
    let mut chords = 0;
    for word in line.split_whitespace() {
        if is_chord(word) {
            chords += 1;
        } else if !is_filler(word) {
            return false;
        }
    }
    chords > 0
}

fn chords_alone(line: &str) -> Line {
    Line::Sung {
        words: String::new(),
        marks: line
            .split_whitespace()
            .map(|name| Mark {
                at: 0,
                text: name.to_owned(),
                chord: true,
            })
            .collect(),
    }
}

/// Joins a line of chords to the words under it.
fn over(chords: &str, words: &str) -> Line {
    let letters: Vec<char> = words.trim_end().chars().collect();
    // Runs of spaces were typed to make room for a chord. The room is worked
    // out afresh here, so one space is all that is kept of each.
    let mut joined = String::new();
    let mut offsets = Vec::with_capacity(letters.len());
    for (index, letter) in letters.iter().enumerate() {
        offsets.push(joined.len());
        let spare = letter.is_whitespace()
            && (joined.is_empty()
                || letters
                    .get(index + 1)
                    .is_some_and(|next| next.is_whitespace()));
        if !spare {
            joined.push(*letter);
        }
    }
    let marks = columns(chords)
        .into_iter()
        .map(|(column, name)| {
            // A chord typed over the space before a word is played on the
            // word.
            let letter = (column..letters.len()).find(|at| !letters[*at].is_whitespace());
            Mark {
                at: letter.map_or(joined.len(), |letter| offsets[letter]),
                text: name.to_owned(),
                chord: true,
            }
        })
        .collect();
    Line::Sung {
        words: joined,
        marks,
    }
}

/// Every word on a line with the column it starts in.
fn columns(line: &str) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    let mut start = None;
    for (column, (offset, character)) in line.char_indices().enumerate() {
        if character.is_whitespace() {
            if let Some((column, from)) = start.take() {
                found.push((column, &line[from..offset]));
            }
        } else if start.is_none() {
            start = Some((column, offset));
        }
    }
    if let Some((column, from)) = start {
        found.push((column, &line[from..]));
    }
    found
}

/// Tabs stop every eight columns, as they did in the terminals and editors
/// these sheets were typed in.
fn expand_tabs(line: &str) -> String {
    let mut expanded = String::with_capacity(line.len());
    let mut column = 0;
    for character in line.chars() {
        if character == '\t' {
            let stop = 8 - column % 8;
            expanded.extend(std::iter::repeat_n(' ', stop));
            column += stop;
        } else {
            expanded.push(character);
            column += 1;
        }
    }
    expanded
}

#[cfg(test)]
mod tests {
    use super::*;

    fn under(line: &Line) -> Vec<(String, String)> {
        let Line::Sung { words, marks } = line else {
            panic!("a sung line");
        };
        marks
            .iter()
            .map(|mark| {
                (
                    mark.text.clone(),
                    words[mark.at..].chars().take(3).collect(),
                )
            })
            .collect()
    }

    fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
        expected
            .iter()
            .map(|(chord, word)| ((*chord).to_owned(), (*word).to_owned()))
            .collect()
    }

    #[test]
    fn each_chord_belongs_to_the_letter_under_its_first_column() {
        let song = read("G         C       D7\nWhere the deer    play\n");
        assert_eq!(
            under(&song.sections[0].lines[0]),
            pairs(&[("G", "Whe"), ("C", "dee"), ("D7", "pla")])
        );
        let Line::Sung { words, .. } = &song.sections[0].lines[0] else {
            panic!("a sung line");
        };
        assert_eq!(words, "Where the deer play", "the padding is dropped");
    }

    #[test]
    fn chords_past_the_words_are_played_after_them() {
        let song = read("G    C       D\nOh   my\n");
        assert_eq!(
            under(&song.sections[0].lines[0]),
            pairs(&[("G", "Oh "), ("C", "my"), ("D", "")])
        );
    }

    #[test]
    fn letters_wider_than_one_byte_do_not_move_the_chords_after_them() {
        let song = read("G     C\n\u{c9}t\u{e9} \u{e0} toi\n");
        assert_eq!(
            under(&song.sections[0].lines[0]),
            pairs(&[("G", "\u{c9}t\u{e9}"), ("C", "toi")])
        );
    }

    #[test]
    fn a_tab_counts_as_the_spaces_up_to_the_next_stop() {
        let song = read("G\tC\nOh my   dear\n");
        assert_eq!(
            under(&song.sections[0].lines[0]),
            pairs(&[("G", "Oh "), ("C", "dea")])
        );
    }

    #[test]
    fn part_names_open_sections_and_may_carry_chords() {
        let song = read("Intro: G C\n\n[Verse 1]\nG\nOne\n\nChorus:\nC\nTwo\n");
        let labels: Vec<_> = song
            .sections
            .iter()
            .map(|section| section.label.as_str())
            .collect();
        assert_eq!(labels, ["Intro", "Verse 1", "Chorus"]);
        assert_eq!(under(&song.sections[0].lines[0]).len(), 2);
    }

    #[test]
    fn labelled_lines_at_the_top_are_facts_and_an_unlabelled_one_is_not() {
        let song = read("Title: Home\nBy: Anon\nKey: Am\nCapo 3rd fret\n\nHome at last\n");
        assert_eq!(song.title, "Home");
        assert_eq!(song.artist, "Anon");
        assert_eq!(song.key.map(Key::name).as_deref(), Some("Am"));
        assert_eq!(song.capo, 3);
        let song = read("Home at last\nG\nOh\n");
        assert_eq!(song.title, "");
        assert_eq!(song.sections[0].lines.len(), 2);
    }

    #[test]
    fn a_line_of_words_that_look_like_chords_needs_every_word_to_be_one() {
        assert!(is_chord_line("Am  G  F  E7"));
        assert!(is_chord_line("| G  | C  x2"));
        assert!(!is_chord_line("A man and a dog"));
        assert!(!is_chord_line("x2"));
        assert!(!is_chord_line(""));
    }

    #[test]
    fn two_lines_of_chords_in_a_row_are_both_kept() {
        let song = read("G  C\nD  G\nWords here\n");
        assert_eq!(under(&song.sections[0].lines[0]).len(), 2);
        assert_eq!(under(&song.sections[0].lines[1])[0].1, "Wor");
    }

    #[test]
    fn tab_lines_are_kept_column_for_column() {
        let song = read("e|---0---1---|\nB|---1---1---|\n");
        assert_eq!(
            song.sections[0].lines[0],
            Line::Tab("e|---0---1---|".to_owned())
        );
    }
}
