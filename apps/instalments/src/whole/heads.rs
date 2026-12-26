//! The headings of a book: which lines are one, and which only look it.

use super::lines::{self, Group};
use super::{told_between, Found, DENSE};
use std::collections::{BTreeMap, HashMap, HashSet};

/// What sort of heading a line is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Style {
    /// "Chapter IV" and its kind, known by the word.
    Word,
    /// A bare "IV" or "4", known by counting with its neighbours.
    Number,
    /// "IV. The Letter", the same.
    NumberAndName,
    /// A preface, a dedication or a list: before the book, not in it.
    Front,
    /// A name alone, known because the contents have it too, or because the
    /// file is full of its like.
    Name,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Head {
    pub style: Style,
    /// How large a piece it heads: a volume over a book over a chapter.
    pub level: u8,
    pub value: Option<u32>,
    /// How many lines after the first say what the piece is called.
    pub name_lines: usize,
}

impl Head {
    pub const fn is_over(&self, other: &Self) -> bool {
        self.level < other.level
    }
}

/// Words that start a heading when a number follows, and how large a piece
/// each is.
const DIVISIONS: [(&str, u8); 19] = [
    ("volume", 0),
    ("vol", 0),
    ("part", 1),
    ("book", 2),
    ("section", 3),
    ("chapter", 4),
    ("chap", 4),
    ("canto", 4),
    ("stave", 4),
    ("letter", 4),
    ("adventure", 4),
    ("episode", 4),
    ("record", 4),
    ("tale", 4),
    ("narrative", 3),
    ("period", 3),
    ("phase", 3),
    ("scene", 5),
    ("act", 4),
];

/// Words that are a heading by themselves.
const ALONE: [&str; 13] = [
    "prologue",
    "epilogue",
    "prelude",
    "finale",
    "conclusion",
    "postscript",
    "envoy",
    "lenvoi",
    "interlude",
    "introductory",
    "thelastchapter",
    "chapterthelast",
    "afterword",
];

/// Headings of what stands before a book, letters only.
const FRONT: [&str; 35] = [
    "contents",
    "tableofcontents",
    "listofcontents",
    "listofillustrations",
    "illustrations",
    "thecontents",
    "preface",
    "authorspreface",
    "authorsintroduction",
    "prefatorynote",
    "introduction",
    "introductorynote",
    "foreword",
    "dedication",
    "advertisement",
    "note",
    "authorsnote",
    "publishersnote",
    "editorsnote",
    "translatorsnote",
    "translatorspreface",
    "tothereader",
    "acknowledgments",
    "acknowledgements",
    "listofcharacters",
    "charactersofthestory",
    "dramatispersonae",
    "biographicalnote",
    "bythesameauthor",
    "worksbythesameauthor",
    "listofplates",
    "bibliographicalnote",
    "generalpreface",
    "prefacetothesecondedition",
    "thepreface",
];

const UNITS: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 8] = [
    "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];
const ORDINALS: [&str; 21] = [
    "zeroth",
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "sixth",
    "seventh",
    "eighth",
    "ninth",
    "tenth",
    "eleventh",
    "twelfth",
    "thirteenth",
    "fourteenth",
    "fifteenth",
    "sixteenth",
    "seventeenth",
    "eighteenth",
    "nineteenth",
    "twentieth",
];

/// The largest number a heading is believed to have.
const MOST: u32 = 400;

/// What stands after the last words of a book, letters only.
pub fn is_after_the_end(said: &str) -> bool {
    matches!(
        said,
        "footnotes"
            | "footnote"
            | "notes"
            | "endnotes"
            | "appendix"
            | "index"
            | "glossary"
            | "advertisements"
            | "bythesameauthor"
            | "transcribersnote"
            | "transcribersnotes"
            | "publishersadvertisements"
            | "bibliography"
    ) || said.starts_with("endofvol")
        || said.starts_with("booksby")
        || said.starts_with("otherbooksby")
        || said.starts_with("worksby")
        || said.starts_with("novelsby")
}

/// Whether these letters head a piece by somebody who is not the author.
fn is_by_another(letters: &str) -> bool {
    letters.len() < 60
        && ["editor", "translator", "publisher"]
            .iter()
            .any(|who| letters.contains(who))
        && ["preface", "introduction", "note", "advertisement"]
            .iter()
            .any(|what| letters.contains(what))
}

/// Whether these letters are the heading of something before the book.
pub fn is_front(letters: &str) -> bool {
    FRONT.contains(&letters)
        || is_by_another(letters)
        || letters.len() < 50 && letters.starts_with("introductionto")
        || letters.starts_with("listofillustrations")
        || letters.contains("tothereader")
        || letters.len() < 40 && letters.ends_with("preface")
}

/// How a publisher speaks of other books.
const SELLING: [&str; 21] = [
    "worth reading",
    "series of romances",
    "popular copyright",
    "booksellers",
    "price ",
    " cents",
    "12mo",
    "8vo",
    "cloth",
    "illustrated by",
    "_illustrated",
    "postpaid",
    "the book you have just read",
    "company, inc",
    "riverside press",
    "publishers",
    "each volume",
    "new york:",
    "$1.",
    "$2.",
    "books by the",
];

/// Whether a publisher is speaking and not the book.
pub fn is_selling(group: &Group<'_>) -> bool {
    let said = group.whole().to_lowercase();
    group.words <= 160 && SELLING.iter().any(|mark| said.contains(mark))
}

/// Every heading of a file, from its first group to its last.
pub fn find(groups: &[Group<'_>], title: &str) -> Found {
    let mut heads: BTreeMap<usize, Head> = BTreeMap::new();
    for (at, group) in groups.iter().enumerate() {
        if group.about_the_file || group.lines.is_empty() {
            continue;
        }
        if let Some(head) = by_its_words(groups, at) {
            heads.insert(at, head);
        }
    }
    for style in [Style::Number, Style::NumberAndName] {
        if !counts_up(&heads, style) {
            heads.retain(|_, head| head.style != style);
        }
    }
    let (listed, list_ends) = in_the_contents(groups, &heads);
    let chapters = dense(groups, &heads);
    let named: Vec<usize> = (list_ends..groups.len())
        .filter(|at| !heads.contains_key(at) && stands_alone(groups, *at))
        .filter(|at| listed.contains(&lines::letters(&groups[*at].whole())))
        // "Lady Dedlock?" can be said by somebody and be a chapter as well,
        // and people sign letters with the name of a chapter.
        .filter(|at| {
            let group = &groups[*at];
            let is_said = group.whole().starts_with(['"', '\u{201c}', '\u{2018}']);
            let room_below = groups.get(at + 1).is_some_and(|next| next.gap >= 2);
            // A name under a letter has room below it too, but is short.
            let room_below = room_below && group.words >= 5;
            group.gap >= 2 || (chapters < 3 || room_below) && !is_said
        })
        // Right under "Chapter IV" it is what that chapter is called.
        .filter(|at| {
            at.checked_sub(1)
                .and_then(|before| heads.get(&before))
                .is_none_or(|before| before.style == Style::Front)
        })
        .collect();
    let matched = named
        .iter()
        .filter(|at| followed_by_prose(groups, **at))
        .count();
    if matched >= 2 {
        for at in named {
            heads.entry(at).or_insert(Head {
                style: Style::Name,
                level: 4,
                value: None,
                name_lines: 0,
            });
        }
    } else if chapters < 3 && !by_their_like(groups, &mut heads, title, lines::is_shouted) {
        by_their_like(groups, &mut heads, title, |line| {
            has_its_capitals(line) && !ends_a_sentence(line)
        });
    }
    // "Introduction" right under "I." is the name of the first chapter.
    let after_number: Vec<usize> = heads
        .iter()
        .filter(|(at, head)| {
            let before = at.checked_sub(1);
            let bare = before.is_some_and(|before| groups[before].words <= 2);
            head.style == Style::Front
                && bare
                && !is_by_another(&lines::letters(&groups[**at].whole()))
                && before
                    .and_then(|before| heads.get(&before))
                    .is_some_and(|before| {
                        before.level >= 3
                            && before.value.is_some()
                            && matches!(before.style, Style::Number | Style::Word)
                    })
        })
        .map(|(at, _)| *at)
        .collect();
    for at in after_number {
        heads.remove(&at);
    }
    // Under "Volume I" an introduction is a piece of the story. One by
    // somebody else is printed before the volume begins.
    let in_a_volume: Vec<usize> = heads
        .keys()
        .copied()
        .filter(|at| lines::letters(&groups[*at].whole()) == "introduction")
        .filter(|at| {
            at.checked_sub(1)
                .and_then(|before| heads.get(&before))
                .is_some_and(|over| over.level <= 2 && over.value == Some(1))
        })
        .filter(|at| followed_by_prose(groups, *at))
        .collect();
    for at in in_a_volume {
        heads.insert(
            at,
            Head {
                style: Style::Word,
                level: 3,
                value: None,
                name_lines: 0,
            },
        );
    }
    let titles = titles_under(groups, &heads, &listed);
    Found { at: heads, titles }
}

/// How many headings have a chapter's worth of words after them.
fn dense(groups: &[Group<'_>], heads: &BTreeMap<usize, Head>) -> usize {
    let places: Vec<usize> = heads
        .iter()
        .filter(|(_, head)| head.style != Style::Front)
        .map(|(at, _)| *at)
        .chain([groups.len()])
        .collect();
    places
        .windows(2)
        .filter(|pair| told_between(groups, pair[0] + 1, pair[1]) >= DENSE)
        .count()
}

/// The entries of the list of contents, letters only and without the numbers
/// of the pages.
///
/// Also the group after the last of them.
fn in_the_contents(
    groups: &[Group<'_>],
    heads: &BTreeMap<usize, Head>,
) -> (HashSet<String>, usize) {
    let mut found = HashSet::new();
    let start = groups.iter().take(400).position(|group| {
        let said = lines::letters(bare_first(group));
        group.words <= 5 && (said.contains("contents") || said == "listofchapters")
    });
    let Some(start) = start else {
        return (found, 0);
    };
    let limit = heads
        .iter()
        .map(|(at, _)| *at)
        .chain([groups.len()])
        .collect::<Vec<_>>()
        .windows(2)
        .find(|pair| pair[0] > start && told_between(groups, pair[0] + 1, pair[1]) >= DENSE)
        .map_or(groups.len().min(start + 400), |pair| pair[0]);
    let mut last = start;
    for (at, group) in groups.iter().enumerate().take(limit).skip(start) {
        if group.reads_as_prose() && group.words >= 25 {
            break;
        }
        // The list is over when its first entry comes round again, which is
        // the heading of the first chapter.
        let said = lines::letters(&group.whole());
        let again = at > start + 1 && group.gap >= 2 && found.contains(&said);
        // What stands under the pictures is not what the chapters are called.
        if again || said.contains("illustrations") {
            break;
        }
        last = at + 1;
        for line in &group.lines {
            // Somebody speaking in the first chapter is not in the list.
            if lines::bare(line).starts_with(['"', '\u{201c}'])
                && !line.ends_with(|last: char| last.is_ascii_digit())
            {
                continue;
            }
            let entry = lines::bare(line).trim_end_matches(|sign: char| {
                sign.is_ascii_digit()
                    || sign.is_whitespace()
                    || ".-\u{2014}\u{2026}_".contains(sign)
            });
            let letters = lines::letters(entry);
            if letters.len() >= 4 {
                found.insert(letters);
            }
            // "IV. The Letter" in the list may be "The Letter" over the
            // chapter, with its number on a line above.
            // Some lists set the number in a column of its own.
            let column = entry
                .split_once("   ")
                .filter(|(number, _)| number.len() <= 6)
                .map(|(_, rest)| rest);
            if let Some(rest) = numeral(entry).map(|(_, rest)| rest).or(column) {
                let letters = lines::letters(rest);
                if letters.len() >= 4 {
                    found.insert(letters);
                }
            }
        }
    }
    (found, last)
}

fn bare_first<'a>(group: &Group<'a>) -> &'a str {
    lines::bare(group.lines[0])
}

/// A short line by itself with room above and below.
fn stands_alone(groups: &[Group<'_>], at: usize) -> bool {
    let group = &groups[at];
    let room = |gap: usize| gap >= 1;
    !group.about_the_file
        && group.words >= 1
        && group.words <= 16
        && group.lines.len() <= 3
        && room(group.gap)
        && groups.get(at + 1).is_none_or(|next| room(next.gap))
}

fn followed_by_prose(groups: &[Group<'_>], at: usize) -> bool {
    let end = groups.len().min(at + 4);
    groups[(at + 1).min(end)..end]
        .iter()
        .any(|group| group.words >= 25)
}

/// Names of chapters that nothing numbers and no contents list: lines in
/// capitals, or with a capital to every word, that have two blank lines
/// above, if there are enough of them and there is a chapter's worth of words
/// between. Says whether there were.
fn by_their_like(
    groups: &[Group<'_>],
    heads: &mut BTreeMap<usize, Head>,
    title: &str,
    is_a_name: fn(&str) -> bool,
) -> bool {
    let own = lines::letters(title);
    let mut names: Vec<usize> = (0..groups.len())
        .filter(|at| {
            let group = &groups[*at];
            !heads.contains_key(at)
                && stands_alone(groups, *at)
                && group.gap >= 2
                && group.words <= 10
                && is_a_name(&group.whole())
                && lines::letters(&group.whole()) != own
                && !group
                    .whole()
                    .ends_with(['!', '?', ',', ';', '\u{201d}', '"'])
        })
        .collect();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for at in &names {
        *seen
            .entry(lines::letters(&groups[*at].whole()))
            .or_default() += 1;
    }
    // The same line again and again is the title at the head of every page.
    names.retain(|at| seen[&lines::letters(&groups[*at].whole())] <= 2);
    let with_end: Vec<usize> = names.iter().copied().chain([groups.len()]).collect();
    let full = with_end
        .windows(2)
        .filter(|pair| told_between(groups, pair[0] + 1, pair[1]) >= DENSE)
        .count();
    if full < 3 || full * 3 < names.len() {
        return false;
    }
    for at in names {
        heads.insert(
            at,
            Head {
                style: Style::Name,
                level: 4,
                value: None,
                name_lines: 0,
            },
        );
    }
    true
}

/// Lines that say what the piece above them is called.
fn titles_under(
    groups: &[Group<'_>],
    heads: &BTreeMap<usize, Head>,
    listed: &HashSet<String>,
) -> HashSet<usize> {
    let mut titles = HashSet::new();
    for (at, head) in heads {
        if head.style == Style::Front || head.name_lines > 0 {
            continue;
        }
        for next in at + 1..groups.len().min(at + 3) {
            let group = &groups[next];
            if heads.contains_key(&next)
                || group.words == 0
                || group.words > 16
                || group.lines.len() > 3
                || group.about_the_file
            {
                break;
            }
            let whole = group.whole();
            let plain = whole.trim_matches(['_', '=', ' ', '.']);
            let speaks = whole.starts_with(['"', '\u{201c}', '\'', '\u{2018}'])
                && !whole.ends_with(['"', '\u{201d}', '\'', '\u{2019}'])
                || whole
                    .trim_end_matches(['_', ' '])
                    .ends_with([',', ';', ':']);
            let named = lines::is_shouted(plain)
                || lines::is_titled(plain) && !ends_a_sentence(&whole)
                || listed.contains(&lines::letters(&whole))
                || lines::is_titled(plain)
                    && groups.get(next + 1).is_some_and(|after| after.gap >= 2);
            if speaks || !named {
                break;
            }
            titles.insert(next);
        }
    }
    titles
}

/// Whether a line has the capitals of a title, where only the shortest words
/// go without: "Down to the Mill".
fn has_its_capitals(line: &str) -> bool {
    let words = || {
        line.split(|sign: char| !(sign.is_alphanumeric() || "'\u{2019}".contains(sign)))
            .filter(|word| !word.is_empty())
    };
    let is_small = |word: &str| word.starts_with(char::is_lowercase);
    words().next().is_some_and(|first| !is_small(first))
        && words().any(|word| word.chars().count() >= 4 && !is_small(word))
        && words().all(|word| word.chars().count() < 4 || !is_small(word))
}

fn ends_a_sentence(line: &str) -> bool {
    line.trim_end_matches(['_', '"', '\u{201d}'])
        .ends_with(['.', '!', '?'])
}

/// A heading that can be told by its own words.
fn by_its_words(groups: &[Group<'_>], at: usize) -> Option<Head> {
    let group = &groups[at];
    let line = bare_first(group).trim_matches(['=', '_', '+', '~', '*', ' ', '(', '\u{201c}']);
    // Set wide, as the old printers did: "C H A P. IV."
    let closed;
    let line = if let Some(rest) = line.strip_prefix("C H A P") {
        closed = format!("CHAP{rest}");
        &closed
    } else {
        line
    };
    if line.is_empty() || line.len() > 160 {
        return None;
    }
    let whole = group.whole();
    let letters = lines::letters(&whole);
    if group.words <= 8 {
        if is_front(&letters) {
            return Some(Head {
                style: Style::Front,
                level: 4,
                value: None,
                name_lines: 0,
            });
        }
        if ALONE.contains(&letters.as_str()) && group.gap >= 1 {
            return Some(Head {
                style: Style::Word,
                level: 3,
                value: None,
                name_lines: 0,
            });
        }
    }
    if let Some((level, value, rest)) = division(line) {
        let short = group.lines.len() <= 4 && group.words <= 45;
        // A file may leave no blank line between "CHAPTER I" and its text.
        let runs_on = !short && group.lines.len() > 3 && rest.is_empty();
        if short || runs_on {
            return Some(Head {
                style: Style::Word,
                level,
                value,
                name_lines: name_lines(group, runs_on),
            });
        }
        return None;
    }
    // "\u{2014} II \u{2014}", "[ 4 ]" and "\u{a7} 2" are the number and nothing else.
    let plain = line.trim_matches(['\u{2014}', '\u{2013}', '-', '[', ']', ' ', '\u{a7}']);
    let line = if numeral(plain).is_some_and(|(_, rest)| rest.is_empty()) {
        plain
    } else {
        line
    };
    let (value, rest) = numeral(line)?;
    let alone = rest.trim_matches(['.', ' ', '_', ')']).is_empty();
    let under = &group.lines[1..];
    let titled = under.len() <= 2
        && under.iter().all(|line| {
            let line = lines::bare(line);
            lines::is_shouted(line) || lines::is_titled(line) && !ends_a_sentence(line)
        });
    if alone && group.gap >= 1 && titled {
        return Some(Head {
            style: Style::Number,
            level: 5,
            value: Some(value),
            name_lines: under.len(),
        });
    }
    let named = !alone
        && group.gap >= 2
        && group.lines.len() <= 3
        && group.words <= 20
        && (lines::is_shouted(rest) || lines::is_titled(rest))
        && !whole.ends_with([',', ';', '"', '\u{201d}']);
    named.then_some(Head {
        style: Style::NumberAndName,
        level: 4,
        value: Some(value),
        name_lines: group.lines.len() - 1,
    })
}

/// How many lines under "CHAPTER I" are its name and not its first sentence.
fn name_lines(group: &Group<'_>, runs_on: bool) -> usize {
    let rest = &group.lines[1..];
    if !runs_on {
        return rest.len();
    }
    rest.iter()
        .take(2)
        .take_while(|line| lines::is_shouted(lines::bare(line)))
        .count()
}

/// "Chapter IV", "PART THE SECOND", "Book First", "The Third Volume": how
/// large a piece it is, its number, and what follows on the line.
fn division(line: &str) -> Option<(u8, Option<u32>, &str)> {
    let (first, rest) = word(line)?;
    let known = |word: &str| {
        DIVISIONS
            .iter()
            .find(|(name, _)| word.eq_ignore_ascii_case(name))
            .map(|(_, level)| *level)
    };
    if let Some(level) = known(first) {
        let (value, after) = number(rest)?;
        return fits_after(after).then_some((level, value, after));
    }
    // "The Second Part", "FIRST BOOK".
    let (ordinal, rest) = if first.eq_ignore_ascii_case("the") {
        word(rest)?
    } else {
        (first, rest)
    };
    let value = ORDINALS
        .iter()
        .position(|name| ordinal.eq_ignore_ascii_case(name))?;
    let (piece, after) = word(rest)?;
    let level = known(piece)?;
    let value = u32::try_from(value).ok();
    fits_after(after).then_some((level, value, after))
}

/// Whether what comes after a number could be the rest of a heading. "Part I
/// played in this" could not.
fn fits_after(after: &str) -> bool {
    let after = after.trim_end();
    if after.trim().is_empty() {
        return true;
    }
    let sign = after.trim_start().chars().next().unwrap_or(' ');
    let marked = ".:,;-\u{2014}\u{2013}([\"\u{201c}_=".contains(sign);
    let rest = after.trim_matches(|sign: char| !sign.is_alphanumeric());
    marked && after.len() <= 150
        || lines::is_shouted(rest)
        || lines::is_titled(rest) && !ends_a_sentence(rest)
}

/// The number a heading starts with, in Roman or Arabic figures, and what
/// follows it.
pub fn numeral(line: &str) -> Option<(u32, &str)> {
    let end = line
        .find(|sign: char| !sign.is_ascii_alphanumeric())
        .unwrap_or(line.len());
    let (figure, rest) = line.split_at(end);
    let value = figures(figure)?;
    let mark = rest.trim_start().chars().next();
    let set_off = mark.is_none_or(|mark| ".:)-\u{2014}\u{2013}]_".contains(mark));
    set_off.then(|| {
        let rest = rest.trim_start_matches(|sign: char| !sign.is_alphanumeric() && sign != '_');
        (value, rest)
    })
}

/// A number after the word "Chapter", with "the" allowed before it.
fn number(text: &str) -> Option<(Option<u32>, &str)> {
    let (mut first, mut rest) = word(text)?;
    if first.eq_ignore_ascii_case("the") || first.eq_ignore_ascii_case("no") {
        (first, rest) = word(rest)?;
    }
    if let Some(value) = figures(first) {
        return Some((Some(value), rest));
    }
    if first.eq_ignore_ascii_case("last") {
        // Later than any other, so nobody takes it for the start.
        return Some((Some(MOST + 1), rest));
    }
    let spelled = |list: &[&str], word: &str| {
        list.iter()
            .position(|name| word.eq_ignore_ascii_case(name))
            .and_then(|at| u32::try_from(at).ok())
    };
    if let Some(value) = spelled(&UNITS, first).or_else(|| spelled(&ORDINALS, first)) {
        return Some((Some(value), rest));
    }
    // "Twenty-one" and "XX" are one word each, "twenty one" is two.
    let tens = spelled(&TENS, first)? * 10 + 20;
    if let Some((second, after)) = word(rest) {
        let unit = spelled(&UNITS, second).or_else(|| spelled(&ORDINALS, second));
        if let Some(unit) = unit.filter(|unit| (1..10).contains(unit)) {
            return Some((Some(tens + unit), after));
        }
    }
    Some((Some(tens), rest))
}

/// The next word and what follows it.
fn word(text: &str) -> Option<(&str, &str)> {
    let start = text.find(|sign: char| sign.is_alphanumeric())?;
    // Only spaces and light marks may come between the words of a heading.
    if text[..start].contains(['"', '\u{201c}', '?', '!']) || start > 6 {
        return None;
    }
    let text = &text[start..];
    let end = text
        .find(|sign: char| !sign.is_alphanumeric())
        .unwrap_or(text.len());
    Some(text.split_at(end))
}

fn figures(text: &str) -> Option<u32> {
    let value = if text.bytes().all(|byte| byte.is_ascii_digit()) {
        text.parse().ok()?
    } else {
        roman(text)?
    };
    (1..=MOST).contains(&value).then_some(value)
}

/// A number in Roman figures. Small letters count only when there is more
/// than one of them, so "i" and "I" at the start of a sentence differ from
/// "ii" and "II" as little as possible.
fn roman(text: &str) -> Option<u32> {
    if text.is_empty() || text.len() > 9 {
        return None;
    }
    let small = text.bytes().all(|byte| byte.is_ascii_lowercase());
    if small && text.len() < 2 && text != "i" && text != "v" && text != "x" {
        return None;
    }
    if !small && !text.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return None;
    }
    let mut total = 0_u32;
    let mut before = 0_u32;
    for byte in text.to_ascii_uppercase().bytes().rev() {
        let value = match byte {
            b'I' => 1,
            b'V' => 5,
            b'X' => 10,
            b'L' => 50,
            b'C' => 100,
            _ => return None,
        };
        if value < before {
            total = total.checked_sub(value)?;
        } else {
            total += value;
            before = value;
        }
    }
    Some(total)
}

/// Whether the numbers of one style of heading go up one at a time, or start
/// again from one, as chapters do and page numbers and dates do not.
fn counts_up(heads: &BTreeMap<usize, Head>, style: Style) -> bool {
    let values: Vec<u32> = heads
        .values()
        .filter(|head| head.style == style)
        .filter_map(|head| head.value)
        .collect();
    let steps = values
        .windows(2)
        .filter(|pair| pair[1] == pair[0] + 1 || pair[1] == 1)
        .count();
    values.len() >= 2 && values.contains(&1) && steps * 10 >= (values.len() - 1) * 7
}
