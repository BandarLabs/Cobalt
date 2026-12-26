//! Cuts a novel into the chapters its own headings mark.
//!
//! A name is shown to somebody who has finished the chapter it is first in,
//! so a chapter counted wrongly is worse here than one not counted at all.
//! Where the headings do not say, the cut errs towards the later chapter.

/// A paragraph of the book on one line. `heading` is what the file itself
/// says of it, which plain text cannot.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Paragraph {
    pub text: String,
    pub heading: bool,
}

/// A run of chapters that count from one. A book that is not divided has a
/// single part with no label.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Part {
    pub label: String,
    pub chapters: u16,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Chapters {
    pub parts: Vec<Part>,
    /// The first and the last paragraph of each chapter, and the number it is
    /// counted by from the front of the book.
    pub spans: Vec<(usize, usize, u16)>,
    /// Headings that were expected and not found.
    pub gaps: usize,
    /// Two parts would go by one name, or some of them by none. A reader
    /// could not say which of them they are in.
    pub muddled: bool,
    /// There are no chapters to go by, and the spans are tenths of the book.
    pub tenths: bool,
}

/// The most a book can be cut into and still be counted by its chapters when
/// one of them is most of the book: a tale with a short frame round it.
const FEW: usize = 3;
/// In bytes, about forty-five thousand words. Where one chapter is as long as a
/// short novel, saying which are read says too little.
const LONGEST: usize = 260_000;

impl Chapters {
    fn length_of(paragraphs: &[Paragraph]) -> usize {
        paragraphs
            .iter()
            .map(|paragraph| paragraph.text.len())
            .sum()
    }

    /// Whether a reader could count by these. Headings that are missing, or
    /// one chapter that is most of the book, mean that they were not all
    /// found.
    fn can_be_counted_by(&self, paragraphs: &[Paragraph]) -> bool {
        let chapters: usize = self
            .parts
            .iter()
            .map(|part| usize::from(part.chapters))
            .sum();
        let lengths = || {
            self.spans
                .iter()
                .map(|(from, to, _)| Self::length_of(&paragraphs[*from..*to]))
        };
        let longest = lengths().max().unwrap_or(0);
        // Most of the book is in them, and not before or between them.
        let within = lengths().sum::<usize>() * 2 > Self::length_of(paragraphs);
        within
            && !self.muddled
            && longest < LONGEST
            && (2..=MOST).contains(&chapters)
            && self.gaps * 5 <= chapters
            && (chapters <= FEW || longest * 5 <= lengths().sum::<usize>() * 3)
    }
}

/// Cuts a book with no chapters into ten pieces of a length. A paragraph is
/// in the piece it ends in, so nobody is counted as met before the page they
/// are on has been read.
fn in_tenths(paragraphs: &[Paragraph]) -> Chapters {
    let whole = &paragraphs[..end_of_book(paragraphs, paragraphs.len() / 2)];
    let length = Chapters::length_of(whole);
    let mut spans: Vec<(usize, usize, u16)> = Vec::new();
    let mut read = 0;
    for (at, paragraph) in whole.iter().enumerate() {
        read += paragraph.text.len();
        let tenth = u16::try_from((read * 10).div_ceil(length.max(1))).unwrap_or(10);
        let tenth = tenth.clamp(1, 10);
        match spans.last_mut() {
            Some(last) if last.2 == tenth => last.1 = at + 1,
            _ => spans.push((at, at + 1, tenth)),
        }
    }
    Chapters {
        parts: vec![Part {
            label: String::new(),
            chapters: 10,
        }],
        spans,
        gaps: 0,
        muddled: false,
        tenths: true,
    }
}

/// Shorter than this between two headings, and the headings are a table of
/// contents.
const SHORTEST: usize = 500;
/// The last chapter there can be, the same as a list allows.
const MOST: usize = 999;

#[derive(Clone, Debug, Eq, PartialEq)]
enum Mark {
    Division(String, usize),
    Chapter(usize),
    /// A chapter with a name in place of a number, such as an epilogue.
    Named(String),
}

/// Reads plain text with a blank line between paragraphs, leaving out what
/// Project Gutenberg puts before and after the book.
pub fn paragraphs(text: &str) -> Vec<Paragraph> {
    let mut out = Vec::new();
    let mut inside = !text.contains("*** START OF");
    let mut lines: Vec<&str> = Vec::new();
    let close = |lines: &mut Vec<&str>, out: &mut Vec<Paragraph>| {
        if !lines.is_empty() {
            out.push(Paragraph {
                // The line ends are kept: a heading and the title under it
                // are told apart by them, and so is a list of headings.
                text: plain(&lines.join("\n")),
                heading: false,
            });
            lines.clear();
        }
    };
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.starts_with("***") && line.contains(" OF TH") {
            close(&mut lines, &mut out);
            inside = line.contains("START OF");
            continue;
        }
        if !inside {
            continue;
        }
        if line.is_empty() {
            close(&mut lines, &mut out);
        } else {
            lines.push(line);
        }
    }
    close(&mut lines, &mut out);
    out
}

/// Takes out the marks a plain text puts round slanted words, and the notes
/// an editor puts in square brackets.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['_', '[']) {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        rest = after;
        if text[text.len() - after.len() - 1..].starts_with('[') {
            if let Some(end) = after.find(']').filter(|end| {
                after[..*end].bytes().all(|byte| byte.is_ascii_digit())
                    || after.starts_with("Illustration")
                    || after.starts_with("Footnote")
                    || after.starts_with("Transcriber")
            }) {
                rest = &after[end + 1..];
            } else if after.starts_with("Illustration") || after.starts_with("Footnote") {
                rest = "";
            } else {
                out.push('[');
            }
        }
    }
    out.push_str(rest);
    out.trim().to_owned()
}

fn roman(word: &str) -> Option<usize> {
    let mut total = 0;
    let mut last = usize::MAX;
    for letter in word.bytes() {
        let value = match letter.to_ascii_lowercase() {
            b'i' | b'j' => 1,
            b'v' => 5,
            b'x' => 10,
            b'l' => 50,
            b'c' => 100,
            _ => return None,
        };
        total += value;
        if value > last {
            total = total.checked_sub(2 * last)?;
        }
        last = value;
    }
    (total > 0 && word.len() < 10).then_some(total)
}

fn in_words(word: &str) -> Option<usize> {
    const SMALL: [(&str, &str); 19] = [
        ("one", "first"),
        ("two", "second"),
        ("three", "third"),
        ("four", "fourth"),
        ("five", "fifth"),
        ("six", "sixth"),
        ("seven", "seventh"),
        ("eight", "eighth"),
        ("nine", "ninth"),
        ("ten", "tenth"),
        ("eleven", "eleventh"),
        ("twelve", "twelfth"),
        ("thirteen", "thirteenth"),
        ("fourteen", "fourteenth"),
        ("fifteen", "fifteenth"),
        ("sixteen", "sixteenth"),
        ("seventeen", "seventeenth"),
        ("eighteen", "eighteenth"),
        ("nineteen", "nineteenth"),
    ];
    const TENS: [(&str, &str); 9] = [
        ("twenty", "twentieth"),
        ("thirty", "thirtieth"),
        ("forty", "fortieth"),
        ("fifty", "fiftieth"),
        ("sixty", "sixtieth"),
        ("seventy", "seventieth"),
        ("eighty", "eightieth"),
        ("ninety", "ninetieth"),
        ("hundred", "hundredth"),
    ];
    let small = |word: &str| {
        SMALL
            .iter()
            .position(|(count, place)| word == *count || word == *place)
            .map(|at| at + 1)
    };
    let tens = |word: &str| {
        TENS.iter()
            .position(|(count, place)| word == *count || word == *place)
            .map(|at| (at + 2) * 10)
    };
    if let Some((ten, one)) = word.split_once('-') {
        return Some(tens(ten)? + small(one)?);
    }
    if word == "last" || word == "final" {
        return Some(MOST + 1);
    }
    small(word).or_else(|| tens(word))
}

fn number(word: &str) -> Option<usize> {
    let word = word.trim_matches(|letter: char| !letter.is_alphanumeric());
    if word.is_empty() {
        return None;
    }
    if word.bytes().all(|byte| byte.is_ascii_digit()) {
        return word.parse().ok().filter(|value| (1..=MOST).contains(value));
    }
    in_words(&word.to_lowercase()).or_else(|| {
        // A numeral in small letters is a word more often than not.
        (word == word.to_uppercase() || word.len() > 1)
            .then(|| roman(word))
            .flatten()
    })
}

/// The number at the front of these words, and how many of them it took.
fn leading_number(words: &[&str]) -> Option<(usize, usize)> {
    let skip = usize::from(
        words
            .first()
            .is_some_and(|word| word.eq_ignore_ascii_case("the")),
    );
    let first = words.get(skip)?;
    let value = number(first)?;
    // "Chapter Twenty One", without its hyphen.
    if (20..=90).contains(&value)
        && value % 10 == 0
        && first.bytes().any(|b| b.is_ascii_alphabetic())
    {
        if let Some(more) = words
            .get(skip + 1)
            .filter(|_| roman(first).is_none())
            .and_then(|word| in_words(&word.to_lowercase()))
            .filter(|more| *more < 10)
        {
            return Some((value + more, skip + 2));
        }
    }
    Some((value, skip + 1))
}

const CHAPTERS: [&str; 9] = [
    "chapter",
    "chap",
    "chapitre",
    "letter",
    "stave",
    "canto",
    "adventure",
    "chaptee",
    "cbapter",
];
const DIVISIONS: [&str; 11] = [
    "book", "part", "volume", "vol", "phase", "epoch", "period", "tome", "act", "division",
    "fragment",
];
const NAMED: [&str; 8] = [
    "prologue",
    "epilogue",
    "conclusion",
    "finale",
    "envoi",
    "l'envoi",
    "aftermath",
    "postscript",
];

/// A heading with room round its dashes: "BOOK FIRST—A JUST MAN".
fn spaced(line: &str) -> String {
    line.replace("--", " \u{2014} ")
        .replace('\u{2014}', " \u{2014} ")
        .replace('\u{2013}', " \u{2013} ")
}

fn letters(word: &str) -> String {
    word.trim_matches(|letter: char| !letter.is_alphanumeric())
        .to_lowercase()
}

/// "Book 1 Chapter 2" and "Chapter 1.II.", which are a part and a chapter in
/// one heading.
fn mark_of_both(paragraph: &Paragraph) -> Option<(Mark, Mark)> {
    let text = paragraph.text.trim();
    if text.len() > 200 {
        return None;
    }
    let line = spaced(text.lines().next()?.trim());
    let words: Vec<&str> = line.split_whitespace().collect();
    let first = letters(words.first()?);
    if CHAPTERS.contains(&first.as_str()) {
        let (part, chapter) = words.get(1)?.split_once('.')?;
        let chapter = chapter.trim_end_matches(['.', ':']);
        let part = part.parse().ok()?;
        return Some((
            Mark::Division("Part".to_owned(), part),
            Mark::Chapter(number(chapter)?),
        ));
    }
    let at = words
        .iter()
        .position(|word| CHAPTERS.contains(&letters(word).as_str()))
        .filter(|at| (2..=5).contains(at))?;
    let alone = |words: &[&str]| {
        mark(&Paragraph {
            text: words.join(" "),
            ..*paragraph
        })
    };
    match (alone(&words[..at])?.0, alone(&words[at..])?.0) {
        (part @ Mark::Division(..), chapter @ Mark::Chapter(_)) => Some((part, chapter)),
        _ => None,
    }
}

/// What a paragraph marks the start of. `letters_too` is whether the letters
/// of a novel in letters are its chapters.
fn mark(paragraph: &Paragraph) -> Option<(Mark, bool)> {
    let text = paragraph.text.trim();
    if text.is_empty() || text.len() > 600 {
        return None;
    }
    let mut lines = text.lines();
    let mut line = spaced(lines.next().unwrap_or(text).trim());
    // The word on one line, and its number on the next.
    if CHAPTERS.contains(&letters(&line).as_str()) {
        line = format!("{line} {}", lines.next()?.trim());
    }
    let words: Vec<&str> = line.split_whitespace().take(8).collect();
    let first = letters(words.first()?);
    let is_capital = |word: &str| {
        word.chars()
            .find(|c| c.is_alphabetic())
            .is_none_or(char::is_uppercase)
    };
    if NAMED.contains(&first.as_str()) && words.len() <= 6 && is_capital(words[0]) {
        let mut label = first;
        if let Some(head) = label.get_mut(..1) {
            head.make_ascii_uppercase();
        }
        return Some((Mark::Named(label), false));
    }
    if !is_capital(words[0]) {
        return None;
    }
    // A sentence can begin with "Part of" or "Chapter two was". What follows
    // a number in a heading is a stop, a title with a capital, or nothing.
    let ends_well = |used: usize| {
        let last = words[used - 1];
        !last.ends_with(char::is_alphanumeric)
            || words.get(used).is_none_or(|next| is_capital(next))
    };
    let kind = |list: &[&str], word: &str| list.contains(&word);
    if kind(&CHAPTERS, &first) {
        // "Chapter i.", which after the word can only be a number.
        let small = || {
            let first = words.get(1)?.trim_end_matches(['.', ':']);
            matches!(first, "i" | "v" | "x").then(|| Some((roman(first)?, 1)))?
        };
        let (value, used) = leading_number(&words[1..]).or_else(small)?;
        let is_letter = first == "letter" || first == "adventure";
        return ends_well(used + 1).then_some((Mark::Chapter(value), is_letter));
    }
    if kind(&DIVISIONS, &first) {
        let (value, used) = leading_number(&words[1..])?;
        // Prose runs on; a heading is a line or two.
        if !ends_well(used + 1) || text.len() > 200 {
            return None;
        }
        let name = match first.as_str() {
            "vol" => "Volume".to_owned(),
            _ => first[..1].to_uppercase() + &first[1..],
        };
        return Some((Mark::Division(name, value), false));
    }
    // "The First Part", "Second Book".
    if words.len() <= 6 {
        if let Some((value, used)) = leading_number(&words) {
            if let Some(noun) = words.get(used).map(|word| letters(word)) {
                if used > 0
                    && kind(&DIVISIONS, &noun)
                    && in_words(&letters(words[used - 1])).is_some()
                {
                    let name = noun[..1].to_uppercase() + &noun[1..];
                    return Some((Mark::Division(name, value), false));
                }
                if noun == "chapter" {
                    return Some((Mark::Chapter(value), false));
                }
            }
        }
    }
    None
}

/// Longer words that a title leaves without a capital.
const SMALL: [&str; 12] = [
    "with", "from", "into", "upon", "over", "that", "than", "when", "under", "after", "about",
    "between",
];

/// A heading that is only a numeral, or a numeral and a title.
fn bare(paragraph: &Paragraph) -> Option<Mark> {
    let text = paragraph.text.trim();
    // Somebody saying "I" and no more is not a chapter one.
    let is_speech = text.starts_with(['"', '\u{201c}', '\u{2018}', '\'']);
    if text.is_empty() || text.len() > 160 || is_speech {
        return None;
    }
    let line = spaced(text.lines().next()?.trim());
    // "[ 4 ]". A note has no room inside its brackets.
    let line = line
        .strip_prefix("[ ")
        .and_then(|inside| inside.strip_suffix(" ]"))
        .unwrap_or(&line)
        .trim();
    let words: Vec<&str> = line.split_whitespace().collect();
    let first = words.first()?.trim_matches(|c: char| !c.is_alphanumeric());
    // "One" or "_One_" alone over a chapter.
    let alone = words.len() == 1 && first.starts_with(char::is_uppercase);
    let digits = !first.is_empty() && first.bytes().all(|byte| byte.is_ascii_digit());
    let is_numeral = digits || (first == first.to_uppercase() && roman(first).is_some());
    let spelled = alone && in_words(&first.to_lowercase()).is_some();
    if !is_numeral && !spelled {
        return None;
    }
    if words.len() > 1 {
        let stopped = words[0].ends_with(['.', ':', ')', '-', '\u{2014}'])
            || matches!(words[1], "-" | "--" | "\u{2014}" | "\u{2013}");
        // "1. The Man with the White Hair". The small words of a title are
        // not all short.
        let small = |word: &&&str| word.len() <= 3 || SMALL.contains(&letters(word).as_str());
        let title = words[1..].iter().filter(|word| !small(word)).all(|word| {
            word.chars()
                .find(|c| c.is_alphabetic())
                .is_none_or(char::is_uppercase)
        });
        let loud = line == line.to_uppercase();
        if !(stopped && title || loud && !digits && first != "I" || loud && stopped)
            || line.ends_with([',', ';'])
        {
            return None;
        }
    }
    number(first).map(Mark::Chapter)
}

/// Where the matter after the book begins, looking no earlier than `from`.
fn end_of_book(paragraphs: &[Paragraph], from: usize) -> usize {
    const AFTER: [&str; 14] = [
        "the end",
        "finis",
        "end",
        "footnotes",
        "footnote",
        "notes",
        "appendix",
        "glossary",
        "transcriber's note",
        "transcriber's notes",
        "transcriber\u{2019}s note",
        "transcriber\u{2019}s notes",
        "endnotes",
        "index",
    ];
    paragraphs
        .iter()
        .enumerate()
        .skip(from + 2)
        .find(|(_, paragraph)| {
            let line = paragraph.text.lines().next().unwrap_or_default();
            line.len() < 40 && {
                let line = line
                    .trim_matches(|letter: char| !letter.is_alphanumeric())
                    .to_lowercase();
                AFTER.contains(&line.as_str())
            }
        })
        .map_or(paragraphs.len(), |(index, _)| index)
}

struct Event {
    at: usize,
    mark: Mark,
    body: usize,
}

/// Keeps the headings that have a chapter after them.
#[allow(clippy::too_many_lines)]
fn without_contents(paragraphs: &[Paragraph], marks: &[(usize, Mark)]) -> Vec<Event> {
    let end = end_of_book(paragraphs, marks.last().map_or(0, |(at, _)| *at));
    let lengths: Vec<usize> = marks
        .iter()
        .enumerate()
        .map(|(index, (at, _))| {
            let next = marks.get(index + 1).map_or(end, |(next, _)| *next);
            paragraphs[(at + 1).min(next)..next]
                .iter()
                .map(|paragraph| paragraph.text.len())
                .sum()
        })
        .collect();
    let is_chapter = |index: usize| !matches!(marks[index].1, Mark::Division(..));
    let mut events: Vec<Event> = Vec::new();
    let mut index = 0;
    // The parts a contents page lists with their chapters under them, all in
    // one paragraph each, come round again when the book begins.
    while index < marks.len() {
        // A run of headings with hardly a word between them is a contents
        // page. One short chapter by itself is a short chapter.
        let mut stop = index;
        while stop < marks.len() && lengths[stop] < SHORTEST {
            stop += 1;
        }
        let chapters = (index..stop).filter(|at| is_chapter(*at)).count();
        // The last line of the page has the preface under it, and looks as
        // long as a chapter. The first chapter coming next gives it away.
        let numbered = |at: usize| match marks.get(at).map(|(_, mark)| mark) {
            Some(Mark::Chapter(value)) => Some(*value),
            _ => None,
        };
        let ends_page = chapters >= 2
            && numbered(stop + 1) == Some(1)
            && numbered(stop)
                .is_some_and(|value| value > 1 && numbered(stop - 1) == Some(value - 1));
        let keep = chapters < 3 && !ends_page;
        for at in index..stop {
            // The part a contents page ends with may be the book's own first.
            if keep || at + 1 == stop && !is_chapter(at) {
                events.push(Event {
                    at: marks[at].0,
                    mark: marks[at].1.clone(),
                    body: lengths[at],
                });
            }
        }
        if stop < marks.len() && !ends_page {
            events.push(Event {
                at: marks[stop].0,
                mark: marks[stop].1.clone(),
                body: lengths[stop],
            });
        }
        index = stop + 1;
    }
    // One numeral out of place between two that follow each other is not a
    // heading: a list in the text, or the pronoun on a line of its own.
    let value = |event: Option<&Event>| match event?.mark {
        Mark::Chapter(value) => Some(value),
        _ => None,
    };
    let mut index = 1;
    while index + 1 < events.len() {
        let before = value(events.get(index - 1));
        let stray = value(events.get(index)).is_some()
            && value(events.get(index)) != before.map(|value| value + 1)
            && before.is_some()
            && value(events.get(index + 1)) == before.map(|value| value + 1);
        if stray {
            events.remove(index);
        } else {
            index += 1;
        }
    }
    let mut index = 0;
    while index < events.len() {
        let again = matches!(events[index].mark, Mark::Division(..))
            && events[index + 1..]
                .iter()
                .take_while(|event| matches!(event.mark, Mark::Division(..)))
                .any(|event| event.mark == events[index].mark);
        if again {
            events.remove(index);
        } else {
            index += 1;
        }
    }
    // So does a chapter one that is followed by another chapter one.
    let mut index = 0;
    while index < events.len() {
        let next = events[index + 1..]
            .iter()
            .find(|event| matches!(event.mark, Mark::Chapter(_)));
        let parted = events
            .get(index + 1)
            .is_some_and(|event| matches!(event.mark, Mark::Division(..)));
        let again = events[index].mark == Mark::Chapter(1)
            && next.is_some_and(|next| next.mark == Mark::Chapter(1))
            && (events[index].body < SHORTEST || !parted);
        if again {
            events.remove(index);
        } else {
            index += 1;
        }
    }
    // The last line of a contents page runs on into the preface, so a
    // chapter before the first chapter one is not a chapter.
    if let Some(first) = events
        .iter()
        .position(|event| event.mark == Mark::Chapter(1))
    {
        let mut at = 0;
        events.retain(|event| {
            let front = at < first;
            at += 1;
            let is_part = matches!(event.mark, Mark::Division(..))
                || event.mark == Mark::Named("Prologue".to_owned());
            !front || is_part
        });
    }
    events
}

/// Whether a run of numbers counts up, near enough.
fn counts(events: &[Event]) -> (usize, usize) {
    let mut steps = 0;
    let mut good = 0;
    let mut last = 0;
    for event in events {
        match event.mark {
            Mark::Chapter(value) => {
                steps += 1;
                good += usize::from(value == last + 1 || value == 1);
                last = value;
            }
            Mark::Division(..) | Mark::Named(_) => {}
        }
    }
    (good, steps)
}

/// Where a list of notes on the text begins, after the last chapter: numbers
/// that start again with next to nothing under them.
fn where_notes_begin(paragraphs: &[Paragraph], events: &[Event]) -> Option<usize> {
    let mut last = 0;
    let mut restart = None;
    for event in events {
        match event.mark {
            Mark::Chapter(value) => {
                if value == 1 && last > 5 {
                    restart = Some(event.at);
                }
                last = value;
            }
            Mark::Division(..) | Mark::Named(_) => last = 0,
        }
    }
    let at = restart.or_else(|| {
        // After an epilogue, a single run of notes.
        let at = events
            .iter()
            .rposition(|event| matches!(event.mark, Mark::Named(_)))?;
        let next = events.get(at + 1)?;
        (next.mark == Mark::Chapter(1)).then_some(next.at)
    })?;
    let whole = Chapters::length_of(paragraphs);
    (at > 0 && Chapters::length_of(&paragraphs[at..]) * 20 < whole).then_some(at)
}

/// Leaves out a postscript or an interlude in the middle of a run of
/// chapters: what comes after it is not a new part.
fn without_interludes(events: Vec<Event>) -> Vec<Event> {
    let number = |event: &Event| match event.mark {
        Mark::Chapter(value) => Some(value),
        _ => None,
    };
    let inside: Vec<bool> = (0..events.len())
        .map(|at| {
            let before = at.checked_sub(1).and_then(|at| number(&events[at]));
            let after = events.get(at + 1).and_then(number);
            matches!(events[at].mark, Mark::Named(_))
                && before.is_some_and(|before| after == Some(before + 1))
        })
        .collect();
    events
        .into_iter()
        .zip(inside)
        .filter_map(|(event, inside)| (!inside).then_some(event))
        .collect()
}

/// Lays the headings out as parts and numbered chapters.
#[allow(clippy::too_many_lines)]
fn laid_out(paragraphs: &[Paragraph], events: &[Event]) -> Chapters {
    let mut chapters = Chapters::default();
    let last_event = events.last().map_or(0, |event| event.at);
    let end = end_of_book(paragraphs, last_event);
    let (good, steps) = counts(events);
    let _ = good;
    // Chapters that go on counting from one part to the next are one run,
    // and the parts are left out: "Book 2, chapter 1" would be a chapter the
    // book calls nine.
    let restarts = events
        .iter()
        .filter(|event| event.mark == Mark::Chapter(1))
        .count();
    let divisions = events
        .iter()
        .filter(|event| matches!(event.mark, Mark::Division(..)))
        .count();
    let runs_on = restarts <= 1 && steps > 0;
    let mut labels: Vec<(usize, String)> = Vec::new();
    let mut fresh = true;
    let mut last = 0;
    let mut unlabelled = 0;
    for (index, event) in events.iter().enumerate() {
        let until = events.get(index + 1).map_or(end, |next| next.at);
        match &event.mark {
            Mark::Division(name, value) => {
                if runs_on {
                    continue;
                }
                let depth = labels
                    .iter()
                    .position(|(_, held)| held == name)
                    .unwrap_or(labels.len());
                labels.truncate(depth);
                labels.push((*value, name.clone()));
                fresh = true;
            }
            Mark::Named(label) => {
                let is_front = label == "Prologue";
                // An epilogue may itself have chapters, and then it is a part.
                let has_chapters = event.body < SHORTEST
                    && events
                        .get(index + 1)
                        .is_some_and(|next| next.mark == Mark::Chapter(1));
                if is_front && !chapters.spans.is_empty() && divisions == 0
                    || event.body < SHORTEST && !has_chapters
                {
                    continue;
                }
                if has_chapters {
                    labels = vec![(0, label.clone())];
                    fresh = true;
                    continue;
                }
                chapters.parts.push(Part {
                    label: label.clone(),
                    chapters: 1,
                });
                let number = total(&chapters.parts);
                chapters.spans.push((event.at + 1, until, number));
                fresh = true;
                if !is_front {
                    labels.clear();
                }
            }
            Mark::Chapter(value) => {
                let mut value = if *value > MOST { last + 1 } else { *value };
                if fresh || value == 1 && last > 1 {
                    // A second run with no heading of its own.
                    let label = if labels.is_empty() || !fresh {
                        if runs_on || restarts <= 1 {
                            String::new()
                        } else {
                            unlabelled += 1;
                            format!("Part {unlabelled}")
                        }
                    } else {
                        named(&labels)
                    };
                    let again = chapters
                        .parts
                        .iter()
                        .any(|part| !label.is_empty() && part.label == label);
                    chapters.muddled |= again || unlabelled > 0 && divisions > 0;
                    chapters.parts.push(Part { label, chapters: 0 });
                    last = 0;
                    fresh = false;
                }
                let next_number = events[index + 1..]
                    .iter()
                    .find_map(|event| match event.mark {
                        Mark::Chapter(value) => Some(value),
                        _ => None,
                    });
                if value != last + 1 && (value <= last || next_number == Some(last + 2)) {
                    // A misprinted number between two that are right.
                    chapters.gaps +=
                        usize::from(next_number != Some(last + 2) && next_number.is_some());
                    value = last + 1;
                }
                if value > last + 1 {
                    let missed = value - last - 1;
                    chapters.gaps += missed;
                    if missed > 5 {
                        value = last + 1;
                    } else if last > 0 {
                        // The chapter before holds the missing ones too. It
                        // is counted as the last of them, so that nobody is
                        // shown before they are read about.
                        if let Some(span) = chapters.spans.last_mut() {
                            span.2 += u16::try_from(missed).unwrap_or(0);
                        }
                    }
                }
                if let Some(part) = chapters.parts.last_mut() {
                    part.chapters = u16::try_from(value).unwrap_or(u16::MAX);
                }
                last = value;
                let number = total(&chapters.parts);
                chapters.spans.push((event.at, until, number));
            }
        }
    }
    chapters.parts.retain(|part| part.chapters > 0);
    if chapters.parts.len() == 1 && chapters.parts[0].chapters > 1 {
        chapters.parts[0].label.clear();
    }
    chapters
}

fn total(parts: &[Part]) -> u16 {
    parts
        .iter()
        .fold(0_u16, |total, part| total.saturating_add(part.chapters))
}

fn named(labels: &[(usize, String)]) -> String {
    let mut out = String::new();
    for (value, name) in labels {
        if !out.is_empty() {
            out.push_str(", ");
        }
        let name = if out.is_empty() {
            name.clone()
        } else {
            name.to_lowercase()
        };
        out.push_str(&name);
        if *value > MOST {
            out.insert_str(0, "Last ");
        } else if *value > 0 {
            out.push_str(&format!(" {value}"));
        }
    }
    out
}

/// The headings of a book that gives its chapters titles and no numbers, by
/// its contents page or by what its file calls headings.
fn by_title(paragraphs: &[Paragraph]) -> Vec<(usize, Mark)> {
    let key = |text: &str| -> String {
        text.lines()
            .next()
            .unwrap_or_default()
            .trim_end_matches(|c: char| c.is_ascii_digit() || c.is_whitespace() || c == '.')
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let contents = paragraphs.iter().take(400).position(|paragraph| {
        let key = key(&paragraph.text);
        key == "contents" || key == "tableofcontents"
    });
    if let Some(start) = contents {
        let mut titles: Vec<String> = Vec::new();
        let mut at = start + 1;
        'list: for (index, paragraph) in paragraphs.iter().enumerate().skip(start).take(200) {
            for line in paragraph.text.lines() {
                let key = key(line);
                // The first title come round again is where the book begins.
                if key.len() > 80 || titles.contains(&key) {
                    at = index;
                    break 'list;
                }
                if (3..80).contains(&key.len()) && key != "contents" && key != "page" {
                    titles.push(key);
                }
            }
        }
        let mut found: Vec<(usize, Mark)> = Vec::new();
        for title in &titles {
            let last_line = paragraphs[at.min(paragraphs.len())..]
                .iter()
                .position(|paragraph| paragraph.text.len() < 120 && key(&paragraph.text) == *title);
            if let Some(ahead) = last_line {
                at += ahead + 1;
                // "Part II" is a line of its own in the contents, and holds
                // the chapters under it.
                let part = mark(&paragraphs[at - 1])
                    .map(|(mark, _)| mark)
                    .filter(|mark| matches!(mark, Mark::Division(..)));
                found.push((at - 1, part.unwrap_or(Mark::Chapter(0))));
            }
        }
        if found.len() >= 3 {
            return found;
        }
    }
    paragraphs
        .iter()
        .enumerate()
        .filter(|(_, paragraph)| paragraph.heading)
        .map(|(index, _)| (index, Mark::Chapter(0)))
        .collect()
}

/// Whether a paragraph is a list of headings, as a contents page is when its
/// lines are not set apart.
fn is_list(paragraph: &Paragraph) -> bool {
    paragraph
        .text
        .lines()
        .skip(1)
        .filter(|line| {
            let line = Paragraph {
                text: (*line).to_owned(),
                heading: false,
            };
            mark(&line).is_some() || bare(&line).is_some()
        })
        .take(2)
        .count()
        == 2
}

/// Finds the chapters of a book.
///
/// Read in turn as numbered chapters, then letters, then bare numerals, then
/// the titles of a contents page, until one of them counts up.
pub fn chapters(paragraphs: &[Paragraph]) -> Chapters {
    let marked = by_headings(paragraphs);
    if marked.can_be_counted_by(paragraphs) {
        marked
    } else {
        in_tenths(paragraphs)
    }
}

/// Drops the sections of chapters, which are numbered from one again in each:
/// a "Part 1" that is inside a chapter does not hold any.
fn without_sections(marks: &mut Vec<(usize, Mark)>) {
    let chapters = marks
        .iter()
        .filter(|(_, mark)| matches!(mark, Mark::Chapter(_)))
        .count();
    let mut firsts: Vec<(String, usize, usize)> = Vec::new();
    for (_, mark) in marks.iter() {
        if let Mark::Division(name, number) = mark {
            let first = usize::from(*number == 1);
            match firsts.iter_mut().find(|(held, ..)| held == name) {
                Some((_, all, ones)) => {
                    *all += 1;
                    *ones += first;
                }
                None => firsts.push((name.clone(), 1, first)),
            }
        }
    }
    marks.retain(|(_, mark)| match mark {
        Mark::Division(name, _) => !firsts.iter().any(|(held, all, ones)| {
            held == name && *ones >= 3 && *all > chapters && chapters >= 3
        }),
        _ => true,
    });
}

fn by_headings(paragraphs: &[Paragraph]) -> Chapters {
    let mut plain = Vec::new();
    let mut with_letters = Vec::new();
    let mut part = None;
    for (index, paragraph) in paragraphs.iter().enumerate() {
        if let Some((held, chapter)) = mark_of_both(paragraph).filter(|_| !is_list(paragraph)) {
            // The part is said again over every chapter of it.
            if part.as_ref() != Some(&held) {
                plain.push((index, held.clone()));
                with_letters.push((index, held.clone()));
                part = Some(held);
            }
            plain.push((index, chapter.clone()));
            with_letters.push((index, chapter));
        } else if let Some((mark, is_letter)) = mark(paragraph).filter(|_| !is_list(paragraph)) {
            if matches!(mark, Mark::Division(..)) {
                part = Some(mark.clone());
            }
            if !is_letter {
                plain.push((index, mark.clone()));
            }
            with_letters.push((index, mark));
        }
    }
    without_sections(&mut plain);
    without_sections(&mut with_letters);
    let enough = |events: &[Event]| {
        let (good, steps) = counts(events);
        steps >= 3 && good * 10 >= steps * 7
    };
    let mut events = without_contents(paragraphs, &plain);
    if !enough(&events) {
        events = without_contents(paragraphs, &with_letters);
    }
    if !enough(&events) {
        let mut marks: Vec<(usize, Mark)> = plain
            .into_iter()
            .filter(|(_, mark)| !matches!(mark, Mark::Chapter(_)))
            .collect();
        marks.extend(
            paragraphs
                .iter()
                .enumerate()
                .filter_map(|(index, paragraph)| Some((index, bare(paragraph)?)))
                .filter(|(index, _)| !is_list(&paragraphs[*index])),
        );
        marks.sort_by_key(|(at, _)| *at);
        marks.dedup_by_key(|(at, _)| *at);
        events = without_contents(paragraphs, &marks);
    }
    if !enough(&events) {
        let mut found = without_contents(paragraphs, &by_title(paragraphs));
        let chapters = found
            .iter_mut()
            .filter(|event| matches!(event.mark, Mark::Chapter(_)));
        for (index, event) in chapters.enumerate() {
            event.mark = Mark::Chapter(index + 1);
        }
        if found.len() >= 3 {
            events = found;
        }
    }
    if !enough(&events) {
        return Chapters::default();
    }
    if let Some(end) = where_notes_begin(paragraphs, &events) {
        return by_headings(&paragraphs[..end]);
    }
    let events = without_interludes(events);
    laid_out(paragraphs, &events)
}

#[cfg(test)]
mod tests;
