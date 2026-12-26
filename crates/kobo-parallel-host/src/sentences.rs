//! Cuts paragraphs into sentences and words, in any language with an
//! alphabet that has capital letters.

/// Words that are written with a full stop in the middle of a sentence.
const ABBREVIATIONS: [&str; 46] = [
    "mr", "mrs", "ms", "dr", "st", "m", "mm", "mme", "mlle", "sr", "sra", "srta", "d", "sig", "hr",
    "fr", "prof", "rev", "gen", "col", "capt", "lieut", "esq", "messrs", "jr", "etc", "no", "vol",
    "p", "pp", "cf", "ud", "uds", "vd", "vds", "bzw", "usw", "z", "dott", "ing", "arch", "nr",
    "art", "fig", "mons", "mgr",
];
const STOPS: [char; 4] = ['.', '!', '?', '…'];
const CLOSERS: [char; 9] = ['"', '\'', '”', '’', '»', ')', ']', '_', '“'];
const OPENERS: [char; 14] = [
    '"', '\'', '“', '‘', '«', '»', '„', '¿', '¡', '(', '[', '_', '—', '–',
];

/// The sentences of a paragraph, each with its own quotation marks.
#[must_use]
pub fn sentences(paragraph: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut from = 0;
    while let Some(found) = paragraph[from..].find(STOPS) {
        let stop = from + found;
        let after_stops = skip(paragraph, stop, &STOPS);
        let mut end = skip(paragraph, after_stops, &CLOSERS);
        // Italian print closes a speech with a dash of its own.
        let rest = &paragraph[end..];
        if let Some(after) = rest.strip_prefix(" —") {
            let next = after.trim_start().chars().next();
            if (after.is_empty() || after.starts_with(' ')) && next.is_none_or(char::is_uppercase) {
                end += " —".len();
            }
        }
        from = end;
        let rest = &paragraph[end..];
        if rest.is_empty() {
            break;
        }
        if !rest.starts_with(char::is_whitespace) {
            continue;
        }
        let next = rest
            .trim_start()
            .trim_start_matches(OPENERS)
            .trim_start()
            .chars()
            .next();
        // Scripts without capitals have no other sign, so any letter will do
        // for them; a small letter in one that has them goes on.
        if !next.is_some_and(|next| !next.is_lowercase() && next.is_alphanumeric()) {
            continue;
        }
        let one_stop = &paragraph[stop..after_stops] == "." && end == after_stops;
        if one_stop && is_abbreviated(&paragraph[start..stop]) {
            continue;
        }
        push(&mut out, &paragraph[start..end]);
        start = end;
    }
    push(&mut out, &paragraph[start..]);
    out
}

fn push<'a>(out: &mut Vec<&'a str>, words: &'a str) {
    let words = words.trim();
    if !words.is_empty() {
        out.push(words);
    }
}

fn skip(text: &str, from: usize, these: &[char]) -> usize {
    let rest = &text[from..];
    text.len() - rest.trim_start_matches(these).len()
}

/// Whether the words before a full stop end in a short form or an initial.
fn is_abbreviated(before: &str) -> bool {
    let word = before
        .rsplit(|character: char| !character.is_alphabetic())
        .next()
        .unwrap_or_default();
    let mut letters = word.chars();
    let initial = letters.next().is_some_and(char::is_uppercase) && letters.next().is_none();
    initial || ABBREVIATIONS.contains(&word.to_lowercase().as_str())
}

/// The words of a sentence, in small letters without their accents.
#[must_use]
pub fn words(sentence: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut digits = false;
    for character in sentence.chars() {
        let digit = character.is_ascii_digit();
        if !word.is_empty() && (digit != digits || !character.is_alphanumeric()) {
            out.push(std::mem::take(&mut word));
        }
        if character.is_alphanumeric() {
            digits = digit;
            for small in character.to_lowercase() {
                plain(small, &mut word);
            }
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// A letter without its accent, for the letters of the European languages
/// written in the Latin alphabet. Any other letter is left as it is.
fn plain(letter: char, word: &mut String) {
    let same = match letter {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'ç' | 'ć' | 'č' => "c",
        'ď' | 'đ' | 'ð' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => "e",
        'ğ' => "g",
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' => "i",
        'ł' => "l",
        'ñ' | 'ń' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => "o",
        'ř' => "r",
        'ś' | 'š' | 'ş' | 'ș' => "s",
        'ť' | 'ț' | 'ţ' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => "u",
        'ý' | 'ÿ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'ß' => "ss",
        'æ' => "ae",
        'œ' => "oe",
        _ => {
            word.push(letter);
            return;
        }
    };
    word.push_str(same);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_after_a_short_form_or_an_initial_does_not_end_a_sentence() {
        assert_eq!(
            sentences("Mr. Fogg met Dr. J. Smith. They spoke! Did they? Yes…"),
            [
                "Mr. Fogg met Dr. J. Smith.",
                "They spoke!",
                "Did they?",
                "Yes…"
            ]
        );
        assert_eq!(
            sentences("It cost 3.50 in all. Then 4 more."),
            ["It cost 3.50 in all.", "Then 4 more."]
        );
    }

    #[test]
    fn a_closing_quotation_mark_stays_with_the_sentence_it_closes() {
        assert_eq!(
            sentences("“Come in.” She stood. “Sit,” he said. «Oui.» Il sortit."),
            [
                "“Come in.”",
                "She stood.",
                "“Sit,” he said.",
                "«Oui.»",
                "Il sortit."
            ]
        );
        assert_eq!(
            sentences("»Komm!« rief er. »Gleich.«"),
            ["»Komm!« rief er.", "»Gleich.«"]
        );
        assert_eq!(
            sentences("— Chi è? — Nessuno rispose."),
            ["— Chi è? —", "Nessuno rispose."]
        );
    }

    #[test]
    fn words_lose_their_accents_and_their_capitals() {
        assert_eq!(
            words("L’Été, à Straße 72!"),
            ["l", "ete", "a", "strasse", "72"]
        );
        assert_eq!(words("Война и мир"), ["война", "и", "мир"]);
        assert!(words(" … ").is_empty());
    }

    #[test]
    fn a_paragraph_with_no_stop_in_it_is_one_sentence() {
        assert_eq!(sentences("no stop here"), ["no stop here"]);
        assert!(sentences("   ").is_empty());
    }
}
