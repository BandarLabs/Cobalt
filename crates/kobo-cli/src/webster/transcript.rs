//! Reading the transcription back into the entries it was typed out from.

use std::collections::HashMap;

use crate::stardict;

/// One paragraph of an entry, and what it is.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Line {
    /// How the word is said, what part of speech it is, and its forms.
    Head(String),
    Origin(String),
    Sense {
        number: String,
        subject: String,
        text: String,
    },
    Quotation {
        text: String,
        writer: String,
    },
    Note(String),
    Synonyms(String),
    /// A word made from this one, or a phrase with it.
    Phrase(String),
}

impl Line {
    /// The words a line that carries on from this one is added to.
    fn text(&mut self) -> &mut String {
        match self {
            Self::Head(text)
            | Self::Origin(text)
            | Self::Note(text)
            | Self::Synonyms(text)
            | Self::Phrase(text)
            | Self::Sense { text, .. }
            | Self::Quotation { text, .. } => text,
        }
    }

    pub fn said(&self) -> &str {
        match self {
            Self::Head(text)
            | Self::Origin(text)
            | Self::Note(text)
            | Self::Synonyms(text)
            | Self::Phrase(text)
            | Self::Sense { text, .. }
            | Self::Quotation { text, .. } => text,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Entry {
    /// Every spelling the entry is headed by, in the case the page prints.
    pub heads: Vec<String>,
    pub lines: Vec<Line>,
}

/// The width the text was wrapped to.
const WRAP: usize = 69;

/// A headword line, the lines under it, and the paragraphs that follow.
struct Raw<'a> {
    first: String,
    rest: Vec<&'a str>,
    blocks: Vec<Vec<&'a str>>,
}

pub(super) fn read(book: &str) -> Vec<Entry> {
    let raw = divided(book);
    let mut writers = Writers::default();
    for entry in &raw {
        for block in &entry.blocks {
            for piece in joined(block).iter().skip(1) {
                writers.learn(&stardict::one_line(piece));
            }
        }
    }
    raw.iter().map(|raw| entry(raw, &writers)).collect()
}

/// Splits the book into entries at its headword lines.
///
/// A line of capitals is a headword when what stands under it begins with
/// the same word, spelled as it is said. That is what tells one from a
/// heading or a line of capitals in the middle of a definition.
fn divided(book: &str) -> Vec<Raw<'_>> {
    let mut blocks: Vec<Vec<&str>> = vec![Vec::new()];
    for line in book.lines().map(str::trim_end) {
        match blocks.last_mut() {
            Some(block) if !line.is_empty() => block.push(line),
            Some(block) if !block.is_empty() => blocks.push(Vec::new()),
            _ => {}
        }
    }
    let mut entries: Vec<Raw<'_>> = Vec::new();
    for block in blocks.into_iter().filter(|block| !block.is_empty()) {
        if in_capitals(block[0]) && block.len() > 1 {
            let mut first = block[0].to_owned();
            let mut rest = &block[1..];
            // A list of spellings can itself be wrapped.
            while rest.len() > 1
                && (first.ends_with(';')
                    || in_capitals(rest[0])
                        && rest[0].chars().count() > 3
                        && first.contains("; ")
                        && !rest[0].contains('.'))
            {
                first = format!("{first} {}", rest[0]);
                rest = &rest[1..];
            }
            let under = plain(&rest[..rest.len().min(3)].join(" "));
            let heads_it = first.split(';').map(plain).any(|word| {
                !word.is_empty()
                    && (word.get(..2).unwrap_or(&word) == under.get(..2).unwrap_or(&under)
                        || under.contains(&word))
            });
            if heads_it {
                entries.push(Raw {
                    first,
                    rest: rest.to_vec(),
                    blocks: Vec::new(),
                });
                continue;
            }
        }
        // The capital that heads each letter of the alphabet is left out.
        if block.len() == 1 && block[0].chars().count() < 3 {
            continue;
        }
        if let Some(entry) = entries.last_mut() {
            entry.blocks.push(block);
        }
    }
    entries
}

fn in_capitals(line: &str) -> bool {
    line.bytes().any(|byte| byte.is_ascii_uppercase())
        && !line.bytes().any(|byte| byte.is_ascii_lowercase())
}

/// The letters and digits of a word alone, without case or accents, which is
/// how a headword is matched to the line that says it.
pub(super) fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_ascii_alphanumeric() {
            out.push(character.to_ascii_lowercase());
        } else {
            out.push_str(unaccented(character).unwrap_or_default());
        }
    }
    out
}

/// A letter that carries a mark or is two letters in one, as plain letters.
/// The text uses none past the first two hundred and fifty-six characters.
pub(super) const fn unaccented(character: char) -> Option<&'static str> {
    Some(match character {
        'à'..='å' | 'À'..='Å' => "a",
        'æ' | 'Æ' => "ae",
        'ç' | 'Ç' => "c",
        'è'..='ë' | 'È'..='Ë' => "e",
        'ì'..='ï' | 'Ì'..='Ï' => "i",
        'ð' | 'Ð' => "d",
        'ñ' | 'Ñ' => "n",
        'ò'..='ö' | 'Ò'..='Ö' | 'ø' | 'Ø' => "o",
        'œ' | 'Œ' => "oe",
        'ß' => "ss",
        'þ' | 'Þ' => "th",
        'ù'..='ü' | 'Ù'..='Ü' => "u",
        'ý' | 'ÿ' | 'Ý' => "y",
        _ => return None,
    })
}

/// Puts wrapped lines back into paragraphs.
///
/// A line that stops while the next line's first word would still have
/// fitted was ended on purpose, and that is where a quotation, a phrase or a
/// lettered sense begins.
fn joined(lines: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut before = 0;
    for line in lines {
        let first = line.split(' ').next().unwrap_or_default();
        match out.last_mut() {
            Some(last) if !line.starts_with(' ') && before + 1 + first.chars().count() > WRAP => {
                if !broken(last, first) {
                    last.push(' ');
                }
                last.push_str(line);
            }
            _ => out.push((*line).to_owned()),
        }
        before = line.chars().count();
    }
    out
}

/// Whether a line ended at the hyphen of a word: "self-" and "control".
fn broken(line: &str, next: &str) -> bool {
    line.strip_suffix('-')
        .is_some_and(|line| line.ends_with(|c: char| c.is_ascii_lowercase()))
        && next.starts_with(|c: char| c.is_ascii_lowercase())
        && !matches!(next, "and" | "or")
}

/// Whether a character is part of a word: a letter or a digit of any script.
fn wordy(character: char) -> bool {
    character == '_' || character.is_alphanumeric()
}

/// Words that have lost their first letters, whose mark is an apostrophe and
/// not the opening of a quotation.
const CLIPPED: &[&str] = &[
    "t", "s", "d", "ll", "re", "ve", "tis", "twas", "twere", "twill", "em", "gainst", "neath",
    "scape", "fore", "mongst",
];

/// Printed quotation marks for typewritten ones.
fn curly(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut before = None;
    for (at, character) in text.char_indices() {
        let opens = before
            .is_none_or(|before: char| before.is_whitespace() || matches!(before, '(' | '[' | '—'));
        let marked = match character {
            '"' if opens => '“',
            '"' => '”',
            '\'' => {
                let rest = &text[at + 1..];
                let word = &rest[..rest.find(|c| !wordy(c)).unwrap_or(rest.len())];
                let opens = opens || before == Some('"') && out.ends_with('“');
                if opens && !word.is_empty() && !CLIPPED.contains(&word) {
                    '‘'
                } else {
                    '’'
                }
            }
            _ => character,
        };
        out.push(marked);
        before = Some(character);
    }
    out
}

/// Spacing and dashes the way the page had them.
fn tidy(text: &str) -> String {
    let text = text
        .replace("(#)", "")
        .replace("(# emph. #)", "")
        // The label the transcription gives an origin, left in the middle of
        // some other line. The page has only the brackets.
        .replace("Etym:", "")
        .replace("--", " — ");
    let mut out = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        let closes = word.starts_with([',', ';', ':', '!', '?', '.', ')', ']']);
        if !out.is_empty() && !closes && !out.ends_with(['(', '[']) {
            out.push(' ');
        }
        out.push_str(word);
    }
    // A bracket whose contents the transcription lost.
    for empty in ["()", "(,)", "(;)", "(.)"] {
        if out.contains(empty) {
            out = out.replace(empty, "");
        }
    }
    curly(&stardict::one_line(&out))
}

const STRESSES: [char; 3] = ['*', '`', '"'];

/// Syllables and stresses in print: a dot between syllables, one stroke
/// after the strong one and two after a weaker one.
fn spoken(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(char::is_alphabetic) {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let run = rest
            .find(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '.' | '(' | ')'))
            .unwrap_or(rest.len());
        let end = match rest[..run].rfind(STRESSES) {
            // Dots are part of the word from its last mark on.
            Some(mark) => rest[mark..]
                .find(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')'))
                .map_or(rest.len(), |end| mark + end),
            None => run,
        };
        let mut letters = rest[..end].chars().peekable();
        while let Some(letter) = letters.next() {
            let mark = match (letter, letters.peek()) {
                ('*', Some('`' | '"')) => letters.next().unwrap_or(letter),
                _ => letter,
            };
            let stroke = match mark {
                '`' => '″',
                '"' => '′',
                '*' => '·',
                _ => {
                    out.push(mark);
                    continue;
                }
            };
            out.push(stroke);
            if stroke != '·' && letters.peek() == Some(&'*') {
                letters.next();
            }
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// The spellings of a headword in the case the page prints them in.
///
/// The transcription sets headwords in capitals. The line below spells the
/// same word with capitals of its own, so the case is taken from there. A
/// word that line does not carry is set small, with a capital first letter
/// as every headword in the book has.
fn shown_heads(first: &str, grammar: &str) -> Vec<String> {
    let grammar = grammar.replace(STRESSES, "");
    let words: Vec<&str> = grammar
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')'))
        .filter(|word| !word.is_empty())
        .collect();
    let mut out: Vec<String> = Vec::new();
    for head in first.split(';').map(str::trim) {
        let letters = plain(head);
        if letters.is_empty() {
            continue;
        }
        let count = head.split_whitespace().count();
        let said = words
            .windows(count)
            .map(|words| words.join(" ").trim_end_matches('.').to_owned())
            .find(|said| plain(said) == letters);
        let mut shown = said.unwrap_or_else(|| head.to_lowercase());
        if head.ends_with('-') && !shown.ends_with('-') {
            shown.push('-');
        }
        let shown = capitalised(&shown);
        if !out.contains(&shown) {
            out.push(shown);
        }
    }
    out
}

pub(super) fn capitalised(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// Everything in `text` after the bracket it opens with, and the inside of
/// the bracket, when `text` opens with one.
fn bracketed(text: &str) -> Option<(&str, &str)> {
    text.strip_prefix('(')?.split_once(')')
}

/// The field a sense belongs to, "(Mus.)", and what follows it.
fn subject(text: &str) -> Option<(&str, &str)> {
    let (name, rest) = bracketed(text)?;
    let fits = name.starts_with(|c: char| c.is_ascii_uppercase())
        && name
            .chars()
            .all(|c| wordy(c) || matches!(c, '.' | '&' | ',' | '\'' | ' '));
    let mut short = name;
    // One field is a word or two; several are joined by "&" or "or".
    while short.chars().count() > 30 {
        short = ["&", " or ", " and "]
            .iter()
            .filter_map(|word| short.rfind(word))
            .max()
            .map(|at| short[..at].trim_end())?;
    }
    fits.then(|| (name, rest.trim_start()))
}

/// The field named at the end of a line, "(Bot.)", and what is before it.
fn last_subject(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_end();
    let open = text.rfind('(')?;
    let name = text[open + 1..].strip_suffix(')')?;
    let abbreviation = name.split_once('.')?.0;
    let mut letters = abbreviation.chars();
    let fits = letters.next().is_some_and(|c| c.is_ascii_uppercase())
        && (1..=12).contains(&letters.clone().count())
        && letters.all(|c| c.is_ascii_lowercase() || matches!(c, 'ë' | 'ö' | 'é'))
        && name[abbreviation.len() + 1..]
            .split([' ', '.'])
            .all(|word| {
                matches!(word, "" | "&" | "or" | "and")
                    || word.starts_with(|c: char| c.is_ascii_uppercase()) && word.chars().all(wordy)
            });
    fits.then(|| (text[..open].trim_end(), name))
}

/// "(a) " at the head of a part of a sense.
fn lettered(text: &str) -> Option<(&str, &str)> {
    let (letter, rest) = bracketed(text)?;
    (letter.len() == 1
        && letter.bytes().all(|byte| byte.is_ascii_lowercase())
        && rest.starts_with(char::is_whitespace))
    .then(|| (&text[..3], rest.trim_start()))
}

/// "12. " at the head of a sense, and the rest of the line. The numbers of a
/// date or a sum are larger than any word has senses.
fn numbered(text: &str) -> Option<(&str, &str)> {
    let digits = text.find(|c: char| !c.is_ascii_digit())?;
    let rest = text[digits..].strip_prefix('.')?;
    let number = &text[..digits];
    number
        .parse::<u32>()
        .is_ok_and(|number| number < 80)
        .then(|| (number, rest.trim()))
}

const TITLES: &[&str] = &[
    "Sir", "Bp", "Abp", "Dr", "Mrs", "Mr", "Lord", "Lady", "Dean", "Archbp", "Miss", "Capt", "Rev",
    "St", "Prof", "Gen",
];

/// Whether this is how the book signs a quotation: a title, up to three
/// names or initials, and perhaps the work in brackets.
fn is_writer(text: &str) -> bool {
    let titled = TITLES.iter().any(|title| {
        text.strip_prefix(title)
            .map(|rest| rest.strip_prefix('.').unwrap_or(rest))
            .and_then(|rest| rest.strip_prefix(' '))
            .is_some_and(is_name)
    });
    titled || is_name(text)
}

/// Whether this comes before a surname: an initial, or a title.
fn opens_a_name(word: &str) -> bool {
    word.strip_suffix('.').is_some_and(|word| {
        TITLES.contains(&word)
            || word.len() == 1 && word.starts_with(|c: char| c.is_ascii_uppercase())
    })
}

fn is_name(text: &str) -> bool {
    let mut rest = text;
    let mut names = 0;
    while names < 3 && rest.starts_with(|c: char| c.is_ascii_uppercase()) {
        let end = rest
            .find(|c| !(wordy(c) || matches!(c, '\'' | '’')))
            .unwrap_or(rest.len());
        rest = &rest[end..];
        rest = rest.strip_prefix('.').unwrap_or(rest);
        rest = rest.strip_prefix(' ').unwrap_or(rest);
        names += 1;
    }
    names > 0 && ends_with_work(rest)
}

/// Nothing more than a work in brackets and a full stop.
fn ends_with_work(rest: &str) -> bool {
    let rest = match bracketed(rest) {
        Some((work, after)) if is_work(work) => after,
        _ => rest,
    };
    matches!(rest, "" | ".")
}

fn is_work(work: &str) -> bool {
    !work.is_empty() && work.chars().all(|c| wordy(c) || " .,'’:&-".contains(c))
}

/// Whether this names a verse of the Bible: "1 Cor. xv. 10".
fn is_verse(text: &str) -> bool {
    fn after(text: &str) -> Option<&str> {
        let text = text
            .strip_prefix(['1', '2', '3'])
            .and_then(|rest| rest.strip_prefix(' '))
            .unwrap_or(text);
        let book = text.strip_prefix(|c: char| c.is_ascii_uppercase())?;
        let rest = book.trim_start_matches(|c: char| c.is_ascii_lowercase());
        if rest.len() == book.len() {
            return None;
        }
        let chapter = rest.strip_prefix('.').unwrap_or(rest).strip_prefix(' ')?;
        let rest = chapter.trim_start_matches(['i', 'v', 'x', 'l', 'c']);
        if rest.len() == chapter.len() {
            return None;
        }
        let verse = rest.strip_prefix(". ")?;
        verse.starts_with(|c: char| c.is_ascii_digit()).then(|| {
            verse.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '-' | ',' | ' '))
        })
    }
    after(text).is_some_and(|rest| {
        let rest = rest.strip_prefix('.').unwrap_or(rest);
        ends_with_work(rest.trim_start()) && rest.trim_start() != "."
    })
}

/// "Annular eclipse. (Astron.) See under Annular." and "Dog ape (Zoöl.), a
/// male ape.": a phrase and what it means, and nobody's quotation.
fn is_phrase(text: &str) -> bool {
    if !text.starts_with(|c: char| c.is_ascii_uppercase()) {
        return false;
    }
    let end = text
        .find(|c| !(wordy(c) || matches!(c, '\'' | '’' | ' ' | '-')))
        .unwrap_or(text.len());
    let (name, rest) = text.split_at(end);
    if !(3..=45).contains(&name.trim_end().chars().count()) {
        return false;
    }
    let field = |rest: &str| {
        bracketed(rest).is_some_and(|(field, _)| {
            field.chars().count() > 1
                && field.starts_with(|c: char| c.is_ascii_uppercase())
                && field
                    .chars()
                    .all(|c| wordy(c) || matches!(c, '.' | ' ' | '&'))
        })
    };
    if name.ends_with(' ') && field(rest) {
        return true;
    }
    let after = rest.strip_prefix([',', '.']).unwrap_or(rest);
    if after.strip_prefix(' ').is_some_and(field) {
        return true;
    }
    rest.strip_prefix(", ").is_some_and(|means| {
        let word = &means[..means.find(|c| !wordy(c)).unwrap_or(means.len())];
        matches!(
            word,
            "a" | "an" | "the" | "to" | "see" | "one" | "any" | "in" | "same" | "that"
        )
    })
}

/// Who is quoted. A name counts once it signs enough quotations that it
/// cannot be the last words of one.
#[derive(Default)]
struct Writers {
    seen: HashMap<String, usize>,
}

impl Writers {
    const ENOUGH: usize = 4;

    fn seen(&self, name: &str) -> usize {
        self.seen
            .get(name.trim_end_matches('.'))
            .copied()
            .unwrap_or(0)
    }

    fn knows(&self, name: &str) -> bool {
        self.seen(name) >= Self::ENOUGH
    }

    /// Whether `text` is a signature and nothing else.
    fn names(&self, text: &str) -> bool {
        is_verse(text)
            || self.knows(text)
            || text.rsplit_once(' ').is_some_and(|(before, last)| {
                before.split(' ').all(opens_a_name) && self.knows(last)
            })
    }

    /// Every way of dividing `text` into words and a signature, the longest
    /// signature first: "Sir W. Scott." ends three sentences.
    fn signed(text: &str) -> Vec<(&str, &str)> {
        let mut breaks = Vec::new();
        let mut before = None;
        let mut letters = text.char_indices().peekable();
        while let Some((at, letter)) = letters.next() {
            let after = letters.peek().map(|&(_, next)| next);
            if letter == ' '
                && before.is_some_and(|c| matches!(c, '.' | '!' | '?' | '"' | '\'' | ']'))
                && after.is_some_and(|c| c.is_ascii_uppercase() || c == '(')
            {
                breaks.push(at);
            }
            before = Some(letter);
        }
        breaks[breaks.len().saturating_sub(5)..]
            .iter()
            .map(|&at| (&text[..at], &text[at + 1..]))
            .filter(|(_, tail)| is_writer(tail) || is_verse(tail))
            .collect()
    }

    fn learn(&mut self, text: &str) {
        for (_, name) in Self::signed(text) {
            *self
                .seen
                .entry(name.trim_end_matches('.').to_owned())
                .or_default() += 1;
        }
    }

    fn split<'a>(&self, text: &'a str) -> Option<(&'a str, &'a str)> {
        let (said, name) = Self::signed(text)
            .into_iter()
            .find(|(_, name)| is_verse(name) || self.knows(name))?;
        // "J. Taylor" signs too seldom to be known, and "Taylor" does not.
        let mut said = said;
        while let Some((before, piece)) = said.rsplit_once(' ') {
            if !(opens_a_name(piece) && before.ends_with(['.', '!', '?', '"'])) {
                break;
            }
            said = before.trim_end();
        }
        let start = if is_verse(name) {
            text.len() - name.len()
        } else {
            said.len()
        };
        Some((text[..start].trim_end(), text[start..].trim_start()))
    }

    /// The same for a line already known to be a quotation, where a name
    /// seen only once or twice is still a name.
    fn guess<'a>(&self, text: &'a str) -> (&'a str, &'a str) {
        let spaces = || text.match_indices(' ').map(|(at, _)| at);
        if let Some(at) = spaces().find(|&at| is_verse(&text[at + 1..])) {
            return (text[..at].trim_end(), &text[at + 1..]);
        }
        // The transcription dropped many question marks, and with them the
        // break between the question and the name after it.
        let unmarked = spaces()
            .rev()
            .filter(|&at| text[..at].ends_with(wordy) && text[..at].chars().count() >= 13)
            .map(|at| (&text[..at], &text[at + 1..]))
            .find(|(_, name)| {
                (4..=18).contains(&name.chars().count())
                    && name.ends_with('.')
                    && name.starts_with(|c: char| c.is_ascii_uppercase())
                    && name.chars().all(|c| wordy(c) || matches!(c, '.' | ' '))
            });
        if let Some(found) = unmarked.filter(|(_, name)| self.seen(name) >= 40) {
            return found;
        }
        Self::signed(text)
            .into_iter()
            .find(|(said, name)| {
                said.split_whitespace().count() >= 4 && name.split_whitespace().count() <= 4
            })
            .unwrap_or((text, ""))
    }
}

/// An origin whose last Greek word was left out lost its bracket too.
fn origin(text: &str) -> String {
    let text = tidy(text);
    let text = text.trim_start_matches('[');
    let whole = text.ends_with(']');
    let text = text.strip_suffix(']').unwrap_or(text);
    let mut out = String::with_capacity(text.len() + 8);
    let mut rest = text;
    // "fr. Gr." with nothing after it, or only what followed the lost word.
    while let Some(at) = rest.find("Gr.") {
        let (before, after) = rest.split_at(at + 3);
        out.push_str(before);
        let next = after.trim_start();
        let word = &next[..next.find(|c| !wordy(c)).unwrap_or(next.len())];
        let lost = next.is_empty()
            || next.starts_with([',', ';', ':', ')', ']'])
            || next.starts_with(|c: char| c.is_ascii_uppercase())
            || matches!(word, "akin" | "allied" | "and" | "from" | "perh" | "prob");
        if lost && !before[..at].ends_with(wordy) {
            out.push_str(" …");
        }
        rest = after;
    }
    out.push_str(rest);
    if !whole && !out.ends_with('…') {
        out.push_str(" …");
    }
    out.trim().to_owned()
}

/// The line that says a word, without the brackets that lost what they held.
fn grammar(text: &str) -> String {
    let text = text.replace("(#)", "").replace("(# emph. #)", "");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(open) = rest.find('(') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        let ends = |at: &usize| {
            let after = rest[*at..].trim_start();
            after.is_empty() || after.starts_with([',', '.'])
        };
        // Three small letters together are a word, and a respelling that
        // lost its marked letters has none.
        let small = |text: &str| {
            text.as_bytes()
                .windows(3)
                .any(|three| three.iter().all(u8::is_ascii_lowercase))
        };
        let close = rest.find(')');
        let whole = close.map(|close| close + 1).filter(ends);
        if let Some(end) = whole.filter(|&end| !small(&rest[..end])) {
            rest = &rest[end..];
            continue;
        }
        // A bracket that opens with a mark lost the respelling before it. A
        // remark on the sound that follows, "(; see Dis-)", goes with it.
        if rest[1..].trim_start().starts_with([',', ';', '.']) {
            out.truncate(out.trim_end().len());
            let remark = whole.filter(|&end| !rest[1..end].contains('('));
            rest = &rest[remark.unwrap_or(1)..];
            continue;
        }
        let end = match close {
            None => rest.len(),
            Some(close) => whole
                .or_else(|| rest[..close].rfind([',', '.']))
                .unwrap_or(1),
        };
        if end == 1 || small(&rest[..end]) {
            out.push_str(&rest[..end]);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    let mut tidied = String::with_capacity(out.len());
    for word in out.split_whitespace() {
        if !tidied.is_empty() && !word.starts_with([',', ';', ':', '.', ')']) {
            tidied.push(' ');
        }
        tidied.push_str(word);
    }
    while tidied.contains(",,") {
        tidied = tidied.replace(",,", ",");
    }
    let said = spoken(tidied.trim_end_matches(['[', '(', ' ']).trim());
    without_respelling(&said)
}

/// A respelling in brackets lost the letters that carried marks, and
/// "(k′thrn)" helps nobody say the word.
fn without_respelling(said: &str) -> String {
    let mut out = String::with_capacity(said.len());
    let mut rest = said;
    while let Some(open) = rest.find('(') {
        let (before, from) = rest.split_at(open);
        let respelled = bracketed(from).filter(|(inside, _)| {
            inside.contains(['′', '″'])
                && !inside.contains(|c: char| c == '(' || c.is_ascii_uppercase())
        });
        if let Some((_, after)) = respelled {
            out.push_str(before.trim_end());
            rest = after;
        } else {
            out.push_str(before);
            out.push('(');
            rest = &from[1..];
        }
    }
    out.push_str(rest);
    out
}

fn entry(raw: &Raw<'_>, writers: &Writers) -> Entry {
    let opening = joined(&raw.rest);
    let (said, from) = split_origin(&opening[0]);
    let mut field = "";
    let (mut said, mut from) = (said.trim(), from.trim());
    if let Some((before, name)) = last_subject(from) {
        (from, field) = (before, name);
    }
    if let Some((before, name)) = last_subject(said) {
        said = before;
        field = if field.is_empty() { name } else { field };
    }
    let mut head = grammar(said);
    if !field.is_empty() {
        head = format!("{head} ({field})");
    }
    let mut reading = Reading {
        writers,
        lines: vec![Line::Head(head)],
    };
    if !from.is_empty() {
        reading.lines.push(Line::Origin(origin(from)));
    }
    reading.loose(&opening[1..]);
    let mut waiting = Waiting::default();
    for block in &raw.blocks {
        waiting = reading.paragraph(block, waiting);
    }
    // A number whose definition the transcription does not have.
    reading
        .lines
        .retain(|line| !matches!(line, Line::Sense { text, .. } if text.is_empty()));
    Entry {
        heads: shown_heads(&raw.first, said),
        lines: reading.lines,
    }
}

/// Divides the line under a headword into how it is said and where it comes
/// from. A few entries give the origin in brackets with no label before it.
fn split_origin(text: &str) -> (&str, &str) {
    if let Some(parts) = text
        .split_once("Etym:")
        .filter(|(_, from)| !from.trim().is_empty())
    {
        return parts;
    }
    let text = text.split("Etym:").next().unwrap_or(text);
    let unlabelled = text.match_indices(" [").map(|(at, _)| at).find(|&at| {
        let inside = &text[at + 2..];
        let word = inside.trim_start_matches(|c| wordy(c) || c == '.');
        inside.starts_with(|c: char| c.is_ascii_uppercase())
            && inside.contains(']')
            && (word.starts_with([' ', ',']) || inside[..inside.len() - word.len()].contains('.'))
    });
    unlabelled.map_or((text, ""), |at| text.split_at(at))
}

/// A sense number, and perhaps a field, whose definition is in a paragraph
/// still to come.
#[derive(Clone, Debug, Default)]
struct Waiting {
    number: String,
    subject: String,
}

/// An entry being read.
struct Reading<'a> {
    writers: &'a Writers,
    lines: Vec<Line>,
}

impl Reading<'_> {
    /// Takes one paragraph, and answers with the number still waiting for
    /// its definition.
    fn paragraph(&mut self, block: &[&str], waiting: Waiting) -> Waiting {
        let pieces = joined(block);
        let first = pieces[0].trim();
        let rest = &pieces[1..];
        if let Some((number, text)) = numbered(first) {
            let text = text
                .strip_prefix("Etym: [")
                .and_then(|from| from.split_once(']'))
                .map_or(text, |(_, text)| text.trim_start());
            let field = subject(text);
            let alone = field.is_some_and(|(_, after)| after.is_empty());
            let mut waiting = Waiting {
                number: number.to_owned(),
                subject: String::new(),
            };
            if text.is_empty() || alone {
                if let Some((name, _)) = field {
                    name.clone_into(&mut waiting.subject);
                }
                let Some(text) = rest.first() else {
                    return waiting;
                };
                self.sense(&waiting, text);
                self.loose(&rest[1..]);
            } else {
                self.sense(&waiting, text);
                self.loose(rest);
            }
            return Waiting::default();
        }
        if let Some(text) = first.strip_prefix("Defn:") {
            self.sense(&waiting, text);
            self.loose(rest);
            return Waiting::default();
        }
        if let Some(text) = first.strip_prefix("Note:") {
            self.lines.push(Line::Note(tidy(text)));
            self.loose(rest);
        } else if first.starts_with("Syn") {
            let text = first.get(4..).unwrap_or_default();
            self.synonyms(&tidy(text));
            for piece in rest.iter().map(|piece| piece.trim()) {
                if says_a_word(piece) {
                    self.lines
                        .push(Line::Phrase(undashed(&tidy(&spoken(piece)))));
                } else {
                    self.synonyms(&tidy(piece));
                }
            }
        } else {
            self.loose(&pieces);
        }
        waiting
    }

    fn synonyms(&mut self, text: &str) {
        let text = undashed(text);
        if !text.is_empty() {
            self.lines.push(Line::Synonyms(text));
        }
    }

    fn sense(&mut self, waiting: &Waiting, text: &str) {
        let mut text = text.trim();
        let mut field = waiting.subject.as_str();
        if let Some((name, after)) = subject(text) {
            if field.is_empty() && !after.is_empty() {
                (field, text) = (name, after);
            }
        }
        let said = tidy(text);
        // A second definition paragraph under one sense is nearly always a
        // quotation that began with its opening mark.
        let follows = self.lines.last().is_some_and(|last| match last {
            Line::Sense { text, .. } => !text.is_empty(),
            Line::Quotation { writer, .. } => !writer.is_empty(),
            _ => false,
        });
        if said.starts_with('“') && follows {
            let text = stardict::one_line(text);
            if let Some((quoted, writer)) = self.writers.split(&text) {
                self.quotation(quoted, writer);
                return;
            }
        }
        self.lines.push(Line::Sense {
            number: waiting.number.clone(),
            subject: tidy(field),
            text: said,
        });
    }

    fn quotation(&mut self, text: &str, writer: &str) {
        self.lines.push(Line::Quotation {
            text: tidy(text),
            writer: tidy(writer),
        });
    }

    /// What follows a definition on lines of its own.
    fn loose(&mut self, pieces: &[String]) {
        for (at, piece) in pieces.iter().enumerate() {
            let words = stardict::one_line(piece);
            if words.is_empty() {
                continue;
            }
            if words.chars().count() < 40 && self.writers.names(&words) {
                self.signature(&tidy(&words));
                continue;
            }
            let opens_phrases = pieces
                .get(at + 1)
                .is_some_and(|next| next.trim().starts_with("--"));
            if let Some(phrase) = words.strip_prefix("--") {
                let phrase = phrase.trim();
                let (name, rest) = phrase.split_at(phrase.find(' ').unwrap_or(phrase.len()));
                self.lines
                    .push(Line::Phrase(tidy(&format!("{}{rest}", spoken(name)))));
            } else if let Some((letter, text)) = lettered(&words) {
                self.lines.push(Line::Sense {
                    number: letter.to_owned(),
                    subject: String::new(),
                    text: tidy(text),
                });
            } else if let Some((said, writer)) = self.writers.split(&words) {
                self.quotation(said, writer);
            } else if opens_phrases || is_phrase(&words) {
                self.lines.push(Line::Phrase(tidy(&words)));
            } else if self.takes_a_quotation()
                && words.starts_with(|c: char| {
                    c.is_ascii_uppercase() || matches!(c, '"' | '\'' | '(' | '[')
                })
            {
                let (said, writer) = self.writers.guess(&words);
                self.quotation(said, writer);
            } else if let Some(last) = self.lines.last_mut() {
                let text = last.text();
                text.push(' ');
                text.push_str(&tidy(&words));
            }
        }
    }

    fn takes_a_quotation(&self) -> bool {
        self.lines.last().is_some_and(|last| {
            matches!(
                last,
                Line::Sense { .. } | Line::Quotation { .. } | Line::Note(_) | Line::Phrase(_)
            )
        })
    }

    /// The name of a writer that would not fit on the line above it.
    fn signature(&mut self, name: &str) {
        match self.lines.last_mut() {
            Some(Line::Quotation { writer, .. }) => {
                if !writer.is_empty() {
                    writer.push(' ');
                }
                writer.push_str(name);
            }
            Some(Line::Head(_)) | None => {}
            Some(last) => {
                let text = last.text();
                text.push(' ');
                text.push_str(name);
            }
        }
    }
}

/// "-- Cob"alt*ize, v. t.": a word made from this one, with its stresses.
fn says_a_word(piece: &str) -> bool {
    piece
        .strip_prefix("--")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map(str::trim_start)
        .and_then(|rest| rest.split([' ', ',']).next())
        .is_some_and(|word| word.starts_with(char::is_alphabetic) && word.contains(STRESSES))
}

fn undashed(text: &str) -> String {
    text.trim_start_matches(['—', ' ']).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_writer_is_told_from_the_last_words_of_a_quotation_by_how_often_he_signs() {
        let mut writers = Writers::default();
        for _ in 0..Writers::ENOUGH {
            writers.learn("Whatever he said. Taylor.");
        }
        assert_eq!(
            writers.split("Discriminations might be adventured. J. Taylor."),
            Some(("Discriminations might be adventured.", "J. Taylor."))
        );
        assert_eq!(
            writers.split("They adventured to go back. Acts xix. 31."),
            Some(("They adventured to go back.", "Acts xix. 31."))
        );
        assert_eq!(writers.split("He went home. Slowly."), None);
    }

    #[test]
    fn a_word_wrapped_at_its_hyphen_is_put_back_together() {
        let line = "Defn: To give oneself up without any attempt at all or at any self-";
        assert_eq!(joined(&[line, "control; to yield."]).len(), 1);
        assert!(joined(&[line, "control; to yield."])[0].ends_with("self-control; to yield."));
        assert!(joined(&[line, "and other-control"])[0].ends_with("self- and other-control"));
    }

    #[test]
    fn a_respelling_that_lost_its_letters_goes_and_the_part_of_speech_stays() {
        assert_eq!(grammar("Yar′age (; 48), n. (Naut.)"), "Yar′age, n. (Naut.)");
        assert_eq!(grammar("Dis·band′ (; see Dis-), v. t."), "Dis·band′, v. t.");
        assert_eq!(
            grammar("n.; pl. Subcontraries (. (Logic)"),
            "n.; pl. Subcontraries. (Logic)"
        );
    }

    #[test]
    fn an_origin_marks_the_place_of_a_word_that_was_lost() {
        assert_eq!(
            origin("[Gr. ; akin to L. sus. See Sow.]"),
            "Gr. …; akin to L. sus. See Sow."
        );
    }
}
