//! What one line of a memo looks like.
//!
//! The memos are plain text set for a line printer: seventy-two columns of one
//! width, with the drawings made out of the same characters as the sentences.
//! Nothing in the file says which is which, so every decision the layout makes
//! rests on the small questions answered here: how far a line is set in,
//! whether it opens a list, whether it has ink in it that no sentence has.
//!
//! `tools/layout.py` holds the same rules in Python. They were worked out
//! there, against the memos whose authors published a marked-up copy that does
//! say which lines are drawings.

/// How many spaces a line begins with.
pub fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// How many columns a line takes. Authors' names are not all ASCII, so bytes
/// would count some lines as longer than they are.
pub fn width(line: &str) -> usize {
    if line.is_ascii() {
        line.len()
    } else {
        line.chars().count()
    }
}

/// The byte at which a column begins, or the end of a shorter line.
pub fn at_column(line: &str, column: usize) -> usize {
    if line.is_ascii() {
        column.min(line.len())
    } else {
        line.char_indices()
            .nth(column)
            .map_or(line.len(), |(at, _)| at)
    }
}

/// The letters of a line alone, in lower case. Two page headers that differ
/// only in their page number are the same header.
pub fn letters(line: &str) -> String {
    line.chars()
        .filter(|c| c.is_alphabetic())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The words of a line with one space between them.
pub fn squeezed(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    for word in line.split(' ').filter(|word| !word.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// The mark that opens a list item, and the column its words start at.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Mark<'a> {
    pub text: &'a str,
    pub column: usize,
    /// The same place in bytes, for cutting the line.
    pub byte: usize,
}

/// Reads "o  words", "*  words", "1.  words", "(a) words" and their kind.
pub fn bullet(line: &str) -> Option<Mark<'_>> {
    let start = indent(line);
    let text = &line[start..];
    for mark in ["o", "*", "-", "+", "\u{2022}", "--"] {
        let Some(rest) = text.strip_prefix(mark) else {
            continue;
        };
        if rest.starts_with(' ') && !rest.trim().is_empty() {
            return opened(line, start, mark.len(), mark.chars().count());
        }
    }
    let end = text.find(' ')?;
    if !(2..=7).contains(&end) {
        return None;
    }
    let mark = &text[..end];
    let core = if let Some(inner) = mark.strip_prefix('(').and_then(|m| m.strip_suffix(')')) {
        inner
    } else if mark.ends_with([')', '.']) {
        &mark[..mark.len() - 1]
    } else {
        return None;
    };
    if core.is_empty() {
        return None;
    }
    let number = core.len() <= 3 && core.bytes().all(|b| b.is_ascii_digit());
    let letter = core.len() == 1 && core.bytes().all(|b| b.is_ascii_alphabetic());
    let roman = core.len() <= 4 && core.bytes().all(|b| matches!(b, b'i' | b'v' | b'x'));
    if !(number || letter || roman) {
        return None;
    }
    // "A. Bhushan" is a person far more often than the first of a list.
    if mark.ends_with('.') && core.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    opened(line, start, end, end)
}

fn opened(line: &str, start: usize, bytes: usize, columns: usize) -> Option<Mark<'_>> {
    let rest = &line[start + bytes..];
    let spaces = indent(rest);
    // A mark a long way from its words is the first column of a table.
    if columns + spaces > 8 {
        return None;
    }
    Some(Mark {
        text: &line[start..start + bytes],
        column: start + columns + spaces,
        byte: start + bytes + spaces,
    })
}

/// Runs of characters that draw rules, corners and arrows.
const INK: [&str; 16] = [
    "---", "===", "+-", "-+", "-->", "<--", "***", "___", "+=", "=+", "::=", "~~~", "- - -",
    ". . .", "###", "<->",
];

/// Whether a line has ink in it that sentences do not: rules, corners, arrows
/// and bars.
pub fn drawn(line: &str) -> bool {
    let text = line.trim_matches(' ');
    if text.is_empty() {
        return false;
    }
    if text.starts_with('|') || text.ends_with('|') || text.matches('|').count() >= 2 {
        return true;
    }
    if INK.iter().any(|ink| text.contains(ink))
        || text.contains("\\/")
        || text.contains("/\\")
        || text.contains("+  +")
    {
        return true;
    }
    if !text.is_ascii() && text.chars().any(|c| ('\u{2500}'..='\u{257f}').contains(&c)) {
        return true;
    }
    let (mut marks, mut words) = (0_usize, 0_usize);
    for c in text.chars().filter(|c| *c != ' ') {
        marks += 1;
        words += usize::from(c.is_alphanumeric());
    }
    if words * 5 < marks * 2 && width(text) > 2 {
        return true;
    }
    matches!(text, "v" | "V" | "^" | "/" | "\\" | "." | ":")
}

/// Whether the ink of a line is more than a mark quoted in a sentence, as in
/// "the connection (===) between the two".
fn hard(line: &str) -> bool {
    let text = line.trim_matches(' ');
    text.starts_with(['|', '+']) || text.ends_with(['|', '+']) || wordy([text]) < 70
}

/// Whether a run of lines draws something.
pub fn inky(lines: &[&str]) -> bool {
    let last = lines.len().saturating_sub(1);
    let mut inked = 0;
    for (at, line) in lines.iter().enumerate() {
        if !drawn(line) {
            continue;
        }
        // A paragraph can end on a line holding nothing but "(S):".
        let tail = at > 0
            && at == last
            && line.trim_matches(' ').len() <= 6
            && line.ends_with(['.', ':', ',', ';']);
        if tail {
            continue;
        }
        if hard(line) {
            return true;
        }
        inked += 1;
    }
    inked * 3 > lines.len()
}

/// Whether the words of a line stand apart to line up with something above or
/// below them. Two spaces after a full stop are only good typing.
pub fn gap(line: &str, least: usize) -> bool {
    let text = match bullet(line) {
        Some(mark) => &line[mark.byte..],
        None => line.trim_matches(' '),
    };
    let bytes = text.as_bytes();
    let mut at = 0;
    while let Some(found) = text.get(at..).and_then(|rest| rest.find("  ")) {
        let start = at + found;
        let run = indent(&text[start..]);
        let ends_a_clause = start > 0
            && matches!(
                bytes[start - 1],
                b'.' | b':' | b';' | b'?' | b'!' | b')' | b'"' | b'\'' | b','
            );
        if run >= least || (least <= 2 && run == 2 && !ends_a_clause) {
            return true;
        }
        at = start + run;
    }
    false
}

/// Whether a line is written for a machine and nothing else.
pub fn strict(line: &str) -> bool {
    let text = line.trim_matches(' ');
    text.ends_with(['{', '}', ';', '\\'])
        || ["//", "/*", "# ", "<?", "</", "%", "$ ", "C:", "S:", ">>>"]
            .iter()
            .any(|start| text.starts_with(start))
}

/// Whether a line is a statement, a grammar rule or an assignment.
pub fn code(line: &str) -> bool {
    let text = line.trim_matches(' ');
    if text.is_empty() {
        return false;
    }
    strict(text)
        || (text.starts_with('<') && text.ends_with('>'))
        || [
            " = ", "::=", " == ", "();", " => ", " := ", "&&", "||", " =/ ",
        ]
        .iter()
        .any(|sign| text.contains(sign))
}

/// How much of the ink is letters, in hundredths.
pub fn wordy<'a>(lines: impl IntoIterator<Item = &'a str>) -> usize {
    let (mut all, mut words) = (0_usize, 0_usize);
    for c in lines.into_iter().flat_map(str::chars).filter(|c| *c != ' ') {
        all += 1;
        words += usize::from(c.is_alphabetic() || matches!(c, ',' | '.' | '\'' | '"' | '-'));
    }
    if all == 0 {
        0
    } else {
        words * 100 / all
    }
}

/// Words that are never parted from the number after them. Newer memos are
/// broken by a program that keeps "Section 4.2" on one line, and a line ended
/// early for that is still a full line.
const HELD: [&str; 17] = [
    "section",
    "(section",
    "sections",
    "appendix",
    "(appendix",
    "rfc",
    "(rfc",
    "table",
    "figure",
    "(table",
    "(figure",
    "step",
    "doi",
    "std",
    "bcp",
    "(bcp",
    "(std",
];

/// The width of what would have had to fit at the end of the line before.
fn first_words(line: &str) -> usize {
    let mut words = line.split(' ').filter(|word| !word.is_empty());
    let Some(first) = words.next() else {
        return 0;
    };
    match words.next() {
        Some(second) if HELD.contains(&first.to_lowercase().as_str()) => {
            width(first) + 1 + width(second)
        }
        _ => width(first),
    }
}

/// Whether the line above was ended because the next word did not fit.
pub fn turned(above: &str, below: &str, limit: usize) -> bool {
    width(above) + 1 + first_words(below) > limit
}

/// The share of line ends, in hundredths, that are there because the next word
/// did not fit. It is what tells a paragraph from a list of short lines.
pub fn filled(lines: &[&str], margin: usize) -> usize {
    if lines.len() < 2 {
        return 100;
    }
    let own = lines.iter().map(|line| width(line)).max().unwrap_or(0);
    let limit = if own + 10 >= margin {
        margin.min(own)
    } else {
        margin
    };
    let full = lines
        .windows(2)
        .filter(|pair| turned(pair[0], pair[1], limit.saturating_sub(3)))
        .count();
    full * 100 / (lines.len() - 1)
}

/// Whether a line is a line of a contents table: dots or a wide space, then a
/// page number.
pub fn leader(line: &str) -> bool {
    let text = line.trim_matches(' ');
    text.ends_with(|c: char| c.is_ascii_digit())
        && (text.contains("....") || text.contains(". . .") || gap(line, 4))
}

/// Whether the page number of a memo is on this line.
pub fn page_mark(line: &str) -> bool {
    let low = line.to_lowercase();
    ["[page", "[ page"]
        .iter()
        .any(|open| low.find(open).is_some_and(|at| low[at..].contains(']')))
}

/// Whether a line names this very memo, as its running header does.
pub fn names(line: &str, number: u32) -> bool {
    let up = line.to_ascii_uppercase();
    let mut at = 0;
    while let Some(found) = up[at..].find("RFC") {
        at += found + 3;
        let digits: String = up[at..]
            .trim_start_matches([' ', '#', ':', '-'])
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if digits.parse() == Ok(number) {
            return true;
        }
    }
    false
}

/// Whether a line is a page number between dashes: "- ii -".
pub fn folio(line: &str) -> bool {
    let text = line.trim_matches(' ');
    text.len() >= 5
        && text.starts_with('-')
        && text.ends_with('-')
        && text.bytes().all(|b| {
            matches!(
                b,
                b' ' | b'-' | b'0'..=b'9' | b'i' | b'v' | b'x' | b'l' | b'c'
            )
        })
}

/// How many parts the section number at the front of a line has: "4.2.1.
/// Title" has three, and a line with no such number none.
pub fn numbered(text: &str) -> usize {
    let Some(end) = text.find(' ') else {
        return 0;
    };
    let dotted = text[..end].ends_with('.');
    let mark = text[..end].trim_end_matches('.');
    let parts: Vec<&str> = mark.split('.').collect();
    if parts.iter().any(|part| part.is_empty()) {
        return 0;
    }
    let digits = |part: &&str| part.bytes().all(|b| b.is_ascii_digit());
    let upper = |part: &str| part.bytes().all(|b| b.is_ascii_uppercase());
    if !parts.iter().all(|part| digits(part) && part.len() <= 3) {
        let lettered = parts[0].len() == 1
            && upper(parts[0])
            && parts[1..].iter().all(digits)
            && (parts.len() > 1 || dotted);
        let roman =
            parts.len() == 1 && dotted && mark.bytes().all(|b| matches!(b, b'I' | b'V' | b'X'));
        if !(lettered || roman) {
            // "2B." is a part of section 2 in the memos of 1971.
            let split = mark.len().saturating_sub(1);
            let old = parts.len() == 1
                && mark.len() <= 3
                && split > 0
                && mark.is_char_boundary(split)
                && mark[..split].bytes().all(|b| b.is_ascii_digit())
                && upper(&mark[split..]);
            return if old { 2 } else { 0 };
        }
    }
    let Some(first) = text[end..].trim_start_matches(' ').chars().next() else {
        return 0;
    };
    let names_something = first.is_alphabetic()
        || matches!(first, '"' | '\'' | '<')
        || (parts.len() > 1 && matches!(first, '(' | '*' | '[' | '#' | ';'));
    if names_something {
        parts.len()
    } else {
        0
    }
}

/// Whether every word of a line that matters opens with a capital.
pub fn is_title(text: &str) -> bool {
    const SMALL: [&str; 17] = [
        "of", "the", "and", "in", "to", "a", "an", "for", "on", "with", "or", "by", "from", "as",
        "vs", "at", "is",
    ];
    let all = text.split(' ').filter(|word| !word.is_empty()).count();
    let words: Vec<&str> = text
        .split(' ')
        .filter(|word| word.starts_with(char::is_alphabetic))
        .collect();
    !words.is_empty()
        && words.len() * 2 >= all
        && words
            .iter()
            .all(|word| word.starts_with(char::is_uppercase) || SMALL.contains(word))
}

/// Whether a line standing alone reads as words, rather than as something
/// quoted from a machine.
pub fn sentence(line: &str) -> bool {
    let text = line.trim_matches(' ');
    let words: Vec<&str> = text.split(' ').filter(|word| !word.is_empty()).collect();
    if words.is_empty() {
        return false;
    }
    let letters = wordy([text]);
    if words.len() >= 4 && text.ends_with(['.', ':', '?', '!', ',', ')']) && letters >= 70 {
        return true;
    }
    if text.ends_with('.') && letters >= 80 {
        return true;
    }
    if text.starts_with('[') && text.contains(']') {
        return true;
    }
    let colon = text.find(':');
    if let Some(at) = text.find(":  ") {
        if text.starts_with(char::is_uppercase) && wordy([&text[..at]]) >= 90 {
            return true;
        }
    }
    let low = text.to_lowercase();
    if ["email:", "uri:", "phone:", "fax:", "url:"]
        .iter()
        .any(|start| low.starts_with(start))
        || matches!(
            low.as_str(),
            "or" | "and" | "i.e.," | "e.g.," | "then" | "where" | "and:" | "or:" | "else"
        )
    {
        return true;
    }
    let plain = words.iter().all(|word| {
        let core = word.trim_matches(|c: char| {
            matches!(
                c,
                '.' | ',' | ':' | ';' | '?' | '!' | '(' | ')' | '"' | '\''
            )
        });
        !core.is_empty()
            && (core
                .chars()
                .all(|c| c.is_alphabetic() || matches!(c, '-' | '\'' | '/'))
                || core.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
            || word.starts_with('[') && word.contains(']')
    });
    // One bare word is a name out of a program unless it is written as a word.
    let one_word = words.len() == 1 && !is_capitalised(text) && !text.ends_with(':');
    // "Accept-Ranges: none" is a line of a message.
    let field = colon
        .is_some_and(|at| at + 1 < text.len() && !text.contains(":  ") && text[..at].contains('-'));
    plain && !one_word && !field
}

fn is_capitalised(word: &str) -> bool {
    let mut letters = word.chars().filter(|c| c.is_alphabetic());
    letters.next().is_some_and(char::is_uppercase) && letters.all(char::is_lowercase)
}
