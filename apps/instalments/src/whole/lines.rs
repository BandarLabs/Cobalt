//! A file as groups of lines with nothing blank between them, and what can
//! be told about a group by looking at it alone.

/// Lines with nothing blank between them.
#[derive(Clone, Debug, Default)]
pub struct Group<'a> {
    /// How many blank lines came before.
    pub gap: usize,
    pub lines: Vec<&'a str>,
    pub words: usize,
    /// Those of them that tell a story and are not a list or a heading. This
    /// is what says whether a chapter follows a heading or only its listing.
    pub telling: usize,
    /// It describes a picture the plain file has not got, or was written by
    /// the people who made the file, or is a note from the foot of a page.
    pub about_the_file: bool,
}

/// How a passage in brackets starts that is about the book and not in it.
const ASIDES: [&str; 13] = [
    "[illustration",
    "[picture",
    "[footnote",
    "[frontispiece",
    "[image",
    "[cover",
    "[plate",
    "[transcriber",
    "[decorat",
    "[map",
    "[sidenote",
    "[note",
    "[editor",
];

/// How the credits at the head and foot of a file start, letters only.
const CREDITS: [&str; 22] = [
    "producedby",
    "etextpreparedby",
    "etextproducedby",
    "etextby",
    "transcribedfrom",
    "transcriber",
    "thisfilewasproduced",
    "thisebookwasproduced",
    "thisetextwas",
    "thisebookwasprepared",
    "preparedby",
    "scannedby",
    "digitizedby",
    "proofedby",
    "internetarchive",
    "note:images",
    "noteprojectgutenberg",
    "projectgutenberg",
    "htmlversion",
    "imagesgenerously",
    "revisedbyrichard",
    "endofprojectgutenberg",
];

/// How many groups an opening bracket may run on for before it is taken as
/// one that somebody forgot to close.
const LONGEST_ASIDE: usize = 40;

/// The file between Project Gutenberg's own first and last pages.
pub fn body(file: &str) -> &str {
    let from = file
        .find("*** START OF")
        .or_else(|| file.find("***START OF"))
        .and_then(|at| Some(at + file[at..].find('\n')? + 1))
        .unwrap_or(0);
    let rest = &file[from..];
    let end = [
        "*** END OF",
        "***END OF",
        "End of the Project Gutenberg",
        "End of Project Gutenberg",
    ]
    .iter()
    .filter_map(|mark| rest.find(mark))
    .min()
    .unwrap_or(rest.len());
    &rest[..end]
}

pub fn groups(body: &str) -> Vec<Group<'_>> {
    let long_lines = one_line_a_paragraph(body);
    let mut out: Vec<Group<'_>> = Vec::new();
    let mut group = Group::default();
    let mut gap = 0;
    for line in body.lines() {
        let line = line.trim_start_matches('\u{feff}').trim_end();
        if line.is_empty() {
            close(&mut group, &mut out);
            gap += 1;
            continue;
        }
        if long_lines {
            close(&mut group, &mut out);
        }
        if group.lines.is_empty() {
            group.gap = std::mem::take(&mut gap);
        }
        group.lines.push(line);
    }
    close(&mut group, &mut out);
    mark_what_is_about_the_file(&mut out);
    out
}

/// Whether a file writes each paragraph as one long line and leaves no blank
/// lines, as a word processor does when it saves plain text.
fn one_line_a_paragraph(body: &str) -> bool {
    let (mut long, mut lines, mut blank) = (0_usize, 0_usize, 0_usize);
    for line in body.lines() {
        if line.trim().is_empty() {
            blank += 1;
        } else {
            lines += 1;
            long += usize::from(line.len() > 110);
        }
    }
    long * 4 > lines && blank * 5 < lines
}

fn close<'a>(group: &mut Group<'a>, out: &mut Vec<Group<'a>>) {
    if group.lines.is_empty() {
        return;
    }
    let mut whole = std::mem::take(group);
    whole.lines.retain(|line| !is_a_plate(line));
    if whole.lines.is_empty() {
        return;
    }
    for mut part in by_indent(whole) {
        part.words = part
            .lines
            .iter()
            .flat_map(|line| line.split_whitespace())
            .filter(|word| word.chars().any(char::is_alphanumeric))
            .count();
        part.telling = if part.is_a_listing() || part.is_a_list() {
            0
        } else {
            part.words
        };
        out.push(part);
    }
}

/// A line that is nothing but the place of a picture, set close to the text.
fn is_a_plate(line: &str) -> bool {
    let line = line.trim();
    line.len() < 90 && line.starts_with("[Illustration") && line.ends_with(']')
}

/// Paragraphs that a file sets apart by standing their first lines in, with
/// no blank line between them.
fn by_indent(group: Group<'_>) -> Vec<Group<'_>> {
    if group.lines.len() < 12 {
        return vec![group];
    }
    let base = group.lines[1..].iter().map(|line| indent(line)).min();
    let base = base.unwrap_or(0);
    let stands_in = |line: &str| indent(line) >= base + 2;
    let count = group.lines[1..]
        .iter()
        .filter(|line| stands_in(line))
        .count();
    if count == 0 || count * 3 > group.lines.len() {
        return vec![group];
    }
    let mut parts: Vec<Group<'_>> = Vec::new();
    for (at, line) in group.lines.iter().enumerate() {
        if at == 0 || stands_in(line) {
            parts.push(Group {
                gap: if at == 0 { group.gap } else { 1 },
                ..Group::default()
            });
        }
        if let Some(part) = parts.last_mut() {
            part.lines.push(line);
        }
    }
    parts
}

fn mark_what_is_about_the_file(groups: &mut [Group<'_>]) {
    let count = groups.len();
    let mut at = 0;
    while at < count {
        let first = groups[at].lines[0]
            .trim_start_matches([' ', '_', '*'])
            .to_lowercase();
        if ASIDES.iter().any(|aside| first.starts_with(aside)) {
            let last = closing_bracket(groups, at);
            for group in &mut groups[at..=last] {
                // An illustrated edition may draw the heading of a chapter
                // in with its picture, and then it is nowhere else.
                group.about_the_file = !unbracketed_heading(group);
            }
            at = last + 1;
            continue;
        }
        let near_an_end = at < 60 || at + 60 > count;
        if is_a_note(&first) || is_a_page_number(&groups[at]) || is_a_signpost(&groups[at]) {
            groups[at].about_the_file = true;
        } else if near_an_end && is_a_credit(&groups[at]) {
            let last = end_of_credit(groups, at);
            for group in &mut groups[at..=last] {
                group.about_the_file = true;
            }
            at = last;
        }
        at += 1;
    }
}

/// Leaves a chapter's heading out of the picture it was drawn in, and says
/// whether there was one.
fn unbracketed_heading(group: &mut Group<'_>) -> bool {
    let [line] = group.lines[..] else {
        return false;
    };
    let bare = line.trim().trim_end_matches(']').trim_end();
    let is_heading = letters(bare).starts_with("chapter") && !line.contains('[') && bare.len() < 40;
    if is_heading {
        group.lines[0] = bare;
        group.gap = group.gap.max(2);
    }
    is_heading
}

/// The group in which a bracket opened in this one closes.
fn closing_bracket(groups: &[Group<'_>], at: usize) -> usize {
    let mut open = 0_i32;
    for (number, group) in groups.iter().enumerate().skip(at).take(LONGEST_ASIDE) {
        for sign in group.lines.iter().flat_map(|line| line.chars()) {
            open += match sign {
                '[' => 1,
                ']' => -1,
                _ => 0,
            };
        }
        if open <= 0 {
            return number;
        }
    }
    at
}

/// A footnote printed in the middle of the text: `[12] He means the elder.`
fn is_a_note(line: &str) -> bool {
    let Some(rest) = line.strip_prefix(['[', '{']) else {
        return false;
    };
    let mark = rest.find([']', '}']).unwrap_or(0);
    (1..=4).contains(&mark)
        && rest[..mark]
            .chars()
            .all(|sign| sign.is_ascii_digit() || sign == '*')
        && rest[mark + 1..].len() > 8
}

/// The number of a printed page, or of a picture, left between paragraphs.
fn is_a_page_number(group: &Group<'_>) -> bool {
    if group.lines.len() != 1 || group.words != 1 {
        return false;
    }
    let line = group.lines[0]
        .trim()
        .trim_matches(['[', ']', '{', '}', '(', ')', '-', ' ']);
    let plate = line
        .strip_suffix('m')
        .or_else(|| line.strip_prefix("Pg "))
        .or_else(|| line.strip_prefix("p. "))
        .unwrap_or(line);
    (3..=5).contains(&plate.len()) && plate.bytes().all(|byte| byte.is_ascii_digit())
}

/// A line that only somebody looking at the printed book or its pictures
/// has a use for: the name of a picture, or "End of Volume One".
fn is_a_signpost(group: &Group<'_>) -> bool {
    if group.lines.len() > 1 || group.words > 7 {
        return false;
    }
    let line = group.lines[0].to_lowercase();
    let said = letters(&line);
    let ends = said.starts_with("endof")
        && ["volume", "vol", "part", "book"]
            .iter()
            .any(|piece| said.contains(piece));
    ends || line.contains(".jpg")
        || line.contains(".png")
        || matches!(said.as_str(), "fullsize" | "enlarge" | "originalsize")
}

fn is_a_credit(group: &Group<'_>) -> bool {
    let boxed = group
        .lines
        .iter()
        .all(|line| line.trim_start().starts_with(['|', '+']));
    let said = letters(&group.whole());
    CREDITS.iter().any(|credit| said.starts_with(credit)) || boxed && said.contains("transcriber")
}

/// How far a transcriber's note runs: to the next wide gap.
fn end_of_credit(groups: &[Group<'_>], at: usize) -> usize {
    let whole = letters(&groups[at].whole());
    if !whole.starts_with("transcriber") || groups[at].words > 12 {
        return at;
    }
    let mut last = at;
    for (number, group) in groups.iter().enumerate().skip(at + 1).take(12) {
        if group.gap >= 3 {
            break;
        }
        last = number;
    }
    last
}

impl Group<'_> {
    pub fn whole(&self) -> String {
        let mut out = String::new();
        for line in &self.lines {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(bare(line));
        }
        out
    }

    /// Whether it looks like an entry in a list of contents: the number of a
    /// page at the end, or nothing but capitals.
    fn is_a_listing(&self) -> bool {
        let last = self.lines.last().map_or("", |line| bare(line));
        let paged = self
            .lines
            .iter()
            .filter(|line| bare(line).ends_with(|last: char| last.is_ascii_digit()))
            .count();
        self.words < 60 && last.ends_with(|last: char| last.is_ascii_digit())
            || paged * 2 > self.lines.len()
            || self.words < 60 && is_shouted(&self.whole())
    }

    /// Whether it lists chapters: several of its lines start with a number.
    pub fn is_a_list(&self) -> bool {
        let counted = self
            .lines
            .iter()
            .filter(|line| {
                let line = bare(line);
                let lower = line.to_lowercase();
                let named = lower
                    .strip_prefix("chapter ")
                    .or(lower.strip_prefix("chap. "))
                    .and_then(|rest| line.get(line.len().checked_sub(rest.len())?..));
                named.map_or_else(
                    || super::heads::numeral(line).is_some(),
                    |rest| super::heads::numeral(rest).is_some(),
                )
            })
            .count();
        counted >= 3 && counted * 3 >= self.lines.len()
    }

    /// Whether it reads as a paragraph: enough words, most of them in small
    /// letters, and a sentence that ends.
    pub fn reads_as_prose(&self) -> bool {
        if self.words < 12 || self.is_a_list() {
            return false;
        }
        let (mut small, mut all) = (0_usize, 0_usize);
        for letter in self.lines.iter().flat_map(|line| line.chars()) {
            if letter.is_alphabetic() {
                all += 1;
                small += usize::from(!letter.is_uppercase());
            }
        }
        let last = self.lines.last().map_or("", |line| bare(line));
        small * 10 >= all * 8 && !last.ends_with(|last: char| last.is_ascii_digit())
    }
}

/// How many spaces a line starts with.
pub fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// A line without its indent or the sides of a box drawn round it.
pub fn bare(line: &str) -> &str {
    line.trim().trim_matches('|').trim()
}

/// The letters and figures of a text in lower case and nothing else.
pub fn letters(text: &str) -> String {
    text.chars()
        .filter(|sign| sign.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether every letter of a line is a capital.
pub fn is_shouted(line: &str) -> bool {
    let mut count = 0;
    for letter in line.chars() {
        if letter.is_lowercase() {
            return false;
        }
        count += usize::from(letter.is_alphabetic());
    }
    count >= 2
}

/// Whether every word that matters starts with a capital, as in a title.
pub fn is_titled(line: &str) -> bool {
    let mut long = 0;
    for word in line.split(|sign: char| !(sign.is_alphanumeric() || "'\u{2019}".contains(sign))) {
        let first = word.chars().next();
        if word.chars().count() < 5 {
            continue;
        }
        long += 1;
        if !first.is_some_and(|first| first.is_uppercase() || first.is_numeric()) {
            return false;
        }
    }
    long >= 1
        && line
            .chars()
            .next()
            .is_some_and(|first| !first.is_lowercase())
}

/// Whether lines were cut only because they were full.
///
/// Prose breaks a line when the next word will not fit, so the first word of
/// each line would have made the line before it the longest. Verse breaks
/// where it likes.
pub fn is_wrapped(lines: &[&str]) -> bool {
    if lines.len() < 2 {
        return false;
    }
    let length = |line: &str| line.chars().count();
    let widest = lines.iter().map(|line| length(line)).max().unwrap_or(0);
    let telling = if lines.len() > 2 { 36 } else { 44 };
    if widest < telling {
        return false;
    }
    lines.windows(2).all(|pair| {
        let word = pair[1].split_whitespace().next().unwrap_or_default();
        length(pair[0]) + 1 + length(word) > widest
    })
}
