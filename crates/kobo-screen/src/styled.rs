//! Writes a word processor's text as a page.
//!
//! A document says how its words look and not what they are. A line in larger
//! type than the rest is a heading because that is what somebody meant by it,
//! and so is a short line that is bold from end to end.

use crate::piece::count;
use crate::writer::{escape, Written, SENTENCE};
use std::fmt::Write as _;

/// A run of a document's text set one way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub text: String,
    /// In points, and nothing when the program does not say.
    pub size: f64,
    pub bold: bool,
    pub italic: bool,
    pub fixed: bool,
    pub link: String,
}

/// The letter that stands for a picture in a document's text.
const PICTURE: char = '\u{fffc}';

#[must_use]
pub fn page(runs: &[Run]) -> Written {
    let mut out = Written::default();
    let body = body_size(runs);
    let mut list: Option<bool> = None;
    for line in lines(runs) {
        let words: String = line.iter().map(|run| run.text.as_str()).collect();
        let plain = words.trim();
        if plain.is_empty() {
            continue;
        }
        let letters = count(plain);
        out.letters += letters;
        let item = item(&words);
        let is_numbered = item.map(|(is_numbered, _)| is_numbered);
        if list != is_numbered {
            if let Some(was_numbered) = list {
                out.html.push_str(close(was_numbered));
            }
            if let Some(is_numbered) = is_numbered {
                out.html
                    .push_str(if is_numbered { "\n<ol>" } else { "\n<ul>" });
            }
            list = is_numbered;
        }
        if let Some((_, skip)) = item {
            out.html.push_str("<li>");
            set(&without(line, skip), false, &mut out.html);
            out.html.push_str("</li>");
            continue;
        }
        if let Some(level) = heading_level(&line, plain, body) {
            out.headings += 1;
            let _ = write!(out.html, "\n<h{level}>");
            set(&line, true, &mut out.html);
            let _ = write!(out.html, "</h{level}>");
            continue;
        }
        if letters >= SENTENCE {
            out.prose += letters;
            out.paragraphs.push(plain.to_owned());
        }
        out.html.push_str("\n<p>");
        set(&line, false, &mut out.html);
        out.html.push_str("</p>");
    }
    if let Some(was_numbered) = list {
        out.html.push_str(close(was_numbered));
    }
    out
}

fn close(is_numbered: bool) -> &'static str {
    if is_numbered {
        "</ol>"
    } else {
        "</ul>"
    }
}

/// The size most of the letters are set in.
fn body_size(runs: &[Run]) -> f64 {
    let mut sizes: Vec<(f64, usize)> = Vec::new();
    for run in runs {
        let letters = count(&run.text);
        match sizes
            .iter_mut()
            .find(|(size, _)| (*size - run.size).abs() < 0.01)
        {
            Some(known) => known.1 += letters,
            None => sizes.push((run.size, letters)),
        }
    }
    sizes
        .into_iter()
        .max_by(|one, other| one.1.cmp(&other.1).then(other.0.total_cmp(&one.0)))
        .map_or(12.0, |(size, _)| size)
}

fn lines(runs: &[Run]) -> Vec<Vec<Run>> {
    let mut lines = vec![Vec::new()];
    for run in runs {
        let text = run.text.replace("\r\n", "\n").replace(PICTURE, "");
        for (index, part) in text.split(['\n', '\r', '\u{2029}']).enumerate() {
            if index > 0 {
                lines.push(Vec::new());
            }
            if !part.is_empty() {
                if let Some(line) = lines.last_mut() {
                    line.push(Run {
                        text: part.to_owned(),
                        ..run.clone()
                    });
                }
            }
        }
    }
    lines
}

fn heading_level(line: &[Run], plain: &str, body: f64) -> Option<u8> {
    let letters = count(plain);
    if letters > 160 {
        return None;
    }
    let said = || line.iter().filter(|run| !run.text.trim().is_empty());
    let size = said().map(|run| run.size).fold(f64::INFINITY, f64::min);
    if body > 0.0 && size.is_finite() {
        for (level, times) in [(1, 1.7), (2, 1.3), (3, 1.12)] {
            if size >= body * times {
                return Some(level);
            }
        }
    }
    let is_bold = said().all(|run| run.bold);
    (is_bold && letters <= 80 && !plain.ends_with(['.', ',', ';', ':'])).then_some(3)
}

/// A line that opens with a bullet or a number and a tab, as text views write
/// their lists: whether it is a numbered one, and how much of the line that is.
fn item(words: &str) -> Option<(bool, usize)> {
    let opening = words.len() - words.trim_start().len();
    let rest = &words[opening..];
    let first = rest.chars().next()?;
    let is_bullet = "•◦▪‣⁃·-–".contains(first);
    let mark = if is_bullet {
        first.len_utf8()
    } else {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let name = if (1..=3).contains(&digits) {
            digits
        } else {
            usize::from(digits == 0 && first.is_ascii_lowercase())
        };
        if name == 0 || !rest[name..].starts_with(['.', ')']) {
            return None;
        }
        name + 1
    };
    let after = &rest[mark..];
    let space = after.len() - after.trim_start_matches(['\t', ' ']).len();
    if space == 0 {
        return None;
    }
    // A dash or a number and a space can also open a sentence.
    let is_meant =
        words.starts_with('\t') || is_bullet && first != '-' || after[..space].ends_with('\t');
    is_meant.then_some((!is_bullet, opening + mark + space))
}

fn without(line: Vec<Run>, mut skip: usize) -> Vec<Run> {
    line.into_iter()
        .filter_map(|mut run| {
            let here = skip.min(run.text.len());
            skip -= here;
            run.text.drain(..here);
            (!run.text.is_empty()).then_some(run)
        })
        .collect()
}

fn set(line: &[Run], is_heading: bool, out: &mut String) {
    for run in line {
        if run.text.trim().is_empty() {
            escape(&run.text, out);
            continue;
        }
        let tags = [
            (run.bold && !is_heading, "strong"),
            (run.italic, "em"),
            (run.fixed, "code"),
        ];
        let is_link = run.link.starts_with("http");
        if is_link {
            out.push_str("<a href=\"");
            escape(&run.link, out);
            out.push_str("\">");
        }
        for (_, tag) in tags.iter().filter(|(is_set, _)| *is_set) {
            let _ = write!(out, "<{tag}>");
        }
        escape(&run.text, out);
        for (_, tag) in tags.iter().rev().filter(|(is_set, _)| *is_set) {
            let _ = write!(out, "</{tag}>");
        }
        if is_link {
            out.push_str("</a>");
        }
    }
}
