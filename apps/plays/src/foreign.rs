//! Turns a script from somewhere else into the form `script.rs` reads.
//!
//! Three ways of writing a play down are understood, because they are the
//! three that plain-text scripts use: the speaker's name in capitals on a line
//! of its own, the name in capitals or not at the start of the speech, and
//! Fountain, the plain-text form that screenwriting programs save.
//!
//! No word is dropped. A line that is nobody's speech and no heading is set as
//! a stage direction, so a script that is read a little wrongly is still all
//! there to be read.

use std::collections::{BTreeMap, BTreeSet};

/// The longest name that is taken for one. A line of shouting is not a name.
const MAX_NAME: usize = 36;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Style {
    /// `HAMLET.` on its own line, the speech under it.
    Alone,
    /// `HAMLET. Words, words, words.`
    Capitals,
    /// `Hamlet: Words, words, words.`
    Colon,
}

/// The script in the app's own form.
///
/// # Errors
///
/// Says what a script has to look like when no speakers can be found in it.
pub fn adopt(title: &str, text: &str) -> Result<String, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if text.starts_with("#title\t") && text.lines().any(|line| line.starts_with('@')) {
        return Ok(text);
    }
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let speakers = Speakers::find(&lines).ok_or_else(|| {
        "No parts were found in it. Each speech has to begin with its speaker, as in \
         HAMLET. on a line above it or Hamlet: in front of it."
            .to_owned()
    })?;
    let mut out = Writer::new(title);
    let start = front(&lines, &mut out);
    out.body(&lines[start..], &speakers);
    Ok(out.text)
}

/// Reads the title page a Fountain file opens with, if there is one, and says
/// where the script begins.
fn front(lines: &[&str], out: &mut Writer) -> usize {
    let is_key = |line: &str| {
        line.split_once(':').is_some_and(|(key, _)| {
            matches!(
                key.trim().to_ascii_lowercase().as_str(),
                "title" | "author" | "authors" | "credit" | "source" | "draft date" | "contact"
            )
        })
    };
    if !lines.first().is_some_and(|line| is_key(line)) {
        return 0;
    }
    let end = lines
        .iter()
        .position(|line| line.is_empty())
        .unwrap_or(lines.len());
    for (index, line) in lines[..end].iter().enumerate() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        // A long title goes on the lines under its key.
        let value = if value.trim().is_empty() {
            lines[index + 1..end]
                .iter()
                .take_while(|line| line.starts_with([' ', '\t']))
                .map(|line| line.trim())
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            value.trim().to_owned()
        };
        let value = value.replace(['*', '_', '\t'], "");
        if value.is_empty() {
            continue;
        }
        match key.trim().to_ascii_lowercase().as_str() {
            "title" => out.title = value,
            "author" | "authors" => out.author = value,
            _ => {}
        }
    }
    end
}

/// How this script names its speakers, and who they are.
struct Speakers {
    style: Style,
    /// Everybody who speaks more than once.
    regular: BTreeSet<String>,
}

impl Speakers {
    /// The way of naming that finds the most speeches, as long as somebody
    /// speaks twice.
    fn find(lines: &[&str]) -> Option<Self> {
        let mut best: Option<(usize, Self)> = None;
        for style in [Style::Alone, Style::Capitals, Style::Colon] {
            let mut names: BTreeMap<String, usize> = BTreeMap::new();
            for index in 0..lines.len() {
                if let Some((name, _)) = speaker(lines, index, style) {
                    *names.entry(name).or_default() += 1;
                }
            }
            names.retain(|_, count| *count > 1);
            let found: usize = names.values().sum();
            if found >= 4 && best.as_ref().is_none_or(|(most, _)| found > *most) {
                let regular = names.into_keys().collect();
                best = Some((found, Self { style, regular }));
            }
        }
        best.map(|(_, speakers)| speakers)
    }

    /// The speaker a line opens a speech for, and the words after the name.
    fn at<'a>(&self, lines: &[&'a str], index: usize) -> Option<(String, &'a str)> {
        // "Note: the door sticks." looks like a speech when a colon is the
        // only sign of one, so there a name has to turn up twice.
        speaker(lines, index, self.style)
            .filter(|(name, _)| self.style != Style::Colon || self.regular.contains(name))
    }
}

/// The speaker a line opens a speech for, and the words after the name.
fn speaker<'a>(lines: &[&'a str], index: usize, style: Style) -> Option<(String, &'a str)> {
    let line = lines[index].trim();
    if line.is_empty() || heading(line).is_some() {
        return None;
    }
    match style {
        Style::Alone => {
            // Fountain writes a name it cannot be sure of as `@McAvoy`, and a
            // caret after one that speaks at the same time as the last.
            let forced = line.strip_prefix('@');
            let name = forced.unwrap_or(line).trim_end_matches('^').trim();
            let name = name
                .split_once(['(', '['])
                .map_or(name, |(name, _)| name)
                .trim()
                .trim_end_matches([':', '.']);
            if !is_name(name) || (forced.is_none() && !is_capitals(name)) {
                return None;
            }
            // Somebody has to say something: a line in capitals with nothing
            // under it is a title or a sound.
            let says = lines[index + 1..]
                .iter()
                .take(2)
                .any(|line| !line.trim().is_empty() && heading(line.trim()).is_none());
            says.then(|| (tidy_name(name), ""))
        }
        Style::Capitals => {
            let end = line.find(['.', ':']).map(|end| {
                // "MRS. ALVING." has a stop inside the name.
                match line[end..].strip_prefix(". ") {
                    Some(rest) if is_courtesy(&line[..end]) => {
                        rest.find(['.', ':']).map_or(end, |more| end + 2 + more)
                    }
                    _ => end,
                }
            })?;
            let name = line[..end].trim();
            let words = line[end + 1..].trim_start();
            (is_name(name) && is_capitals(name) && !words.is_empty())
                .then(|| (tidy_name(name), words))
        }
        Style::Colon => {
            let (name, words) = line.split_once(':')?;
            let name = name.trim();
            let few = name.split_whitespace().count() <= 4;
            let starts = name.chars().next().is_some_and(char::is_uppercase);
            (is_name(name) && few && starts && !words.trim().is_empty())
                .then(|| (tidy_name(name), words.trim()))
        }
    }
}

fn is_courtesy(word: &str) -> bool {
    matches!(word.trim(), "MR" | "MRS" | "MS" | "DR" | "REV" | "ST")
}

fn is_name(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.chars().count())
        && name.chars().any(char::is_alphabetic)
        && name.chars().all(|character| {
            character.is_alphanumeric()
                || matches!(character, ' ' | '.' | '\'' | '’' | '-' | '&' | '#' | ',')
        })
}

fn is_capitals(name: &str) -> bool {
    !name.chars().any(char::is_lowercase)
}

/// `FIRST CLOWN` as a playbill sets it: First Clown.
fn tidy_name(name: &str) -> String {
    let name = name.trim().trim_end_matches(['.', ':']);
    if !is_capitals(name) {
        return name.to_owned();
    }
    name.split_whitespace()
        .map(|word| {
            if matches!(word, "AND" | "OF" | "THE") {
                return word.to_lowercase();
            }
            if word == "&" {
                return "and".to_owned();
            }
            let mut letters = word.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_string() + &letters.as_str().to_lowercase()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether a line is the heading of an act or a scene, and its words.
fn heading(line: &str) -> Option<(&'static str, String)> {
    if line.len() > 160 {
        return None;
    }
    let bare = line.trim_matches(['*', '_', ' ']);
    if let Some(words) = bare.strip_prefix('.').filter(|rest| {
        // Fountain forces a scene heading with one stop, and an ellipsis is
        // somebody trailing off.
        rest.chars().next().is_some_and(char::is_alphanumeric)
    }) {
        return Some(("==", words.trim().to_owned()));
    }
    let lower = bare.to_lowercase();
    let first = lower.split([' ', '.', ':', '/']).next().unwrap_or_default();
    // "Act one thing and mean another" is a line of somebody's speech. A
    // heading is in capitals, or is hardly longer than its number, or has a
    // stop after it.
    let stands_alone = |kind: &str| {
        let count = lower.split_whitespace().count();
        let number = lower.split_whitespace().nth(1).unwrap_or_default();
        bare.starts_with(kind) || count <= 3 || number.ends_with(['.', ':', ','])
    };
    let numbered = |rest: &str| {
        let next = rest
            .split([' ', '.', ':', ','])
            .find(|word| !word.is_empty());
        next.is_some_and(|word| {
            word.chars().all(|c| c.is_ascii_digit())
                || word.chars().all(|c| matches!(c, 'i' | 'v' | 'x' | 'l'))
                || ORDINALS.contains(&word)
        })
    };
    match first {
        "act" if numbered(&lower["act".len()..]) && stands_alone("ACT") => {
            // "ACT I SCENE II" on one line is a scene, and says its act too.
            let mark = if lower.contains("scene") { "==" } else { "=" };
            Some((mark, sentence(bare)))
        }
        "scene" if numbered(&lower["scene".len()..]) && stands_alone("SCENE") => {
            Some(("==", sentence(bare)))
        }
        "int" | "ext" | "est" | "i" if lower.contains(['.', '/']) && lower.len() > 4 => {
            let marked = ["int.", "ext.", "est.", "int/ext", "int./ext", "i/e"]
                .iter()
                .any(|mark| lower.starts_with(mark));
            marked.then(|| ("==", bare.to_owned()))
        }
        _ => {
            let mut words = lower.split_whitespace();
            let ordinal = words.next().is_some_and(|word| ORDINALS.contains(&word));
            let kind = words
                .next()
                .map(|word| word.trim_end_matches('.').to_owned());
            match (ordinal, kind.as_deref(), words.next()) {
                (true, Some("act"), None) => Some(("=", sentence(bare))),
                (true, Some("scene"), None) => Some(("==", sentence(bare))),
                _ => None,
            }
        }
    }
}

const ORDINALS: [&str; 12] = [
    "first", "second", "third", "fourth", "fifth", "sixth", "one", "two", "three", "four", "five",
    "six",
];

/// "ACT I." as "Act I", which is how the bundled plays set it. The number
/// stays in capitals.
fn sentence(line: &str) -> String {
    line.trim_end_matches('.')
        .split(' ')
        .map(|word| {
            let bare = word.trim_end_matches(['.', ':', ',']);
            if bare.chars().all(|c| matches!(c, 'I' | 'V' | 'X' | 'L')) || !is_capitals(word) {
                return word.to_owned();
            }
            let mut letters = word.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_string() + &letters.as_str().to_lowercase()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

struct Writer {
    text: String,
    title: String,
    author: String,
}

impl Writer {
    fn new(title: &str) -> Self {
        Self {
            text: String::new(),
            title: title.replace(['\t', '\n'], " "),
            author: String::new(),
        }
    }

    fn line(&mut self, mark: &str, words: &str) {
        let words = words.trim();
        if words.is_empty() {
            return;
        }
        self.text.push_str(mark);
        // A line of somebody's speech that opens with one of the marks this
        // form uses is set after a space that is not trimmed as one.
        if mark.is_empty() && words.starts_with(['#', '=', '>', '@']) {
            self.text.push('\u{200a}');
        }
        self.text.push_str(words);
        self.text.push('\n');
    }

    fn body(&mut self, lines: &[&str], speakers: &Speakers) {
        self.text = format!("#title\t{}\n#author\t{}\n", self.title, self.author);
        let prose = is_wrapped(lines);
        // In a screenplay the paragraph after a speech is what happens next.
        // In a stage play it is nearly always the same speech going on.
        let screenplay = lines.iter().any(|line| {
            let line = line.trim().to_ascii_uppercase();
            line.starts_with("INT.") || line.starts_with("EXT.")
        });
        let mut speaking = false;
        let mut waiting = false;
        let mut index = 0;
        while index < lines.len() {
            let line = lines[index].trim();
            if line.is_empty() {
                speaking &= waiting || !screenplay;
                index += 1;
                continue;
            }
            if let Some((mark, words)) = heading(line) {
                self.line(&format!("{mark} "), &words);
                (speaking, waiting) = (false, false);
                index += 1;
                continue;
            }
            let paragraph_end = lines[index..]
                .iter()
                .position(|line| line.trim().is_empty())
                .map_or(lines.len(), |blank| index + blank);
            if let Some((name, words)) = speakers.at(lines, index) {
                self.line("@", &name);
                if let Some(aside) = aside_after(line) {
                    self.line("", &aside);
                }
                if words.is_empty() {
                    (speaking, waiting) = (true, true);
                    index += 1;
                    continue;
                }
                let end = next_speaker(lines, index + 1, paragraph_end, speakers);
                let mut spoken = vec![words];
                spoken.extend(lines[index + 1..end].iter().map(|line| line.trim()));
                self.said(&spoken, prose);
                (speaking, waiting) = (true, false);
                index = end;
                continue;
            }
            let end = next_speaker(lines, index + 1, paragraph_end, speakers);
            let block: Vec<&str> = lines[index..end].iter().map(|line| line.trim()).collect();
            if speaking && !is_direction(&block) {
                self.said(&block, prose);
                waiting = false;
            } else {
                let words = block.join(" ");
                let words = words
                    .trim_matches('_')
                    .trim_start_matches(['>', '(', '['])
                    .trim_end_matches(['<', ')', ']']);
                self.line("> ", words);
            }
            index = end;
        }
    }

    /// One speech: prose joined into a paragraph, verse line by line.
    fn said(&mut self, lines: &[&str], prose: bool) {
        if prose && !is_verse(lines) {
            self.line("", &lines.join(" "));
        } else {
            for line in lines {
                self.line("", line);
            }
        }
    }
}

/// A paragraph that is all in brackets, or opens as a direction does.
fn is_direction(block: &[&str]) -> bool {
    let first = block
        .first()
        .map_or("", |line| line.trim_start_matches('_'));
    let last = block.last().map_or("", |line| line.trim_end_matches('_'));
    let bracketed = first.starts_with(['(', '[']) && last.ends_with([')', ']']);
    let word = first.split([' ', '.', ',']).next().unwrap_or_default();
    bracketed
        || matches!(
            word,
            "Enter" | "Exit" | "Exeunt" | "Re-enter" | "ENTER" | "EXIT"
        )
}

/// Words in brackets after a name that stands alone: `KING. (Aside.)`. The
/// marks a screenplay puts there, for a voice off screen or a speech carried
/// over a page, are about the page and are left out.
fn aside_after(line: &str) -> Option<String> {
    let from = line.find(['(', '['])?;
    let inside = line[from + 1..].split([')', ']']).next()?.trim();
    let mark = inside.to_ascii_uppercase();
    let about_the_page = matches!(mark.as_str(), "CONT'D" | "CONT’D" | "CONT" | "MORE");
    (line.ends_with([')', ']']) && !inside.is_empty() && !about_the_page)
        .then(|| format!("[{inside}]"))
}

fn next_speaker(lines: &[&str], from: usize, to: usize, speakers: &Speakers) -> usize {
    (from..to)
        .find(|index| {
            speakers.at(lines, *index).is_some() || heading(lines[*index].trim()).is_some()
        })
        .unwrap_or(to)
}

/// Whether the file breaks its lines at a width, as an e-mail does, rather
/// than one line for each paragraph.
fn is_wrapped(lines: &[&str]) -> bool {
    let long = lines
        .iter()
        .filter(|line| line.chars().count() > 90)
        .count();
    long * 20 < lines.len().max(1)
}

/// Each line of verse begins as a line does. A second line of wrapped prose
/// nearly always opens in lower case.
fn is_verse(lines: &[&str]) -> bool {
    lines.len() > 1
        && lines[..lines.len() - 1]
            .iter()
            .all(|line| line.chars().count() <= 66)
        && lines[1..].iter().all(|line| {
            line.chars()
                .find(|c| c.is_alphabetic())
                .is_none_or(char::is_uppercase)
        })
}
