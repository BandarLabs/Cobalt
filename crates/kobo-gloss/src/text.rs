//! Paragraphs, the readings printed over them and the words in them.

/// What a paragraph is on the page.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Kind {
    #[default]
    Body,
    Heading,
    /// A notice inside a story, set in the middle of the line as the printed
    /// page sets it.
    Sign,
    /// The space between two parts of a text.
    Blank,
}

/// A reading over part of the text. Places are bytes of the paragraph.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Ruby {
    pub start: usize,
    pub end: usize,
    pub reading: String,
}

/// A word, and the entries it leads to: its own first, then its parts, or
/// only its parts where the dictionary does not have the whole.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Word {
    pub start: usize,
    pub end: usize,
    pub entries: Vec<u32>,
    pub in_parts: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Paragraph {
    pub text: String,
    pub ruby: Vec<Ruby>,
    pub words: Vec<Word>,
    pub kind: Kind,
    /// How far the whole paragraph stands in, in letters.
    pub indent: i32,
}

impl Paragraph {
    /// Reads one stored line: a mark for the kind of paragraph, then words
    /// parted by spaces, each followed by a stroke and the numbers of its
    /// entries, with readings written as `[kanji|kana]`. A plus before the
    /// first number says that these are the word's parts and not the word.
    ///
    /// `None` for a line that breaks its own rules, so that a damaged file is
    /// a missing paragraph rather than a wrong one.
    #[must_use]
    pub fn read(line: &str) -> Option<Self> {
        let mut out = Self::default();
        let Some(mark) = line.chars().next() else {
            out.kind = Kind::Blank;
            return Some(out);
        };
        match mark {
            '=' => out.kind = Kind::Heading,
            '>' => out.kind = Kind::Sign,
            digit => out.indent = i32::try_from(digit.to_digit(10)?).ok()?,
        }
        for token in line[mark.len_utf8()..].split(' ') {
            let (body, numbers) = token.rsplit_once('/').unwrap_or((token, ""));
            let start = out.text.len();
            out.set(body)?;
            if !numbers.is_empty() {
                let parts = numbers.strip_prefix('+');
                let entries = parts
                    .unwrap_or(numbers)
                    .split('+')
                    .map(|number| number.parse().ok())
                    .collect::<Option<Vec<u32>>>()?;
                out.words.push(Word {
                    start,
                    end: out.text.len(),
                    entries,
                    in_parts: parts.is_some(),
                });
            }
        }
        Some(out)
    }

    /// Adds text written with its readings in brackets.
    fn set(&mut self, mut body: &str) -> Option<()> {
        while let Some((before, rest)) = body.split_once('[') {
            let (inside, after) = rest.split_once(']')?;
            let (base, reading) = inside.split_once('|')?;
            self.text.push_str(before);
            let start = self.text.len();
            self.text.push_str(base);
            self.ruby.push(Ruby {
                start,
                end: self.text.len(),
                reading: reading.to_owned(),
            });
            body = after;
        }
        if body.contains([']', '|']) {
            return None;
        }
        self.text.push_str(body);
        Some(())
    }

    /// Finds the words of a text written with spaces between them. Letters
    /// and the marks inside a word belong to it; an apostrophe ends the short
    /// word before it, as in l'homme, because the dictionary has the two
    /// apart. It does not in the few places where the two are one word. A
    /// hyphen ends the verb before a pronoun, as in dit-il and abriu-se, and
    /// stays inside every other word.
    #[must_use]
    pub fn plain(text: String, kind: Kind) -> Self {
        let mut words = Vec::new();
        let mut start = None;
        let mut letters = text.char_indices().peekable();
        while let Some((at, character)) = letters.next() {
            let next = letters.peek().map(|(_, next)| *next);
            let within = start.is_some() && next.is_some_and(char::is_alphabetic);
            if character.is_alphabetic() || is_joined_mark(character) {
                start.get_or_insert(at);
            } else if within && is_apostrophe(character) {
                let from = start.unwrap_or(at);
                if is_one_word(&text[from..at], &text[at + character.len_utf8()..]) {
                    continue;
                }
                start = None;
                words.push(Word {
                    start: from,
                    end: at + character.len_utf8(),
                    ..Word::default()
                });
            } else if within && character == '\u{ad}' {
                // A place to break the word, printed only where it is broken.
            } else if within && is_hyphen(character) {
                let from = start.unwrap_or(at);
                let word = &text[from..at];
                if !parts_at_hyphen(word, &text[at + character.len_utf8()..]) {
                    continue;
                }
                start = None;
                // The letter that only parts two vowels, as in a-t-il.
                if word != "t" {
                    words.push(Word {
                        start: from,
                        end: at,
                        ..Word::default()
                    });
                }
            } else if let Some(from) = start.take() {
                words.push(Word {
                    start: from,
                    end: at,
                    ..Word::default()
                });
            }
        }
        if let Some(from) = start {
            words.push(Word {
                start: from,
                end: text.len(),
                ..Word::default()
            });
        }
        Self {
            text,
            words,
            kind,
            ..Self::default()
        }
    }

    /// The text of one word.
    #[must_use]
    pub fn word(&self, word: &Word) -> &str {
        self.text.get(word.start..word.end).unwrap_or("")
    }

    /// The reading that starts at a place in the text.
    #[must_use]
    pub fn ruby_at(&self, place: usize) -> Option<&Ruby> {
        self.ruby
            .binary_search_by_key(&place, |ruby| ruby.start)
            .ok()
            .map(|at| &self.ruby[at])
    }
}

/// Whether the text on both sides of an apostrophe is one word: aujourd'hui in
/// French, and the English endings of don't and she'll.
fn is_one_word(before: &str, after: &str) -> bool {
    let ending = after
        .split(|character: char| !character.is_alphabetic())
        .next()
        .unwrap_or("");
    before.eq_ignore_ascii_case("aujourd")
        || ["t", "s", "ll", "re", "ve", "m", "d"].contains(&ending)
}

/// The pronouns that French and Portuguese put after a verb with a hyphen, and
/// the là and ci of celui-là.
const AFTER_A_VERB: [&str; 39] = [
    "je", "tu", "il", "elle", "on", "nous", "vous", "ils", "elles", "moi", "toi", "lui", "leur",
    "y", "en", "le", "la", "les", "ce", "t", "là", "ci", "me", "te", "se", "nos", "vos", "lhe",
    "lhes", "o", "a", "os", "as", "lo", "los", "las", "no", "na", "mo",
];

/// Whether the word before a hyphen ends there. It does where everything after
/// it is pronouns, which rendez-vous alone only seems to have.
fn parts_at_hyphen(before: &str, after: &str) -> bool {
    let tail = after
        .split(|character: char| !(character.is_alphabetic() || is_hyphen(character)))
        .next()
        .unwrap_or("");
    !before.eq_ignore_ascii_case("rendez")
        && tail
            .split(is_hyphen)
            .all(|part| AFTER_A_VERB.contains(&part.to_lowercase().as_str()))
}

const fn is_hyphen(character: char) -> bool {
    matches!(character, '-' | '\u{2010}' | '\u{2011}')
}

const fn is_apostrophe(character: char) -> bool {
    matches!(character, '\'' | '\u{2019}')
}

/// Accents written as marks of their own after the letter, and the point in
/// the middle of a Catalan word.
const fn is_joined_mark(character: char) -> bool {
    matches!(character, '\u{300}'..='\u{36f}' | '\u{b7}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_line_gives_text_readings_and_entries() {
        let paragraph =
            Paragraph::read("0　 [狐|きつね]/8 の/9 [親子|おやこ]/10+3 。").expect("a good line");
        assert_eq!(paragraph.text, "　狐の親子。");
        assert_eq!(paragraph.words.len(), 3);
        assert_eq!(paragraph.word(&paragraph.words[2]), "親子");
        assert_eq!(paragraph.words[2].entries, [10, 3]);
        assert_eq!(
            paragraph
                .ruby_at("　".len())
                .map(|ruby| ruby.reading.as_str()),
            Some("きつね")
        );
        assert_eq!(paragraph.ruby_at(0), None);
    }

    #[test]
    fn the_mark_at_the_front_says_what_a_paragraph_is() {
        assert_eq!(Paragraph::read("").map(|p| p.kind), Some(Kind::Blank));
        assert_eq!(
            Paragraph::read("=第一夜").map(|p| p.kind),
            Some(Kind::Heading)
        );
        assert_eq!(Paragraph::read(">札").map(|p| p.kind), Some(Kind::Sign));
        assert_eq!(Paragraph::read("3札").map(|p| p.indent), Some(3));
    }

    #[test]
    fn a_damaged_line_is_refused() {
        for line in ["x狐", "0[狐|きつね/8", "0[狐]/8", "0狐/eight", "0狐]/1"] {
            assert_eq!(Paragraph::read(line), None, "{line}");
        }
    }

    #[test]
    fn words_of_a_spaced_text_are_found_with_their_accents_and_hyphens() {
        let paragraph = Paragraph::plain(
            "\u{ab} L\u{2019}homme \u{bb} porte-t-il l'\u{e9}t\u{e9} 1862 - fin".to_owned(),
            Kind::Body,
        );
        let words: Vec<&str> = paragraph
            .words
            .iter()
            .map(|word| paragraph.word(word))
            .collect();
        assert_eq!(
            words,
            [
                "L\u{2019}",
                "homme",
                "porte",
                "il",
                "l'",
                "\u{e9}t\u{e9}",
                "fin"
            ]
        );
    }

    #[test]
    fn an_apostrophe_inside_one_word_does_not_cut_it() {
        let paragraph =
            Paragraph::plain("aujourd'hui she'll don't dell'acqua".to_owned(), Kind::Body);
        let words: Vec<&str> = paragraph
            .words
            .iter()
            .map(|word| paragraph.word(word))
            .collect();
        assert_eq!(words, ["aujourd'hui", "she'll", "don't", "dell'", "acqua"]);
    }

    #[test]
    fn a_hyphen_parts_a_verb_from_its_pronoun_and_nothing_else() {
        let words = |text: &str| -> Vec<String> {
            let paragraph = Paragraph::plain(text.to_owned(), Kind::Body);
            paragraph
                .words
                .iter()
                .map(|word| paragraph.word(word).to_owned())
                .collect()
        };
        assert_eq!(
            words("dit-elle, peut-être; donnez-le-moi"),
            ["dit", "elle", "peut-être", "donnez", "le", "moi"]
        );
        assert_eq!(
            words("celui-là, rendez-vous. arc-en-ciel"),
            ["celui", "là", "rendez-vous", "arc-en-ciel"]
        );
        assert_eq!(
            words("sexta-feira abriu-se-lhe"),
            ["sexta-feira", "abriu", "se", "lhe"]
        );
    }

    #[test]
    fn a_closing_quotation_mark_is_not_part_of_the_word_before_it() {
        let paragraph = Paragraph::plain("'per\u{f2}' disse".to_owned(), Kind::Body);
        assert_eq!(paragraph.word(&paragraph.words[0]), "per\u{f2}");
        assert_eq!(paragraph.words.len(), 2);
    }
}
