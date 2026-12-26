//! Where a word may break across two lines.
//!
//! Justified text on a narrow e-ink column opens wide gaps between words
//! whenever a long word has to move whole to the next line. Breaking that
//! word with a hyphen keeps the spacing even, which is what makes a page read
//! as typeset rather than as a web page. The break points come from the
//! published US and British English hyphenation patterns, applied with
//! Liang's algorithm, and each language's exception list overrides the
//! patterns for the words it names.
//!
//! The data files carry their original copyright and licence notices at the
//! top, which must travel with them.

use std::collections::HashMap;
use std::sync::OnceLock;

/// Which spelling's patterns decide the breaks. The two lists were trained on
/// different word lists, so the same word can break differently: British
/// usage favours breaks by etymology where American usage follows
/// pronunciation.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Hyphenation {
    UsEnglish,
    BritishEnglish,
}

/// The longest word, in letters, that is ever broken. No English word in
/// ordinary prose comes near it, and a cap lets the per-word scores live on
/// the stack, so a run of garbage such as a URL fragment with its punctuation
/// stripped costs nothing to reject.
const LONGEST_WORD: usize = 64;

/// The fallback minimums when a data file does not state its own. Two letters
/// before a break and three after it are what both English files ask for;
/// a lone letter left behind a hyphen reads as a typo.
const DEFAULT_LEFT: usize = 2;
const DEFAULT_RIGHT: usize = 3;

/// The line in a data file that separates its patterns from its exceptions.
const EXCEPTIONS_MARKER: &str = "%% exceptions";

/// One language's patterns and exceptions, parsed once per process.
///
/// Patterns are keyed by their letters, dots included, and map to the digit
/// that sits between each pair of letters (one more digit than letters).
/// Exceptions are keyed by the bare lowercase word and use the same digit
/// layout, with 1 wherever the list puts a hyphen, so both paths feed the same
/// scoring code.
struct Table {
    patterns: HashMap<Box<str>, Box<[u8]>>,
    exceptions: HashMap<Box<str>, Box<[u8]>>,
    longest_pattern: usize,
    left: usize,
    right: usize,
}

impl Table {
    /// Reads a data file laid out as comment lines, patterns, the exceptions
    /// marker, then exceptions. The minimums are read from the hyphenmins
    /// block of the comment header so that the code follows whatever the
    /// shipped file says rather than a number copied into the source.
    fn parse(source: &str) -> Table {
        let mut table = Table {
            patterns: HashMap::new(),
            exceptions: HashMap::new(),
            longest_pattern: 0,
            left: DEFAULT_LEFT,
            right: DEFAULT_RIGHT,
        };
        let mut in_exceptions = false;
        let mut in_hyphenmins = false;
        let (mut left, mut right) = (None, None);
        for line in source.lines() {
            let line = line.trim();
            if line == EXCEPTIONS_MARKER {
                in_exceptions = true;
                continue;
            }
            if let Some(comment) = line.strip_prefix('%') {
                let comment = comment.trim();
                if comment == "hyphenmins:" {
                    in_hyphenmins = true;
                } else if in_hyphenmins {
                    if let Some(value) = comment.strip_prefix("left:") {
                        left = left.or_else(|| value.trim().parse().ok());
                    } else if let Some(value) = comment.strip_prefix("right:") {
                        right = right.or_else(|| value.trim().parse().ok());
                    }
                    if left.is_some() && right.is_some() {
                        in_hyphenmins = false;
                    }
                }
                continue;
            }
            if line.is_empty() {
                continue;
            }
            if in_exceptions {
                table.add_exception(line);
            } else {
                table.add_pattern(line);
            }
        }
        table.left = left.unwrap_or(DEFAULT_LEFT);
        // The browser on the other side of a comparison leaves two letters.
        table.right = right.unwrap_or(DEFAULT_RIGHT).min(2);
        table
    }

    /// Splits a pattern such as `.ach4` into its letters and the digit before,
    /// between and after them. A missing digit means zero, which neither
    /// allows nor forbids a break.
    fn add_pattern(&mut self, pattern: &str) {
        let mut letters = String::with_capacity(pattern.len());
        let mut values = vec![0u8];
        for ch in pattern.chars() {
            if let Some(digit) = ch.to_digit(10) {
                if let Some(last) = values.last_mut() {
                    *last = u8::try_from(digit).unwrap_or(0);
                }
            } else {
                letters.push(ch);
                values.push(0);
            }
        }
        self.longest_pattern = self.longest_pattern.max(values.len() - 1);
        self.patterns
            .insert(letters.into_boxed_str(), values.into_boxed_slice());
    }

    /// Turns an exception such as `ta-ble` into the bare word and an odd value
    /// after each letter that a hyphen follows. A word listed with no hyphen
    /// at all is one the patterns would break wrongly, so it keeps all zeros.
    fn add_exception(&mut self, exception: &str) {
        let mut word = String::with_capacity(exception.len());
        let mut values = vec![0u8];
        for ch in exception.chars() {
            if ch == '-' {
                if let Some(last) = values.last_mut() {
                    *last = 1;
                }
            } else {
                word.push(lowercase(ch));
                values.push(0);
            }
        }
        self.exceptions
            .insert(word.into_boxed_str(), values.into_boxed_slice());
    }
}

/// The parsed table for a language. Each file is parsed the first time a word
/// in that language is laid out, so a reader who only ever opens US English
/// books never pays for the British table.
fn table(language: Hyphenation) -> &'static Table {
    static US_ENGLISH: OnceLock<Table> = OnceLock::new();
    static BRITISH_ENGLISH: OnceLock<Table> = OnceLock::new();
    match language {
        Hyphenation::UsEnglish => {
            US_ENGLISH.get_or_init(|| Table::parse(include_str!("../hyphenation/en-us.txt")))
        }
        Hyphenation::BritishEnglish => {
            BRITISH_ENGLISH.get_or_init(|| Table::parse(include_str!("../hyphenation/en-gb.txt")))
        }
    }
}

/// Lowercases one letter into exactly one letter. A few capitals lowercase to
/// two characters (a dotted capital I becomes an i plus a combining dot);
/// keeping only the first keeps letters in the lowercase copy lined up with
/// letters in the original, which is how offsets are mapped back.
fn lowercase(ch: char) -> char {
    ch.to_lowercase().next().unwrap_or(ch)
}

/// The byte offsets inside `word` after which a hyphen may be inserted,
/// smallest first.
///
/// The caller strips leading and trailing punctuation before asking. A word
/// that still holds anything but letters (a digit, an apostrophe, an inner
/// hyphen, an emoji, a combining mark) gets no breaks, because the patterns
/// only know letters and a guessed break inside "don't" or "COVID-19" looks
/// worse than a loose line. Capitals give the same breaks as lowercase, and
/// every offset is a character boundary of `word` as given.
#[must_use]
pub fn breaks(word: &str, language: Hyphenation) -> Vec<usize> {
    breaks_in(table(language), word)
}

fn breaks_in(table: &Table, word: &str) -> Vec<usize> {
    let letters = word.chars().count();
    if letters < table.left + table.right
        || letters > LONGEST_WORD
        || !word.chars().all(char::is_alphabetic)
    {
        return Vec::new();
    }

    // The word padded with a dot at each end, which is how patterns that only
    // apply at the start or the end of a word are told apart.
    let mut padded = String::with_capacity(word.len() + 2);
    padded.push('.');
    padded.extend(word.chars().map(lowercase));
    padded.push('.');

    // scores[i] is the value of the gap before the i-th character of the
    // padded word, so the gap after the k-th letter of the word is k + 1.
    let mut scores = [0u8; LONGEST_WORD + 3];
    let exception = table.exceptions.get(padded.trim_matches('.'));
    if let Some(values) = exception {
        for (slot, &value) in scores.iter_mut().skip(1).zip(values.iter()) {
            *slot = value;
        }
    } else {
        for (start, (start_byte, _)) in padded.char_indices().enumerate() {
            let rest = padded.get(start_byte..).unwrap_or_default();
            for (offset, ch) in rest.char_indices().take(table.longest_pattern) {
                let end_byte = start_byte + offset + ch.len_utf8();
                let Some(key) = padded.get(start_byte..end_byte) else {
                    break;
                };
                if let Some(values) = table.patterns.get(key) {
                    for (slot, &value) in scores.iter_mut().skip(start).zip(values.iter()) {
                        *slot = (*slot).max(value);
                    }
                }
            }
        }
    }

    let last_allowed = letters - table.right;
    let mut offsets = Vec::new();
    for (index, (byte, ch)) in word.char_indices().enumerate() {
        let after = index + 1;
        if after > last_allowed {
            break;
        }
        if after >= table.left && scores.get(after + 1).is_some_and(|value| value % 2 == 1) {
            offsets.push(byte + ch.len_utf8());
        }
    }
    offsets
}

/// The same for a language as a page names it.
pub fn of_language(language: &str, word: &str) -> Vec<usize> {
    let mut parts = language.split('-');
    match (parts.next(), parts.next()) {
        (Some("en"), Some("gb")) => breaks(word, Hyphenation::BritishEnglish),
        (Some("en"), _) => breaks(word, Hyphenation::UsEnglish),
        _ => Vec::new(),
    }
}
