//! Where a word may break across two lines.
//!
//! Justified text on a narrow e-ink column opens wide gaps between words
//! whenever a long word has to move whole to the next line. Breaking that
//! word with a hyphen keeps the spacing even, which is what makes a page read
//! as typeset rather than as a web page. The break points come from the
//! published hyph-utf8 patterns, applied with
//! Liang's algorithm, and each language's exception list overrides the
//! patterns for the words it names.
//!
//! The data files carry their original copyright and licence notices at the
//! top, which must travel with them.

use std::collections::HashMap;
use std::sync::OnceLock;

/// Which spelling's patterns decide the breaks. The English lists were trained on
/// different word lists, so the same word can break differently: British
/// usage favours breaks by etymology where American usage follows
/// pronunciation.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Hyphenation {
    UsEnglish,
    BritishEnglish,
    French,
    Spanish,
    Italian,
    Portuguese,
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
        table.right = right.unwrap_or(DEFAULT_RIGHT);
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
        Hyphenation::French => {
            static TABLE: OnceLock<Table> = OnceLock::new();
            TABLE.get_or_init(|| Table::parse(include_str!("hyphenation/fr.txt")))
        }
        Hyphenation::Spanish => {
            static TABLE: OnceLock<Table> = OnceLock::new();
            TABLE.get_or_init(|| Table::parse(include_str!("hyphenation/es.txt")))
        }
        Hyphenation::Italian => {
            static TABLE: OnceLock<Table> = OnceLock::new();
            TABLE.get_or_init(|| Table::parse(include_str!("hyphenation/it.txt")))
        }
        Hyphenation::Portuguese => {
            static TABLE: OnceLock<Table> = OnceLock::new();
            TABLE.get_or_init(|| Table::parse(include_str!("hyphenation/pt.txt")))
        }
        Hyphenation::UsEnglish => {
            US_ENGLISH.get_or_init(|| Table::parse(include_str!("hyphenation/en-us.txt")))
        }
        Hyphenation::BritishEnglish => {
            BRITISH_ENGLISH.get_or_init(|| Table::parse(include_str!("hyphenation/en-gb.txt")))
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
    let table = table(language);
    breaks_in(table, word, true, table.right)
}

/// The letters that a web page may leave after a hyphen. Browsers go one
/// further than the files do, and a narrow column of a page is laid out with
/// that in mind.
const RIGHT_ON_A_PAGE: usize = 2;

impl Hyphenation {
    /// The spelling behind a language tag such as `en-GB`, or none when there
    /// are no patterns for it. English that names no other place breaks as in
    /// the US, which is also what browsers do.
    #[must_use]
    pub fn of_language(tag: &str) -> Option<Self> {
        let mut parts = tag.split('-');
        match parts.next()?.to_ascii_lowercase().as_str() {
            "en" => {}
            "fr" => return Some(Self::French),
            "es" => return Some(Self::Spanish),
            "pt" => return Some(Self::Portuguese),
            "it" => return Some(Self::Italian),
            _ => return None,
        }
        let british = parts.next().is_some_and(|p| p.eq_ignore_ascii_case("gb"));
        Some(if british {
            Self::BritishEnglish
        } else {
            Self::UsEnglish
        })
    }

    /// The byte offsets after which a word on a web page may be broken. The
    /// same places as in a book, and those that leave two letters as well.
    #[must_use]
    pub fn breaks_on_a_page(self, word: &str) -> Vec<usize> {
        breaks_in(table(self), word, true, RIGHT_ON_A_PAGE)
    }
}

/// The work behind [`breaks`], with the exception list optional so that a
/// test can show what the patterns alone would have done to a listed word.
fn breaks_in(table: &Table, word: &str, use_exceptions: bool, right: usize) -> Vec<usize> {
    let letters = word.chars().count();
    if letters < table.left + right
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
    let exception = if use_exceptions {
        table.exceptions.get(padded.trim_matches('.'))
    } else {
        None
    };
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

    let last_allowed = letters - right;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders a word with a hyphen at each break, which makes a failing
    /// assertion readable at a glance.
    fn hyphenated(word: &str, language: Hyphenation) -> String {
        let mut out = String::new();
        let mut from = 0;
        for at in breaks(word, language) {
            out.push_str(&word[from..at]);
            out.push('-');
            from = at;
        }
        out.push_str(&word[from..]);
        out
    }

    #[test]
    fn hyphenation_breaks_where_the_us_patterns_say() {
        assert_eq!(
            hyphenated("hyphenation", Hyphenation::UsEnglish),
            "hy-phen-ation"
        );
    }

    #[test]
    fn common_long_words_break_at_their_syllables_in_us_english() {
        for expected in [
            "type-set-ting",
            "in-for-ma-tion",
            "de-vel-op-ment",
            "pho-tog-ra-phy",
            "un-der-stand-ing",
            "com-mu-ni-ca-tion",
            "lab-o-ra-tory",
        ] {
            let word = expected.replace('-', "");
            assert_eq!(hyphenated(&word, Hyphenation::UsEnglish), expected);
        }
    }

    #[test]
    fn a_break_that_would_leave_fewer_than_three_letters_behind_it_is_dropped() {
        // The patterns allow com-put-er, but "er" alone on the next line is
        // shorter than the right minimum.
        assert_eq!(hyphenated("computer", Hyphenation::UsEnglish), "com-puter");
    }

    #[test]
    fn a_web_page_may_leave_two_letters_after_the_hyphen() {
        let us = Hyphenation::of_language("en-US").unwrap();
        assert_eq!(us.breaks_on_a_page("computer"), [3, 6]);
        assert!(us.breaks_on_a_page("the").is_empty());
    }

    #[test]
    fn accented_breaks_are_byte_offsets_in_the_original_word() {
        for (tag, word) in [
            ("fr-CA", "éducation"),
            ("es", "biblioteca"),
            ("it", "biblioteca"),
            ("pt-BR", "educação"),
        ] {
            let offsets = breaks(word, Hyphenation::of_language(tag).unwrap());
            assert!(!offsets.is_empty(), "{word}");
            assert!(offsets.iter().all(|&i| word.is_char_boundary(i)
                && word[..i].chars().count() >= 2
                && word[i..].chars().count() >= 2));
        }
    }

    #[test]
    fn a_language_tag_leads_to_its_spelling_and_others_to_none() {
        let of = Hyphenation::of_language;
        assert_eq!(of("en"), Some(Hyphenation::UsEnglish));
        assert_eq!(of("EN-gb"), Some(Hyphenation::BritishEnglish));
        assert_eq!(of("en-AU"), Some(Hyphenation::UsEnglish));
        assert_eq!(of("de"), None);
        assert_eq!(of(""), None);
    }

    #[test]
    fn a_word_shorter_than_both_minimums_together_is_never_broken() {
        for word in ["into", "also", "the", "a", ""] {
            assert!(breaks(word, Hyphenation::UsEnglish).is_empty(), "{word}");
            assert!(
                breaks(word, Hyphenation::BritishEnglish).is_empty(),
                "{word}"
            );
        }
    }

    #[test]
    fn both_files_ask_for_two_letters_before_a_break_and_three_after_it() {
        for language in [Hyphenation::UsEnglish, Hyphenation::BritishEnglish] {
            let table = table(language);
            assert_eq!((table.left, table.right), (2, 3), "{language:?}");
        }
    }

    #[test]
    fn every_pattern_and_exception_in_both_files_is_loaded() {
        let us = table(Hyphenation::UsEnglish);
        let gb = table(Hyphenation::BritishEnglish);
        assert_eq!((us.patterns.len(), us.exceptions.len()), (4938, 14));
        assert_eq!((gb.patterns.len(), gb.exceptions.len()), (8527, 8));
    }

    #[test]
    fn a_word_on_the_exception_list_follows_the_list_and_not_the_patterns() {
        let us = table(Hyphenation::UsEnglish);
        let patterns_alone = |word: &str| {
            let mut out = String::from(word);
            for at in breaks_in(us, word, false, us.right).into_iter().rev() {
                out.insert(at, '-');
            }
            out
        };
        assert_eq!(patterns_alone("reciprocity"), "rec-i-proc-ity");
        assert_eq!(
            hyphenated("reciprocity", Hyphenation::UsEnglish),
            "reci-procity"
        );
        assert_eq!(patterns_alone("project"), "pro-ject");
        assert_eq!(hyphenated("project", Hyphenation::UsEnglish), "project");
        assert_eq!(patterns_alone("table"), "table");
        assert_eq!(hyphenated("table", Hyphenation::UsEnglish), "ta-ble");
    }

    #[test]
    fn british_english_breaks_some_words_differently_from_us_english() {
        assert_eq!(
            hyphenated("hyphenation", Hyphenation::BritishEnglish),
            "hy-phen-a-tion"
        );
        assert_eq!(
            hyphenated("information", Hyphenation::BritishEnglish),
            "in-form-a-tion"
        );
        assert_eq!(
            hyphenated("knowledge", Hyphenation::UsEnglish),
            "knowl-edge"
        );
        assert_eq!(
            hyphenated("knowledge", Hyphenation::BritishEnglish),
            "know-ledge"
        );
        assert_eq!(
            hyphenated("manuscript", Hyphenation::UsEnglish),
            "man-u-script"
        );
        assert_eq!(
            hyphenated("manuscript", Hyphenation::BritishEnglish),
            "ma-nu-script"
        );
    }

    #[test]
    fn offsets_after_an_accented_letter_land_on_a_character_boundary() {
        let word = "décolletage";
        let offsets = breaks(word, Hyphenation::UsEnglish);
        assert_eq!(offsets, vec![3, 6]);
        assert!(offsets.iter().all(|&at| word.is_char_boundary(at)));
        assert_eq!(
            hyphenated("smörgåsbord", Hyphenation::BritishEnglish),
            "smör-gås-bord"
        );
    }

    #[test]
    fn a_capitalised_word_breaks_exactly_like_its_lowercase_form() {
        for language in [Hyphenation::UsEnglish, Hyphenation::BritishEnglish] {
            assert_eq!(
                breaks("Hyphenation", language),
                breaks("hyphenation", language)
            );
            assert_eq!(
                breaks("HYPHENATION", language),
                breaks("hyphenation", language)
            );
            assert_eq!(
                breaks("Übermensch", language),
                breaks("übermensch", language)
            );
        }
    }

    #[test]
    fn a_word_holding_a_digit_or_punctuation_is_never_broken() {
        for word in [
            "hyphen4tion",
            "hyphen-ation",
            "hyphenation's",
            "hyphenation\u{2019}s",
            "hyphenation.",
            "\"hyphenation",
            "hyphen ation",
            "nai\u{308}vety",
        ] {
            assert!(breaks(word, Hyphenation::UsEnglish).is_empty(), "{word}");
            assert!(
                breaks(word, Hyphenation::BritishEnglish).is_empty(),
                "{word}"
            );
        }
    }

    #[test]
    fn odd_input_never_panics_and_only_returns_ascending_inner_boundaries() {
        let long = "a".repeat(200);
        let long_real = "hyphenation".repeat(5);
        let mut words: Vec<String> = [
            "",
            ".",
            "..",
            "-",
            "\u{308}\u{308}\u{308}\u{308}\u{308}",
            "e\u{301}cole",
            "👍👍👍👍👍👍",
            "family👨‍👩‍👧done",
            "İstanbulite",
            "ǅemaludin",
            "ﬁnancial",
            "straße",
            "日本語のテキストです",
            "مرحبابالعالم",
            "Ωmegalomania",
            "\u{0}\u{0}\u{0}\u{0}\u{0}\u{0}",
            "\u{feff}hyphenation",
            &long,
            &long_real,
        ]
        .iter()
        .map(|word| (*word).to_string())
        .collect();

        // A fixed pseudo-random spread of mixed letters and oddities.
        let pool: Vec<char> = "abcdefghijklmnopqrstuvwxyzéüßøİΣЖ日\u{301}\u{200d}🙂-'.9 "
            .chars()
            .collect();
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        for _ in 0..2_000 {
            let mut word = String::new();
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let length = usize::try_from(state % 80).unwrap_or(0);
            for _ in 0..length {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                let pick = usize::try_from(state % pool.len() as u64).unwrap_or(0);
                word.push(pool[pick]);
            }
            words.push(word);
        }

        for word in &words {
            for language in [Hyphenation::UsEnglish, Hyphenation::BritishEnglish] {
                let offsets = breaks(word, language);
                assert!(offsets.windows(2).all(|pair| pair[0] < pair[1]), "{word}");
                assert!(
                    offsets
                        .iter()
                        .all(|&at| at > 0 && at < word.len() && word.is_char_boundary(at)),
                    "{word}"
                );
            }
        }
        assert!(breaks(&long, Hyphenation::UsEnglish).is_empty());
    }

    /// A rough cost on the build machine, to compare against a single 1 GHz
    /// core. Run with `cargo test --release -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing only"]
    fn parsing_and_ten_thousand_words_take_a_measurable_time() {
        use std::time::Instant;

        for (name, source) in [
            ("US English", include_str!("hyphenation/en-us.txt")),
            ("British English", include_str!("hyphenation/en-gb.txt")),
        ] {
            let started = Instant::now();
            let table = Table::parse(source);
            println!(
                "{name}: parsed {} patterns in {:?}",
                table.patterns.len(),
                started.elapsed()
            );
        }

        let sample = [
            "hyphenation",
            "information",
            "development",
            "photography",
            "understanding",
            "communication",
            "international",
            "conversation",
            "relationship",
            "particularly",
            "immediately",
            "independent",
            "mathematics",
            "dictionary",
            "laboratory",
            "television",
            "temperature",
            "extraordinary",
            "knowledge",
            "characters",
            "beautiful",
            "different",
            "important",
            "possible",
            "probably",
            "children",
            "language",
            "algorithm",
            "typesetting",
            "everything",
            "Afterwards",
            "Elizabeth",
            "the",
            "and",
            "of",
            "would",
            "could",
            "remembered",
            "nevertheless",
            "philosophy",
        ];
        for language in [Hyphenation::UsEnglish, Hyphenation::BritishEnglish] {
            let _ = breaks("warm", language);
            let started = Instant::now();
            let mut total = 0;
            for word in sample.iter().cycle().take(10_000) {
                total += breaks(word, language).len();
            }
            println!(
                "{language:?}: 10,000 words in {:?}, {total} breaks",
                started.elapsed()
            );
        }
    }
}
