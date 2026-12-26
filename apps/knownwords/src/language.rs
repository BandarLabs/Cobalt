//! Which language a text is in. The words known in one language are kept
//! apart from those of another: "die" is known to anyone who reads English
//! and is new to someone beginning German.

pub struct Language {
    /// The tag dictionaries and books use for it.
    pub tag: &'static str,
    pub name: &'static str,
    /// Words that make up a good part of any page in it and that its
    /// neighbours do not share, or share only some of.
    common: &'static [&'static str],
}

const fn language(
    tag: &'static str,
    name: &'static str,
    common: &'static [&'static str],
) -> Language {
    Language { tag, name, common }
}

/// What a text is filed under when nobody has said and it is none of these.
pub const OTHER: &str = "und";

const COUNT: usize = 21;

pub static LANGUAGES: [Language; COUNT] = [
    language(
        "ca",
        "Catalan",
        &[
            "el", "els", "les", "amb", "per", "que", "una", "és", "va", "però", "més", "i",
        ],
    ),
    language(
        "cs",
        "Czech",
        &[
            "a", "se", "na", "je", "že", "to", "s", "jsem", "ale", "jako", "když", "byl",
        ],
    ),
    language(
        "da",
        "Danish",
        &[
            "og", "det", "at", "en", "den", "til", "er", "af", "ikke", "jeg", "han", "blev",
        ],
    ),
    language(
        "nl",
        "Dutch",
        &[
            "de", "het", "een", "en", "van", "ik", "niet", "zijn", "dat", "was", "met", "hij",
        ],
    ),
    language(
        "en",
        "English",
        &[
            "the", "and", "of", "to", "in", "that", "was", "he", "it", "his", "with", "not",
        ],
    ),
    language(
        "fi",
        "Finnish",
        &[
            "ja", "on", "oli", "ei", "se", "hän", "että", "mutta", "kun", "niin", "ovat", "hänen",
        ],
    ),
    language(
        "fr",
        "French",
        &[
            "le", "la", "les", "et", "de", "des", "une", "il", "elle", "dans", "qui", "était",
        ],
    ),
    language(
        "de",
        "German",
        &[
            "der", "die", "das", "und", "ich", "nicht", "sie", "ein", "zu", "mit", "ist", "er",
        ],
    ),
    language(
        "hu",
        "Hungarian",
        &[
            "a", "az", "és", "hogy", "nem", "is", "egy", "volt", "meg", "csak", "ez", "mint",
        ],
    ),
    language(
        "it",
        "Italian",
        &[
            "il", "di", "che", "e", "un", "non", "per", "della", "una", "sono", "gli", "era",
        ],
    ),
    language(
        "la",
        "Latin",
        &[
            "et", "in", "est", "non", "ad", "cum", "ut", "sed", "quod", "qui", "atque", "ab",
        ],
    ),
    language(
        "no",
        "Norwegian",
        &[
            "og", "det", "å", "en", "til", "er", "av", "ikke", "jeg", "han", "ble", "på",
        ],
    ),
    language(
        "pl",
        "Polish",
        &[
            "i", "w", "nie", "się", "na", "z", "że", "do", "to", "jest", "był", "jak",
        ],
    ),
    language(
        "pt",
        "Portuguese",
        &[
            "o", "de", "que", "e", "não", "um", "uma", "os", "do", "da", "com", "era",
        ],
    ),
    language(
        "ro",
        "Romanian",
        &[
            "și", "în", "de", "nu", "a", "la", "cu", "un", "o", "să", "că", "era",
        ],
    ),
    language(
        "ru",
        "Russian",
        &[
            "и", "в", "не", "на", "что", "он", "я", "с", "как", "это", "его", "она",
        ],
    ),
    language(
        "es",
        "Spanish",
        &[
            "el", "la", "de", "que", "y", "en", "los", "las", "un", "una", "no", "con",
        ],
    ),
    language(
        "sv",
        "Swedish",
        &[
            "och", "det", "att", "en", "den", "till", "är", "av", "inte", "jag", "han", "var",
        ],
    ),
    language(
        "tr",
        "Turkish",
        &[
            "ve", "bir", "bu", "da", "de", "için", "ile", "çok", "o", "ne", "gibi", "değil",
        ],
    ),
    language(
        "uk",
        "Ukrainian",
        &[
            "і", "в", "не", "на", "що", "він", "я", "з", "як", "це", "його", "вона",
        ],
    ),
    language(OTHER, "Another language", &[]),
];

pub fn name(tag: &str) -> &'static str {
    LANGUAGES
        .iter()
        .find(|language| language.tag == tag)
        .map_or("Another language", |language| language.name)
}

/// The name as it stands inside a sentence.
pub fn within(tag: &str) -> &'static str {
    if known(tag).is_some() {
        name(tag)
    } else {
        "another language"
    }
}

/// The tag of a language this app has a name for, from one a book gives,
/// such as `pt-BR`.
pub fn known(tag: &str) -> Option<&'static str> {
    let main = tag.split(['-', '_']).next()?.trim().to_ascii_lowercase();
    // Books in Norwegian say which of its two written forms they are in.
    let main = match main.as_str() {
        "nb" | "nn" => "no",
        main => main,
    };
    LANGUAGES
        .iter()
        .find(|language| language.tag == main && language.tag != OTHER)
        .map(|language| language.tag)
}

/// The most words looked at. A page or two is enough to tell.
const SAMPLE: usize = 3_000;

/// Guesses the language of a text from its commonest words.
pub fn guess(text: &str) -> &'static str {
    let mut scores = [0_usize; COUNT];
    let mut count = 0;
    for word in text
        .split(|character: char| !character.is_alphabetic())
        .filter(|word| !word.is_empty())
        .take(SAMPLE)
    {
        count += 1;
        let word = word.to_lowercase();
        for (score, language) in scores.iter_mut().zip(&LANGUAGES) {
            *score += usize::from(language.common.contains(&word.as_str()));
        }
    }
    let best = scores
        .iter()
        .enumerate()
        .max_by_key(|(_, score)| **score)
        .map_or(0, |(at, _)| at);
    // Fewer than one word in ten means it is none of them.
    if scores[best] * 10 < count || count == 0 {
        return OTHER;
    }
    LANGUAGES[best].tag
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_of_each_sample_is_guessed_from_its_words() {
        for sample in &crate::texts::SAMPLES {
            assert_eq!(guess(sample.text), sample.language, "{}", sample.title);
        }
    }

    #[test]
    fn a_text_in_no_language_here_is_filed_as_another_one() {
        assert_eq!(guess(""), OTHER);
        assert_eq!(guess("kuku kaka keke koko kiki"), OTHER);
        assert_eq!(name(OTHER), "Another language");
    }

    #[test]
    fn the_tag_in_a_book_is_understood_with_its_country_and_without() {
        assert_eq!(known("pt-BR"), Some("pt"));
        assert_eq!(known("FR"), Some("fr"));
        assert_eq!(known("nb"), Some("no"));
        assert_eq!(known("und"), None);
        assert_eq!(known("tlh"), None);
    }
}
