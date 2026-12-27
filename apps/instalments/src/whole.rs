//! A whole novel found in its file with nothing known about it beforehand.
//!
//! The first novels of this app were each looked at by hand, and the first
//! and last words of every one written down. There are eighteen thousand in
//! Project Gutenberg's catalogue, so for the rest the file itself has to say
//! where the book begins, where its chapters are and where it ends. Nothing
//! in a file marks those. What there is instead is habit: a chapter heading
//! stands alone between blank lines and counts up from one, a list of
//! contents is headings with nothing between them, and a book has thousands
//! of words where its contents have six.
//!
//! So headings are gathered first, everywhere, and judged by what follows
//! them. When a file has no headings that hold up, the book is still kept
//! whole and read in parts of so many minutes. A wrong chapter would be worse
//! than none.

mod heads;
mod lines;

use heads::{Head, Style};
use kobo_classics::cut::MapBuilder;
use kobo_classics::page::LINE;
use kobo_classics::typeset::typeset;
use kobo_classics::{Kind, Map};
use lines::Group;
use std::collections::{BTreeMap, HashSet};

/// A book as it is kept on the reader.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Whole {
    /// One block to a line. See `kobo_classics::page`.
    pub text: String,
    /// Where a part of it may stop.
    pub map: Map,
    /// How many chapters were found. None means it is read by time alone.
    pub chapters: usize,
}

/// Why a file cannot be read in parts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refused {
    /// Its own first page says it is under copyright.
    Copyright,
    /// There are too few words of prose in it to be a book.
    TooShort,
}

/// The fewest words worth cutting into parts.
const LEAST: u32 = 1_500;

/// How many words a heading must have after it to be the start of something
/// and not a line in a list of contents.
const DENSE: usize = 220;

/// One block of a book: what it is and its words.
pub type Block = (Kind, String);

/// Cleans a novel that comes in one file, or in several volumes.
///
/// # Errors
///
/// When a file is under copyright or holds no book.
pub fn clean(files: &[String], title: &str) -> Result<Whole, Refused> {
    let mut blocks = Vec::new();
    for file in files {
        blocks.extend(blocks_of(file, title)?);
    }
    keep(&blocks)
}

/// Blocks put into the form a book is kept in, with the places to stop.
///
/// # Errors
///
/// When there is not enough of it to read in parts.
pub fn keep(blocks: &[Block]) -> Result<Whole, Refused> {
    let mut text = String::new();
    let mut map = MapBuilder::default();
    let mut chapters = 0;
    let mut heading_before = false;
    for (kind, words) in blocks {
        let before = text.len();
        text.push(kind.mark());
        text.push_str(words);
        text.push('\n');
        map.push(*kind, words, text.len() - before);
        if kind.is_heading() && !heading_before {
            chapters += 1;
        }
        heading_before = kind.is_heading();
    }
    let map = map.finish();
    if map.words() < LEAST {
        return Err(Refused::TooShort);
    }
    Ok(Whole {
        text,
        map,
        chapters,
    })
}

/// Whether the first page of a file says the book is under copyright.
///
/// The catalogue leaves these out already. A file can still change after the
/// catalogue was made, and this is the file itself speaking.
pub fn is_copyrighted(file: &str) -> bool {
    let head = file.split("*** START OF").next().unwrap_or(file);
    let mut end = head.len().min(6_000);
    while !head.is_char_boundary(end) {
        end -= 1;
    }
    let head = head[..end].to_ascii_uppercase();
    head.contains("COPYRIGHTED PROJECT GUTENBERG")
}

fn blocks_of(file: &str, title: &str) -> Result<Vec<Block>, Refused> {
    if is_copyrighted(file) {
        return Err(Refused::Copyright);
    }
    let groups = lines::groups(lines::body(file));
    let found = heads::find(&groups, title);
    let end = ending(&groups, &found, title);
    let from = beginning(&groups, &found, title);
    if from >= end {
        return Err(Refused::TooShort);
    }
    let mut writer = Writer::new(&groups[from..end]);
    for (at, group) in groups.iter().enumerate().take(end).skip(from) {
        writer.group(group, found.at.get(&at), found.titles.contains(&at));
    }
    Ok(writer.out)
}

/// What the headings of a file are, and which groups are the titles that
/// stand under them.
#[derive(Debug, Default)]
struct Found {
    at: BTreeMap<usize, Head>,
    titles: HashSet<usize>,
}

/// How many words of story there are from one group up to another.
fn told_between(groups: &[Group<'_>], from: usize, to: usize) -> usize {
    groups[from.min(to)..to]
        .iter()
        .map(|group| group.telling)
        .sum()
}

/// How many words there are from one group up to another.
fn words_between(groups: &[Group<'_>], from: usize, to: usize) -> usize {
    groups[from.min(to)..to]
        .iter()
        .map(|group| group.words)
        .sum()
}

/// Novels whose first words no rule finds: the title in letters only, and how
/// the story starts.
///
/// In some a person of the novel tells the preface, or a prologue is headed
/// "Introduction". In the others an essay about the book has no heading of
/// its own, or has numbered chapters like the book's.
const STARTS: [(&str, &str); 11] = [
    ("barrylyndon", "Since the days of Adam"),
    ("castlerackrent", "Having, out of friendship"),
    ("gargantuaandpantagruel", "Most noble and illustrious"),
    ("germinal", "Over the open plain"),
    ("hunger", "It was during the time"),
    ("thecharterhouseofparma", "It was in the winter of 1830"),
    ("thelifeoflazarillodetormes", "I hold it to be good"),
    ("thepowerhouse", "We were at Glenaicill"),
    ("thepurplecloud", "About three months ago"),
    ("thesocialcancer", "On the last of October"),
    ("thestoryofg\u{f6}staberling", "At last the minister stood"),
];

/// The first words of a story in `STARTS`, with the headings over them.
fn known_start(groups: &[Group<'_>], found: &Found, title: &str) -> Option<usize> {
    let title = lines::letters(title);
    let (_, words) = STARTS.iter().find(|(name, _)| *name == title)?;
    let mut from = groups
        .iter()
        .position(|group| group.whole().starts_with(words))?;
    while let Some(over) = from.checked_sub(1) {
        let is_a_heading = found
            .at
            .get(&over)
            .is_some_and(|head| head.style != Style::Front);
        if !is_a_heading && !found.titles.contains(&over) {
            break;
        }
        from = over;
    }
    Some(from)
}

/// Where the book itself begins.
///
/// At the first chapter with a chapter's worth of words after it, together
/// with the "Book One" or "Part I" over it. Prefaces and introductions before
/// that are left out. A story that opens before its first number, as some
/// do, is known by standing right under the book's own title.
fn beginning(groups: &[Group<'_>], found: &Found, title: &str) -> usize {
    if let Some(from) = known_start(groups, found, title) {
        return from;
    }
    let heads: Vec<(usize, &Head)> = found.at.iter().map(|(at, head)| (*at, head)).collect();
    let dense = heads.iter().enumerate().position(|(number, (at, head))| {
        let next = heads
            .get(number + 1)
            .map_or(groups.len(), |(next, _)| *next);
        head.style != Style::Front && told_between(groups, at + 1, next) >= DENSE
    });
    let Some(number) = dense else {
        // The title comes again over the first page, after what an editor
        // wrote before it.
        let wanted = lines::letters(title);
        let all = words_between(groups, 0, groups.len());
        let again = (0..groups.len())
            .take_while(|at| words_between(groups, 0, *at) * 5 < all)
            .filter(|at| lines::letters(&groups[*at].whole()) == wanted)
            .last()
            .unwrap_or(0);
        return first_prose(groups, again.max(after_the_title_page(groups)));
    };
    // The title of the book itself, when it was taken for a chapter's.
    let (at, head) = heads[number];
    if head.style == Style::Name && groups.get(at + 1).is_some_and(names_the_author) {
        return first_prose(groups, at + 2);
    }
    let number = the_first_chapter(groups, &heads, number);
    let number = after_the_list(groups, &heads, number);
    let number = with_what_was_passed(groups, &heads, number);
    let mut from = heads[number].0;
    let mut under = heads[number].1;
    for (at, head) in heads[..number].iter().rev() {
        let between = words_between(groups, at + 1, from);
        if head.style == Style::Front
            || between > 60
            || head.value.is_some_and(|value| value != 1)
            || groups[*at..from]
                .iter()
                .any(|group| is_on_a_title_page(group) || group.is_a_list())
            || !head.is_over(under)
        {
            break;
        }
        from = *at;
        under = head;
    }
    let after = heads[..number]
        .iter()
        .map(|(at, _)| *at)
        .take_while(|at| *at < from)
        .last()
        .map_or(0, |at| at + 1);
    unnumbered_start(groups, after, from, title).unwrap_or(from)
}

/// Chapter one, when what was found first is something before it: a long list
/// of contents that ends with the last chapter, or a piece the editor wrote.
/// A volume that starts at chapter twenty has no chapter one and stays.
fn the_first_chapter(groups: &[Group<'_>], heads: &[(usize, &Head)], found: usize) -> usize {
    let first = heads[found].1;
    let is_one = |head: &Head| head.value == Some(1);
    // An introduction can have numbered pieces of its own.
    let introduces = first.style == Style::Number
        && found
            .checked_sub(1)
            .map(|before| lines::letters(&groups[heads[before].0].whole()))
            .is_some_and(|over| over.starts_with("introduction"));
    // One that was written later and printed in front.
    let is_late = lines::letters(&groups[heads[found].0].whole()).starts_with("postscript");
    let is_opening = first.style == Style::Word && first.value.is_none() && !is_late;
    if is_one(first) && !introduces || is_opening {
        return found;
    }
    // The second volume can start in the middle of a "Book the Fourth".
    let goes_on = found.checked_sub(1).is_some_and(|before| {
        lines::letters(&groups[heads[before].0].whole()).ends_with("continued")
    });
    if goes_on {
        return found;
    }
    let one = (found + 1..heads.len()).find(|number| {
        let (at, head) = heads[*number];
        let next = heads
            .get(number + 1)
            .map_or(groups.len(), |(next, _)| *next);
        let counted = head.style == Style::Word && head.level >= 3
            || head.style == Style::Number && first.style != Style::Name
            || head.style == Style::NumberAndName;
        is_one(head) && counted && told_between(groups, at + 1, next) >= DENSE
    });
    let Some(one) = one else {
        return found;
    };
    let passed = words_between(groups, heads[found].0, heads[one].0);
    let all = words_between(groups, heads[found].0, groups.len());
    if passed * 5 < all {
        one
    } else {
        found
    }
}

/// The same heading further on, when the one that was found is the first line
/// of a list of contents. What gives it away is that the second line of the
/// list comes straight after it.
fn after_the_list(groups: &[Group<'_>], heads: &[(usize, &Head)], found: usize) -> usize {
    let (first, head) = heads[found];
    let line = |group: &Group<'_>| {
        group
            .lines
            .first()
            .map_or("", |line| lines::bare(line))
            .to_owned()
    };
    let is_second =
        |group: &Group<'_>| heads::numeral(&line(group)).is_some_and(|(value, _)| value == 2);
    let listed = groups[first].is_a_list()
        || groups
            .get(first + 1)
            .is_some_and(|next| next.is_a_list() || is_second(next));
    if head.value != Some(1) || !listed {
        return found;
    }
    let said = lines::letters(&line(&groups[first]));
    let later = || found + 1..heads.len();
    later()
        .find(|number| lines::letters(&line(&groups[heads[*number].0])) == said)
        // "Chapter I" in the list can be a plain "I" over the chapter.
        .or_else(|| later().find(|number| heads[*number].1.value == Some(1)))
        .unwrap_or(found)
}

/// An earlier "I" with much of the book under it, when what was found first
/// is well inside the story. That happens when a dedication comes between the
/// number and the chapter.
fn with_what_was_passed(groups: &[Group<'_>], heads: &[(usize, &Head)], found: usize) -> usize {
    let is_from_an_editor = |(at, head): &(usize, &Head)| {
        head.style == Style::Front
            && !lines::letters(&groups[*at].whole()).starts_with("dedication")
    };
    let since = heads[..found]
        .iter()
        .rposition(is_from_an_editor)
        .map_or(0, |at| at + 1);
    let all = words_between(groups, 0, groups.len());
    (since..found)
        .find(|number| {
            let (at, head) = heads[*number];
            let next = heads[*number + 1..=found]
                .iter()
                .find(|(_, next)| next.style != Style::Front)
                .map_or(at, |(next, _)| *next);
            head.value == Some(1) && words_between(groups, at, next) * 12 > all
        })
        .unwrap_or(found)
}

/// Whether a line is about who printed a volume, as under its number on a
/// title page.
fn is_on_a_title_page(group: &Group<'_>) -> bool {
    let said = group.whole().to_lowercase();
    [
        "copyright",
        "published",
        "publishers",
        "translation is reserved",
        "rights reserved",
    ]
    .iter()
    .any(|mark| said.contains(mark))
}

/// The start of a story whose first pages come before its first number.
fn unnumbered_start(
    groups: &[Group<'_>],
    after: usize,
    before: usize,
    title: &str,
) -> Option<usize> {
    let wanted = lines::letters(title);
    let introduction = format!("introductoryto{wanted}");
    let is_named = |at: &usize| {
        let said = lines::letters(&groups[*at].whole());
        !said.is_empty()
            && groups[*at].words <= 12
            && said.len() + 3 >= wanted.len()
            && said.starts_with(&wanted)
    };
    // An opening piece by the author, which is part of the book.
    let is_introduced = |at: &usize| {
        groups[*at].words <= 12 && lines::letters(&groups[*at].whole()).ends_with(&introduction)
    };
    let named = (after..before)
        .rev()
        .find(is_introduced)
        .or_else(|| (after..before).rev().find(is_named))?;
    let prose = first_prose(groups, named + 1);
    (prose < before && told_between(groups, prose, before) >= DENSE).then_some(prose)
}

/// The group after "by Daniel Defoe", for a book with nothing else to start
/// at. Some of the old title pages tell half the story above that line.
fn after_the_title_page(groups: &[Group<'_>]) -> usize {
    let first = first_prose(groups, 0);
    let end = groups.len().min(first + 8);
    (first..end)
        .find(|at| names_the_author(&groups[*at]))
        .map_or(first, |at| at + 1)
}

/// Whether a line is "by Mrs. Oliphant", under the title of a book.
fn names_the_author(group: &Group<'_>) -> bool {
    let said = group.whole().to_lowercase();
    group.words <= 6 && said.trim_start_matches('_').starts_with("by ")
}

/// The first group from `after` on that reads as a paragraph of a book.
fn first_prose(groups: &[Group<'_>], after: usize) -> usize {
    let start = (after..groups.len()).find(|at| {
        let group = &groups[*at];
        group.words >= 25 && !group.about_the_file && group.reads_as_prose()
    });
    start.unwrap_or(groups.len())
}

/// Where the book ends: at the words "The End", or before the notes,
/// advertisements and lists that some files have after it.
fn ending(groups: &[Group<'_>], found: &Found, title: &str) -> usize {
    let total = words_between(groups, 0, groups.len());
    let mut after = 0;
    let mut end = groups.len();
    let by_title = format!("endof{}", lines::letters(title));
    for at in (0..groups.len()).rev() {
        let group = &groups[at];
        // A fifth of the file, because a long list of notes is that long.
        if after * 5 > total {
            break;
        }
        if group.words <= 12 {
            let said = lines::letters(&group.whole());
            // The last chapters of a novel can be called "The End".
            let is_a_name = at
                .checked_sub(1)
                .and_then(|over| found.at.get(&over))
                .is_some_and(|over| over.style != Style::Front);
            let closes = !is_a_name
                && (matches!(said.as_str(), "theend" | "finis" | "end" | "fin")
                    || said.starts_with(&by_title));
            let follows = heads::is_after_the_end(&said)
                && !goes_on_after(groups, found, at)
                && !found
                    .at
                    .get(&at)
                    .is_some_and(|head| head.style == Style::Word);
            if closes || follows {
                end = at;
            }
        }
        after += group.words;
    }
    end = before_the_advertisements(groups, end, total);
    while end > 0 && (groups[end - 1].about_the_file || groups[end - 1].words == 0) {
        end -= 1;
    }
    end
}

/// Whether the next chapters of the book come after this line. Some files
/// keep a second list of contents, with its "Appendix", between two volumes.
/// Notes that are sorted by chapter count again from one and are not that.
fn goes_on_after(groups: &[Group<'_>], found: &Found, at: usize) -> bool {
    let counted: Vec<(usize, u32)> = found
        .at
        .iter()
        .filter(|(_, head)| head.style != Style::Front && head.style != Style::Name)
        .filter_map(|(at, head)| Some((*at, head.value?)))
        .collect();
    let is_told = |number: usize| {
        let (at, _) = counted[number];
        let next = counted.get(number + 1).map_or(groups.len(), |next| next.0);
        told_between(groups, at + 1, next) >= DENSE
    };
    let last = (0..counted.len())
        .filter(|number| counted[*number].0 < at && is_told(*number))
        .last()
        .map_or(0, |number| counted[number].1);
    (0..counted.len())
        .find(|number| counted[*number].0 > at && is_told(*number))
        .is_some_and(|number| last > 0 && counted[number].1 == last + 1)
}

/// Leaves out the pages where a publisher offers other books.
///
/// They sit at the very end and speak of prices and bindings, more than
/// once. A story can mention a price too, so one line is not enough unless
/// nothing much comes after it.
fn before_the_advertisements(groups: &[Group<'_>], end: usize, total: usize) -> usize {
    let mut from = end;
    let mut words = 0;
    while from > 0 && (words + groups[from - 1].words) * 12 < total {
        from -= 1;
        words += groups[from].words;
    }
    // Backwards from the last one, for as long as they follow each other
    // closely. A price in the last chapter is then left where it is.
    let (mut first, mut count) = (end, 0);
    for at in (from..end).rev() {
        if words_between(groups, at + 1, first) > 260 {
            break;
        }
        if !groups[at].about_the_file && heads::is_selling(&groups[at]) {
            first = at;
            count += 1;
        }
    }
    if count == 0 || count < 3 && words_between(groups, first, end) > 200 {
        return end;
    }
    // The page starts at the wide gap above, with the name of the series.
    (first.saturating_sub(12).max(from)..=first)
        .rev()
        .find(|at| groups[*at].gap >= 3)
        .unwrap_or(first)
}

/// Turns groups of lines into blocks, one after another.
struct Writer {
    out: Vec<Block>,
    /// How far the book's own prose stands in from the left of the file.
    base: usize,
    /// How many blank lines mean a new scene in this file.
    scene: usize,
    after_heading: bool,
}

impl Writer {
    fn new(groups: &[Group<'_>]) -> Self {
        let mut indents: BTreeMap<usize, usize> = BTreeMap::new();
        let (mut apart, mut all) = (0_usize, 0_usize);
        for group in groups {
            if group.lines.len() >= 3 {
                let least = group.lines[1..].iter().map(|line| lines::indent(line));
                *indents.entry(least.min().unwrap_or(0)).or_default() += 1;
            }
            if group.reads_as_prose() {
                all += 1;
                apart += usize::from(group.gap >= 2);
            }
        }
        let base = indents
            .into_iter()
            .max_by_key(|(_, count)| *count)
            .map_or(0, |(indent, _)| indent);
        Self {
            out: Vec::new(),
            base,
            // Some files leave two blank lines between every paragraph.
            scene: if apart * 3 > all { 3 } else { 2 },
            after_heading: true,
        }
    }

    fn put(&mut self, kind: Kind, words: String) {
        self.out.push((kind, words));
    }

    fn last(&self) -> Option<Kind> {
        self.out.last().map(|(kind, _)| *kind)
    }

    fn group(&mut self, group: &Group<'_>, head: Option<&Head>, is_title: bool) {
        if group.about_the_file {
            return;
        }
        if group.words == 0 {
            if self.last().is_some_and(|last| last != Kind::Rule) && !self.after_heading {
                self.put(Kind::Rule, String::new());
            }
            return;
        }
        if let Some(head) = head {
            self.heading(group, head);
            return;
        }
        let mut lines: Vec<(usize, &str)> = group
            .lines
            .iter()
            .map(|line| {
                (
                    lines::indent(line).saturating_sub(self.base),
                    lines::bare(line),
                )
            })
            .collect();
        lines.retain(|(_, line)| line.chars().any(char::is_alphanumeric));
        let whole = joined(&lines);
        if is_title && self.after_heading {
            self.put(Kind::Title, typeset(&without_marks(&whole)));
            return;
        }
        // Who wrote the verse at the head of a chapter: "HAMLET".
        let after_verse = self.last() == Some(Kind::Verse);
        let credit = self.after_heading
            && after_verse
            && group.words <= 12
            && lines.len() == 1
            && (lines::is_shouted(&whole) || lines::is_titled(whole.trim_end_matches('.')));
        // What a chapter contains, as the older novels say under its number.
        let contents =
            self.after_heading && !after_verse && group.words <= 60 && lines::is_shouted(&whole);
        let kind = if credit {
            Kind::Verse
        } else if contents {
            Kind::Title
        } else {
            self.prose_kind(&lines, &whole, group.gap)
        };
        if kind.is_prose() {
            self.after_heading = false;
        }
        let words = if kind == Kind::Verse {
            verse(&lines)
        } else {
            typeset(&whole)
        };
        self.put(kind, words);
    }

    /// A heading, what it is called if that is in the same lines, and the
    /// first paragraph too when a file leaves no blank line before it.
    fn heading(&mut self, group: &Group<'_>, head: &Head) {
        let lines: Vec<&str> = group.lines.iter().map(|line| lines::bare(line)).collect();
        let name = without_marks(lines[0]).replace("C H A P", "CHAP");
        self.put(Kind::Division, typeset(&name));
        self.after_heading = true;
        let rest = &lines[1..];
        let named = head.name_lines.min(rest.len());
        if named > 0 {
            self.put(
                Kind::Title,
                typeset(&without_marks(&rest[..named].join(" "))),
            );
        }
        if rest.len() > named {
            self.put(Kind::First, typeset(&rest[named..].join(" ")));
            self.after_heading = false;
        }
    }

    fn prose_kind(&self, lines: &[(usize, &str)], whole: &str, gap: usize) -> Kind {
        let texts: Vec<&str> = lines.iter().map(|(_, line)| *line).collect();
        let wrapped = lines::is_wrapped(&texts);
        if lines.iter().all(|(indent, _)| *indent >= 2) && lines.len() > 1 {
            return if wrapped { Kind::Quote } else { Kind::Verse };
        }
        let short = lines.len() >= 2
            && texts[..texts.len() - 1]
                .iter()
                .all(|line| line.chars().count() <= 52);
        if short && !wrapped {
            return Kind::Verse;
        }
        if self.after_heading {
            return Kind::First;
        }
        let scene = gap >= self.scene
            && self.last().is_some_and(Kind::is_prose)
            && whole.chars().count() >= 24
            && !whole
                .starts_with(|first: char| first.is_lowercase() || "\u{2014}-".contains(first))
            && !lines::is_shouted(whole);
        if scene {
            Kind::Scene
        } else {
            Kind::Paragraph
        }
    }
}

/// A heading without the signs that stood for bold and small capitals.
fn without_marks(text: &str) -> String {
    text.chars()
        .filter(|sign| !matches!(sign, '=' | '+' | '_' | '~' | '*'))
        .collect()
}

fn joined(lines: &[(usize, &str)]) -> String {
    let mut out = String::new();
    for (_, line) in lines {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(line);
    }
    without_note_numbers(out)
}

/// Takes out "{7a}", which some files have where a note was.
fn without_note_numbers(mut text: String) -> String {
    let mut from = 0;
    while let Some(start) = text[from..].find('{').map(|at| from + at) {
        let Some(end) = text[start..].find('}').map(|at| start + at) else {
            break;
        };
        let inside = &text[start + 1..end];
        let is_note = inside.len() <= 5
            && inside.starts_with(|sign: char| sign.is_ascii_digit())
            && inside.chars().all(|sign| sign.is_ascii_alphanumeric());
        if is_note {
            let start = text[..start].trim_end().len();
            text.replace_range(start..=end, "");
            from = start;
        } else {
            from = end;
        }
    }
    text
}

/// Lines of verse as one line of kept text, their steps kept as spaces.
fn verse(lines: &[(usize, &str)]) -> String {
    let least = lines.iter().map(|(indent, _)| *indent).min().unwrap_or(0);
    let mut out = String::new();
    for (at, (indent, line)) in lines.iter().enumerate() {
        if at > 0 {
            out.push(LINE);
        }
        for _ in 0..((indent - least) / 2).min(6) {
            out.push('\u{2003}');
        }
        out.push_str(&typeset(line));
    }
    out
}

/// Whether a heading stands over a preface, a list or a dedication.
pub fn front_matter(heading: &str) -> bool {
    heads::is_front(&lines::letters(heading))
}

/// The words a book opens with, up to the end of a sentence, for a page that
/// shows somebody what they would be starting.
pub fn opening(text: &str) -> String {
    const ENOUGH: usize = 640;
    const MOST: usize = 900;
    let mut out = String::new();
    let prose = kobo_classics::page::blocks(text)
        .filter(|block| matches!(block.kind, Kind::First | Kind::Paragraph | Kind::Scene));
    for block in prose.take(8) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&block.text.replace('_', ""));
        if out.len() >= ENOUGH {
            break;
        }
    }
    if out.len() <= MOST {
        return out;
    }
    // The last sentence that ends before the most, or else the last word.
    let mut stop = 0;
    let mut word = 0;
    for (at, sign) in out.char_indices().take_while(|(at, _)| *at < MOST) {
        if sign == ' ' {
            let said = out[..at].trim_end_matches(['\u{201d}', '\u{2019}']);
            if said.ends_with(['.', '!', '?'])
                && !said.ends_with("Mr.")
                && !said.ends_with("Mrs.")
                && !said.ends_with("Dr.")
            {
                stop = at;
            }
            word = at;
        }
    }
    if stop >= 120 {
        out.truncate(stop);
    } else {
        out.truncate(word);
        out.push('\u{2026}');
    }
    out
}

#[cfg(test)]
mod tests;
