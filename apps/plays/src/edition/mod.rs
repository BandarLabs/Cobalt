//! Reads the plain text of a printed play as Project Gutenberg keeps it.
//!
//! Hundreds of people have typed these files over fifty years, each after the
//! book in front of them, so there is no one form. What every file has is a
//! house style it keeps to: the speaker's name on a line of its own, or in
//! capitals before the words, or in italic, or shortened to `Ham.`. The style
//! is found by counting which one names the most speeches, and the file is
//! then read by it.
//!
//! Nothing here knows any play. What is particular to one, such as the line
//! it begins at in a volume of several, comes in with [`Edition`].

mod headings;
mod speakers;
#[cfg(test)]
mod tests;
mod writer;

use headings::{heading, numeral, Heading};
use speakers::{is_capitals, raised, Speakers, Style, MARKS};
use writer::Writer;

/// What is known of a play before its text is read.
#[derive(Clone, Copy, Debug, Default)]
pub struct Edition<'a> {
    pub title: &'a str,
    pub author: &'a str,
    pub translator: &'a str,
    /// The first line of the play in its file, when it cannot be found by
    /// rule, and the first line after it.
    pub from: &'a str,
    pub to: &'a str,
    /// Names the edition prints in two ways, and the one to keep. An empty
    /// second name is no speaker at all.
    pub same: &'a [(&'a str, &'a str)],
    /// Everybody who speaks and who they are.
    pub persons: &'a [(&'a str, &'a str)],
}

/// A play in the app's own form, and how well the reading went.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Reading {
    pub text: String,
    /// Bytes of prose that carried no mark of its own and were placed by what
    /// stood above them. A play with much of it was read wrongly.
    pub loose: usize,
}

/// Reads a play.
///
/// # Errors
///
/// Says why, in a sentence for the owner, when the play is not in the file or
/// nobody speaks in it.
pub fn read(edition: &Edition<'_>, file: &str) -> Result<Reading, String> {
    let (from, to) = stretch(edition, file)?;
    let lines: Vec<&str> = file[from..to].lines().map(str::trim_end).collect();
    let lines = without_notes(&lines);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let speakers = Speakers::find(&lines)
        .ok_or_else(|| "No parts were found in the text as it is now.".to_owned())?;
    let (from, to) = extent(&lines, &speakers);
    let mut out = Writer::new(edition, &lines[from..to]);
    out.play(&lines[from..to], &speakers);
    Ok(out.reading)
}

/// The bytes of the file that hold the play: what is between Project
/// Gutenberg's own notices, or one play out of a volume of several.
///
/// # Errors
///
/// Says so when the lines the play is found by are not there.
pub fn stretch(edition: &Edition<'_>, file: &str) -> Result<(usize, usize), String> {
    let mut lines: Vec<(usize, &str)> = Vec::new();
    let mut next = 0;
    for line in file.split_inclusive('\n') {
        lines.push((next, line.trim().trim_start_matches('\u{feff}')));
        next += line.len();
    }
    let place = |at: usize| lines.get(at).map_or(file.len(), |(place, _)| *place);
    let notice = |line: &str, word: &str| {
        line.strip_prefix("***")
            .is_some_and(|rest| rest.trim_start().starts_with(word) && rest.contains("GUTENBERG"))
    };
    let first = lines
        .iter()
        .position(|(_, line)| notice(line, "START OF"))
        .map_or(0, |at| at + 1);
    let last = lines
        .iter()
        .rposition(|(_, line)| notice(line, "END OF"))
        .unwrap_or(lines.len())
        .max(first);
    let find = |wanted: &str, from: usize| (from..last).find(|at| lines[*at].1 == wanted);
    // A volume names each play in its contents, over its list of persons and
    // again in its notes. The play is where there is the most to read before
    // the next one.
    let mut best: Option<(usize, usize)> = None;
    let mut at = if edition.from.is_empty() {
        Some(first)
    } else {
        find(edition.from, first)
    };
    while let Some(from) = at {
        let to = if edition.to.is_empty() {
            Some(last)
        } else {
            find(edition.to, from + 1)
        };
        // The last play of a volume runs to the end of it, so there the last
        // place that names it is the one.
        let is_better = |to: usize| {
            edition.to.is_empty()
                || best.is_none_or(|(from, end)| to - at.unwrap_or(0) > end - from)
        };
        if let Some(to) = to.filter(|to| is_better(*to)) {
            best = Some((from, to));
        }
        at = if edition.from.is_empty() {
            None
        } else {
            find(edition.from, from + 1)
        };
    }
    best.map(|(from, to)| (place(from), place(to)))
        .ok_or_else(|| "The play was not found in the file as it is now.".to_owned())
}

/// The lines with the editor's apparatus taken out: notes, their numbers,
/// the numbers of lines and pages, and the places of pictures.
fn without_notes(lines: &[&str]) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    // How many brackets of a note are still open.
    let mut open = 0_usize;
    for line in lines {
        let trimmed = line.trim_start_matches([' ', '_']);
        if open == 0 {
            let note = trimmed.strip_prefix('[').map(str::to_ascii_lowercase);
            let is_note = note.is_some_and(|note| {
                let is_number = |rest: &str| {
                    rest.trim_start_matches(['.', ' '])
                        .starts_with(|c: char| c.is_ascii_digit())
                };
                ["footnote", "illustration", "sidenote", "transcriber", "note:"]
                    .iter()
                    .any(|word| note.starts_with(word))
                    // Pages of a book, and not the pages of a king.
                    || ["pg", "page", "p"]
                        .iter()
                        .any(|word| note.strip_prefix(word).is_some_and(is_number))
            });
            if is_note {
                open = depth(0, trimmed);
                out.push(String::new());
                continue;
            }
        } else {
            open = depth(open, line);
            continue;
        }
        let line = without_marks(line);
        out.push(with_first_letter(without_count(&line)));
    }
    out
}

/// How many brackets are open after a line.
fn depth(open: usize, line: &str) -> usize {
    line.chars().fold(open, |open, character| match character {
        '[' => open + 1,
        ']' => open.saturating_sub(1),
        _ => open,
    })
}

/// A line without `[12]`, `[Pg 40]`, `{40}` and the like.
fn without_marks(line: &str) -> String {
    if !line.contains(['[', '{']) {
        return line.to_owned();
    }
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find(['[', '{']) {
        let close = if rest[at..].starts_with('[') {
            ']'
        } else {
            '}'
        };
        let Some(end) = rest[at..].find(close) else {
            break;
        };
        let inside = &rest[at + 1..at + end];
        let number = inside
            .trim_start_matches("Pg")
            .trim_start_matches("p.")
            .trim();
        let is_mark = !number.is_empty()
            && number.len() <= 5
            && (number
                .chars()
                .all(|c| c.is_ascii_digit() || c == '*' || c == '.')
                || inside.len() == 1 && inside != "I"
                || inside.starts_with("Pg"));
        out.push_str(&rest[..at]);
        if is_mark {
            // "[12] " between words leaves one space, not two.
            rest = &rest[at + end + 1..];
            if out.ends_with(' ') || out.is_empty() {
                rest = rest.strip_prefix(' ').unwrap_or(rest);
            }
        } else {
            out.push_str(&rest[at..=at + end]);
            rest = &rest[at + end + 1..];
        }
    }
    out.push_str(rest);
    out
}

/// Joins the large first letter of a chapter to its word: "L ord of the
/// shades". A and I and O are words of their own.
fn with_first_letter(line: &str) -> String {
    let mut letters = line.chars();
    let first = letters.next();
    let is_cut = first.is_some_and(|c| c.is_ascii_uppercase() && !"AIO".contains(c))
        && letters.next() == Some(' ')
        && letters.clone().take(2).all(|c| c.is_ascii_lowercase())
        && letters.clone().count() > 2;
    if is_cut {
        format!("{}{}", &line[..1], &line[2..])
    } else {
        line.to_owned()
    }
}

/// A line of verse without the number an editor printed at the end of it.
fn without_count(line: &str) -> &str {
    let kept = line.trim_end_matches(|c: char| c.is_ascii_digit());
    let digits = line.len() - kept.len();
    if (1..=4).contains(&digits) && kept.ends_with("  ") && !kept.trim().is_empty() {
        kept.trim_end()
    } else {
        line
    }
}

/// The fewest speeches between two headings that make the first one part of
/// the play and not a line of the book's contents.
const FEWEST_SPOKEN: usize = 6;

/// Where the play itself begins and ends among its lines.
fn extent(lines: &[&str], speakers: &Speakers) -> (usize, usize) {
    let mut spoken: Vec<usize> = Vec::new();
    let mut regular: Vec<usize> = Vec::new();
    for at in 0..lines.len() {
        if let Some(head) = speakers.at(lines, at) {
            spoken.push(at);
            if speakers.regular.contains(&head.name) {
                regular.push(at);
            }
        }
    }
    let between = |from: usize, to: usize| {
        spoken.partition_point(|at| *at < to) - spoken.partition_point(|at| *at < from)
    };
    let headings: Vec<(usize, Heading)> = (0..lines.len())
        .filter_map(|at| heading(lines[at].trim()).map(|heading| (at, heading)))
        .collect();
    let opening = headings.iter().enumerate().find(|(index, (at, one))| {
        let next = |ends: &dyn Fn(&Heading) -> bool| {
            headings[index + 1..]
                .iter()
                .find(|(_, other)| ends(other))
                .map_or(lines.len(), |(at, _)| *at)
        };
        if one.act == Some(1) {
            // The act goes on over its scenes. Contents that name it are
            // followed by the next act, or by the act itself.
            let to = next(&|other| {
                other.act.is_some_and(|act| act != 1)
                    || other.act == one.act && other.scene == one.scene
            });
            between(*at, to) >= FEWEST_SPOKEN
        } else {
            one.act.is_none()
                && one.scene == Some(1)
                && between(*at, next(&|_| true)) >= FEWEST_SPOKEN
        }
    });
    let from = opening.map_or_else(
        || {
            // A title page has lines that read like names, but none that comes
            // again and again.
            let first = regular
                .windows(3)
                .find(|three| three[2] - three[0] < 90)
                .map(|three| three[0])
                .or(spoken.first().copied())
                .unwrap_or(0);
            description(lines, first)
        },
        |(index, (at, _))| {
            let mut from = *at;
            let mut has_act = headings[index].1.act.is_some();
            for (earlier, one) in headings[..index].iter().rev() {
                // An act over its first scene belongs with it, and so does a
                // prologue that somebody speaks.
                let is_over = !has_act && one.act == Some(1) && from - earlier <= 12;
                let is_named = matches!(one.named, "Prologue" | "Induction");
                let is_prologue = is_named && between(*earlier, from) > 0;
                if from - earlier > 140 || !(is_over || is_prologue) {
                    break;
                }
                has_act |= is_over;
                from = *earlier;
            }
            from
        },
    );
    // What follows the play may have entries that read like names: a
    // glossary, or a list of those who first played it. They are not the
    // names of people who have been speaking all along.
    let last = regular
        .windows(3)
        .rev()
        .find(|three| three[2] - three[0] < 90)
        .map(|three| three[2])
        .or(spoken.last().copied())
        .unwrap_or(from);
    let mut to = lines.len();
    let mut empty = 0;
    for (at, line) in lines.iter().enumerate().skip(last + 1) {
        let line = line.trim().trim_matches(MARKS);
        if line.is_empty() {
            empty += 1;
            continue;
        }
        let lower = line.to_lowercase();
        let over = [
            "the end",
            "finis",
            "footnotes",
            "notes",
            "transcriber",
            "curtain",
            "end of",
            "explicit",
        ]
        .iter()
        .any(|word| lower.trim_start_matches(['[', '(']).starts_with(word));
        if over || empty >= 4 {
            to = at;
            break;
        }
        empty = 0;
    }
    (from, to.max(from))
}

/// The paragraphs that say what the stage looks like before anybody speaks.
/// They go back as far as a wide gap or a list of persons.
fn description(lines: &[&str], first: usize) -> usize {
    let mut from = first;
    let mut empty = 0;
    for at in (0..first).rev() {
        let line = lines[at].trim();
        if line.is_empty() {
            empty += 1;
            continue;
        }
        let lower = line.to_lowercase();
        let is_front = empty >= 3
            || lower.starts_with("character")
            || lower.starts_with("person")
            || lower.starts_with("dramatis");
        if is_front {
            break;
        }
        empty = 0;
        from = at;
    }
    from
}
