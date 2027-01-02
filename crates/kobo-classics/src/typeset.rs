//! Quotation marks and dashes as print sets them, from a typed file.
//!
//! Some files at Project Gutenberg were typed with straight quotation marks
//! and double hyphens, because that is what a keyboard of 1995 had. Others
//! carry the real marks. Both go through here and come out alike.

/// Words written with something missing at the front.
///
/// The mark before them stands for the missing letters, so it is an
/// apostrophe even though it opens the word.
const ELISIONS: [&str; 13] = [
    "tis", "twas", "twere", "twill", "twould", "twasn", "tisn", "em", "til", "bout", "cause",
    "nother", "un",
];

/// One paragraph, heading or line of verse as it is kept.
///
/// Runs of spaces become one, note numbers in brackets go, hyphens typed in
/// a row become a dash, and straight quotation marks turn to face the words
/// they belong to. Underscores round italics are left for the page to read.
#[must_use]
pub fn typeset(text: &str) -> String {
    quoted(&dashed(&squeezed(&without_marks(text))))
}

/// The text without the numbers that pointed at notes.
///
/// The notes themselves sit after the end of the book and are not kept, so a
/// number that led to one would lead nowhere.
fn without_marks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('[') {
        let (before, from) = rest.split_at(at);
        let inside = from[1..].split(']').next().unwrap_or_default();
        let closed = from.as_bytes().get(1 + inside.len()) == Some(&b']');
        let mark = closed
            && (inside == "*"
                || (inside.len() == 1 && inside.bytes().all(|byte| byte.is_ascii_uppercase()))
                || (!inside.is_empty()
                    && inside.len() <= 3
                    && inside.bytes().all(|byte| byte.is_ascii_digit())));
        if mark {
            out.push_str(before.strip_suffix(' ').unwrap_or(before));
            rest = &from[inside.len() + 2..];
        } else {
            out.push_str(before);
            out.push('[');
            rest = &from[1..];
        }
    }
    out.push_str(rest);
    out
}

fn squeezed(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// Two or three hyphens are a dash. Four or more stand for a name the author
/// would not print, and stay twice as long.
fn dashed(text: &str) -> String {
    if !text.contains("--") {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("--") {
        let (before, from) = rest.split_at(at);
        let run = from.bytes().take_while(|byte| *byte == b'-').count();
        let mut after = &from[run..];
        // A dash typed with a space each side is closed up, as print does.
        // One with a space on a single side keeps it: it ends a speech.
        if before.ends_with(' ') && after.starts_with(' ') {
            out.push_str(&before[..before.len() - 1]);
            after = &after[1..];
        } else {
            out.push_str(before);
        }
        out.push_str(if run < 4 {
            "\u{2014}"
        } else {
            "\u{2014}\u{2014}"
        });
        rest = after;
    }
    out.push_str(rest);
    out
}

fn quoted(text: &str) -> String {
    if !text.contains(['"', '\'', '`']) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len() + 16);
    // The last character that was not an underscore, because italics begin
    // inside a quotation as often as outside it.
    let mut previous: Option<char> = None;
    for (at, character) in text.char_indices() {
        let set = match character {
            '"' | '\'' | '`' => {
                let after = &text[at + 1..];
                let next = after.chars().take(2).find(|next| *next != '_');
                let opens = match previous {
                    None => true,
                    Some('\u{2014}' | '\u{2013}') => next.is_some_and(char::is_alphanumeric),
                    Some(previous) => {
                        previous.is_whitespace() || "([{\u{201c}\u{2018}".contains(previous)
                    }
                };
                match character {
                    '"' if opens => '\u{201c}',
                    '"' => '\u{201d}',
                    '`' => '\u{2018}',
                    _ if opens && !elided(after, next) => '\u{2018}',
                    _ => '\u{2019}',
                }
            }
            other => other,
        };
        out.push(set);
        if set != '_' {
            previous = Some(set);
        }
    }
    out
}

/// Whether the mark before these words stands for letters left out: `'tis`,
/// or the century in `'98`.
fn elided(after: &str, next: Option<char>) -> bool {
    if next.is_some_and(|next| next.is_ascii_digit()) {
        return true;
    }
    let end = after
        .find(|character: char| !character.is_ascii_alphabetic())
        .unwrap_or(after.len());
    let word = &after[..end];
    ELISIONS
        .iter()
        .any(|elision| word.eq_ignore_ascii_case(elision))
}

/// How many words a stretch of kept text holds.
///
/// Words joined by a dash are two words, and a dash alone is none.
#[must_use]
pub fn words(text: &str) -> u32 {
    let count = text
        .split(|character: char| character.is_whitespace() || character == '\u{2014}')
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// The letters and figures of a text in lower case and nothing else.
///
/// Two copies of a book differ in quotation marks, dashes and line ends far
/// more than in words. This is what is left to recognise a passage by.
pub(crate) fn letters(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
}

#[cfg(test)]
mod tests {
    use super::{typeset, words};

    #[test]
    fn straight_quotation_marks_face_the_words_they_belong_to() {
        assert_eq!(typeset("\"Come in,\" he said."), "“Come in,” he said.");
        assert_eq!(typeset("'Come in,' he said."), "‘Come in,’ he said.");
        assert_eq!(typeset("the dog's dinner"), "the dog’s dinner");
        assert_eq!(typeset("\"'Come,' he said.\""), "“‘Come,’ he said.”");
        assert_eq!(typeset("(\"so\")"), "(“so”)");
    }

    #[test]
    fn a_mark_that_stands_for_missing_letters_is_an_apostrophe() {
        assert_eq!(typeset("'Tis cold, 'twas said"), "’Tis cold, ’twas said");
        assert_eq!(typeset("the storm of '98"), "the storm of ’98");
        assert_eq!(typeset("give 'em room"), "give ’em room");
        assert_eq!(typeset("'Emma,' she said"), "‘Emma,’ she said");
    }

    #[test]
    fn marks_inside_italics_still_face_the_right_way() {
        assert_eq!(typeset("_\"Now!\"_ he cried"), "_“Now!”_ he cried");
        assert_eq!(typeset("\"_Now!_\" he cried"), "“_Now!_” he cried");
    }

    #[test]
    fn hyphens_typed_in_a_row_become_one_dash() {
        assert_eq!(typeset("he was late--very late"), "he was late—very late");
        assert_eq!(typeset("he was late -- very late"), "he was late—very late");
        assert_eq!(typeset("\"But--\""), "“But—”");
        assert_eq!(typeset("Mr. B---- came"), "Mr. B—— came");
        assert_eq!(typeset("a well-known man"), "a well-known man");
    }

    #[test]
    fn a_quotation_after_a_dash_opens_only_before_a_word() {
        assert_eq!(typeset("he said--\"Go\""), "he said—“Go”");
        assert_eq!(typeset("\"I never--\" he said"), "“I never—” he said");
    }

    #[test]
    fn numbers_that_pointed_at_notes_are_taken_out() {
        assert_eq!(typeset("the porter.[1] He"), "the porter. He");
        assert_eq!(typeset("the porter [12] and"), "the porter and");
        assert_eq!(typeset("the word[*] of"), "the word of");
        assert_eq!(typeset("he [the porter] came"), "he [the porter] came");
        assert_eq!(typeset("left open [1"), "left open [1");
        assert_eq!(typeset("empty [] stays"), "empty [] stays");
    }

    #[test]
    fn spaces_left_by_the_typist_become_one() {
        assert_eq!(typeset("  a   house \t by the  sea "), "a house by the sea");
    }

    #[test]
    fn words_are_counted_across_dashes_and_not_in_them() {
        assert_eq!(words("he was late—very late"), 5);
        assert_eq!(words("a — b"), 2);
        assert_eq!(words("* * *"), 0);
        assert_eq!(words(""), 0);
    }
}
