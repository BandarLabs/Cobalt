//! Setting an entry as the one run of plain text the reader shows.

use kobo_dict::normalize;

use super::transcript::{plain, Entry, Line};
use crate::stardict;

/// The labels that open the bracket a word's own forms are listed in.
const FORMS: &[&str] = &[
    "imp.", "p. p.", "p. pr.", "pres.", "pret.", "past", "Compar.", "compar.", "superl.", "pl.",
    "sing.",
];

/// Capitalised words that stand in such a list and are nobody's form.
const NOT_FORMS: &[&str] = &[
    "Compar", "Superl", "Obs", "Scot", "Colloq", "Poet", "Poetic", "Rare", "Archaic", "Eng",
    "Prov", "The", "See", "Also", "Imp",
];

/// An entry as it is read on the reader.
pub(super) struct Set {
    /// The word as the page prints it, and the mark after it. It is said
    /// under every heading that is not the same word.
    word: String,
    /// Whether the printed word shows its stress or a second spelling, and
    /// so says something the heading does not.
    tells: bool,
    /// The part of speech and the field.
    kind: String,
    /// Definitions, quotations, notes and phrases, each on its own, and
    /// whether each begins a sense.
    pieces: Vec<(String, bool)>,
    /// The word's own forms, and where it comes from.
    tail: String,
}

/// Where the word being defined ends in the line that says it, when that
/// line begins with it.
fn end_of_word(said: &str, word: &str) -> Option<usize> {
    let letters = plain(word);
    let mut found = String::new();
    let mut end = None;
    for (at, character) in said.char_indices() {
        if end.is_some() && !matches!(character, '′' | '″') {
            break;
        }
        found.push_str(&plain(character.encode_utf8(&mut [0; 4])));
        if !letters.starts_with(&found) {
            return None;
        }
        if found == letters {
            end = Some(at + character.len_utf8());
        }
    }
    // "Fore" is not the headword of "Foreword, n.".
    end.filter(|&end| !letters.is_empty() && !said[end..].starts_with(char::is_alphanumeric))
}

/// Where the square bracket that opens `text` ends. One inside it, as in
/// "[imp. Lay; p. p. Lain, (Lien, [Obs.]); p. pr. Lying.]", is passed over.
fn closing(text: &str) -> Option<usize> {
    let mut open = 0;
    text.char_indices()
        .find(|(_, character)| {
            match character {
                '[' => open += 1,
                ']' => open -= 1,
                _ => {}
            }
            open == 0
        })
        .map(|(at, _)| at + 1)
        .or_else(|| text.find(']').map(|at| at + 1))
}

/// Takes the bracket that lists a word's forms out of the line that says it.
fn without_forms(said: &str) -> (String, String) {
    let bracket = said.match_indices('[').find_map(|(at, _)| {
        let end = at + closing(&said[at..])?;
        let inside = said[at + 1..].trim_start();
        FORMS
            .iter()
            .any(|label| inside.starts_with(label))
            .then_some((at, end))
    });
    bracket.map_or_else(
        || (said.to_owned(), String::new()),
        |(start, end)| {
            (
                format!(
                    "{} {}",
                    said[..start].trim_end(),
                    said[end..].trim_start_matches([' ', '.', ',', ';'])
                )
                .trim()
                .to_owned(),
                said[start..end].to_owned(),
            )
        },
    )
}

/// The forms the line lists that a lookup could be asked for: "Ran" and
/// "Running" under "Run", "Geese" under "Goose".
///
/// Only words that begin as the headword does are taken, since the rest of
/// what stands in capitals there is not a form of it.
pub(super) fn forms(head: &str, said: &str) -> Vec<String> {
    let (rest, bracket) = without_forms(said);
    let plurals = rest.split_once("pl. ").map_or("", |(_, plurals)| plurals);
    let opening = plain(head).chars().next();
    let mut out: Vec<String> = Vec::new();
    for word in [bracket.as_str(), plurals]
        .iter()
        .flat_map(|list| list.split(|c: char| c.is_whitespace() || ",;()[]&".contains(c)))
    {
        let word: String = word
            .trim_end_matches('.')
            .chars()
            .filter(|c| !matches!(c, '′' | '″' | '·'))
            .collect();
        if word.chars().count() > 2
            && word.starts_with(char::is_uppercase)
            && word.chars().all(char::is_alphabetic)
            && plain(&word).chars().next() == opening
            && !NOT_FORMS.contains(&word.as_str())
            && !out.contains(&word)
        {
            out.push(word);
        }
    }
    out
}

/// A quotation between printed marks. On the page it stands on a line of its
/// own, which a definition in one run of text cannot give it.
fn quoted(text: &str) -> String {
    if text.starts_with('“') && text.find('”') == Some(text.len() - '”'.len_utf8()) {
        return text.to_owned();
    }
    format!("“{}”", text.replace('“', "‘").replace('”', "’"))
}

/// References to the book's numbered list of roots, which the transcription
/// does not have: "sq. root233." and "*11.".
fn without_roots(origin: &str) -> String {
    let mut out = String::with_capacity(origin.len());
    let mut words = origin.split(' ').peekable();
    let digits = |text: &str| text.starts_with(|c: char| c.is_ascii_digit());
    while let Some(word) = words.next() {
        if word == "sq." && words.next_if(|next| next.starts_with("root")).is_some() {
            continue;
        }
        if word.strip_prefix('*').is_some_and(digits) {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

pub(super) fn set(entry: &Entry) -> Set {
    let mut pieces: Vec<(String, bool)> = Vec::new();
    let mut said = String::new();
    let mut from = String::new();
    let mut before = "";
    for line in &entry.lines {
        let mut sort = "";
        match line {
            Line::Head(text) => said.clone_from(text),
            Line::Origin(text) => from = without_roots(text),
            Line::Sense {
                number,
                subject,
                text,
            } => {
                let mut piece = String::new();
                if number.starts_with('(') {
                    piece = format!("{number} ");
                } else if !number.is_empty() {
                    piece = format!("{number}. ");
                }
                if !subject.is_empty() {
                    piece.push_str(&format!("({subject}) "));
                }
                piece.push_str(text);
                pieces.push((piece, true));
            }
            Line::Quotation { text, writer } => {
                let piece = format!("{} {writer}", quoted(text));
                pieces.push((piece.trim_end().to_owned(), false));
            }
            // Only the first of several is labelled, as a page would do it.
            Line::Note(text) | Line::Synonyms(text) => {
                sort = if matches!(line, Line::Note(_)) {
                    "Note"
                } else {
                    "Synonyms"
                };
                pieces.push(if before == sort {
                    (text.clone(), false)
                } else {
                    (format!("{sort}: {text}"), false)
                });
            }
            Line::Phrase(text) => pieces.push((format!("— {text}"), false)),
        }
        before = sort;
    }
    let (rest, bracket) = without_forms(&said);
    let mut words = String::new();
    let mut after = rest.as_str();
    // "Cen′ter, Cen′tre, v. t." is headed by both.
    for head in &entry.heads {
        let word = after.trim_start_matches([',', ';', ' ']);
        let Some(mut end) = end_of_word(word, head) else {
            break;
        };
        // "Neo-" keeps the hyphen that says it begins a word.
        if head.ends_with('-') && word[end..].starts_with('-') {
            end += 1;
        }
        if !words.is_empty() {
            words.push_str(", ");
        }
        words.push_str(&word[..end]);
        after = &word[end..];
    }
    let tells = words.contains(['′', '″', '·', ',']);
    if words.is_empty() {
        words = entry.heads.join(", ");
    }
    let mut tail = vec![bracket];
    if !from.is_empty() {
        tail.push(format!("[{from}]"));
    }
    tail.retain(|part| !part.is_empty());
    Set {
        word: words,
        tells,
        kind: after
            .trim_start_matches([',', ';', '.', ' '])
            .trim_end_matches([',', ';', ' '])
            .to_owned(),
        pieces,
        tail: tail.join(" "),
    }
}

impl Set {
    /// The definition as one run of text no longer than `limit` bytes, and
    /// whether anything had to be left out.
    ///
    /// What does not fit is left out from a sense on, so that nothing stops
    /// in the middle of a sentence, and an ellipsis marks the place. When the
    /// first sense alone is too long, it is cut after a quotation or a note.
    pub fn definition(&self, heading: &str, limit: usize) -> (String, bool) {
        let mut head = String::new();
        if self.tells || normalize(&self.word) != normalize(heading) {
            head.clone_from(&self.word);
        }
        if !self.kind.is_empty() {
            if !head.is_empty() {
                head.push_str(if self.kind.starts_with(['(', '[']) {
                    " "
                } else {
                    ", "
                });
            }
            head.push_str(&self.kind);
        }
        // An origin that would crowd out the meaning gives way to it.
        let tail = if self.tail.len() > limit / 4 {
            ""
        } else {
            self.tail.as_str()
        };
        let whole = |count: usize, cut: bool, tail: &str| {
            let mut text = head.clone();
            for part in self.pieces[..count]
                .iter()
                .map(|(piece, _)| piece.as_str())
                .chain(cut.then_some("…"))
                .chain((!tail.is_empty()).then_some(tail))
            {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(part);
            }
            stardict::one_line(&text)
        };
        let all = whole(self.pieces.len(), false, &self.tail);
        if all.len() <= limit {
            return (all, false);
        }
        let fits = |count: &usize| whole(*count, true, tail).len() <= limit;
        let at_a_sense = (1..self.pieces.len())
            .rev()
            .filter(|&count| self.pieces[count].1)
            .find(fits);
        let at_a_line = (1..=self.pieces.len()).rev().find(fits);
        let half = |count: &usize| whole(*count, true, tail).len() >= limit / 2;
        let text = match (at_a_sense.filter(half), at_a_line) {
            (Some(count), _) | (None, Some(count)) => whole(count, count < self.pieces.len(), tail),
            // One paragraph longer than everything the reader keeps.
            (None, None) => stardict::fit(all, limit).0,
        };
        (text, true)
    }
}

impl Set {
    /// Whether the transcription has nothing under the word at all.
    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty() && self.kind.is_empty() && self.tail.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quotation_with_marks_of_its_own_is_not_given_a_second_pair() {
        assert_eq!(quoted("“Ha, ha, the fox!”"), "“Ha, ha, the fox!”");
        assert_eq!(quoted("“Ha!” and after him"), "“‘Ha!’ and after him”");
    }

    #[test]
    fn a_bracket_inside_the_list_of_forms_does_not_end_it() {
        let said = "v. i. [imp. Lay; p. p. Lain, (Lien, [Obs.]); p. pr. & vb. n. Lying.]";
        let (rest, _) = without_forms(said);
        assert_eq!(rest, "v. i.");
        assert_eq!(forms("Lie", said), ["Lay", "Lain", "Lien", "Lying"]);
    }

    #[test]
    fn a_long_definition_ends_after_a_whole_sense_and_keeps_its_origin() {
        let set = Set {
            word: "Set".to_owned(),
            tells: false,
            kind: "v. t.".to_owned(),
            pieces: (1..=9)
                .flat_map(|number| {
                    [
                        (
                            format!("{number}. {}.", "To place ".repeat(9).trim_end()),
                            true,
                        ),
                        (
                            format!("“{}.” Shak.", "I set it ".repeat(9).trim_end()),
                            false,
                        ),
                    ]
                })
                .collect(),
            tail: "[OE. setten.]".to_owned(),
        };
        let (whole, shortened) = set.definition("Set", 4_096);
        assert!(
            !shortened
                && whole.starts_with("v. t. 1. To place")
                && whole.ends_with("[OE. setten.]")
        );
        for limit in 600..900 {
            let (text, shortened) = set.definition("Set", limit);
            assert!(shortened && text.len() <= limit, "{limit}");
            assert!(text.ends_with(".” Shak. … [OE. setten.]"), "{text}");
        }
        // One paragraph too long for everything is still cut and marked.
        let (text, shortened) = set.definition("Set", 60);
        assert!(
            shortened && text.len() <= 60 && text.ends_with('…'),
            "{text}"
        );
    }
}
