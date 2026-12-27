//! The words met in one language: those being learned and those known. A word
//! in neither list is a new one.

use std::collections::BTreeMap;

/// The first line of a saved list, which says what the rest is.
const HEAD: &str = "known-words 1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Knowing {
    Learning,
    Known,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Held {
    knowing: Knowing,
    /// The word as it is written, which in German is not always the key.
    form: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Words {
    held: BTreeMap<String, Held>,
}

/// How many words of each kind there are, on a page or in a list.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counts {
    pub new: usize,
    pub learning: usize,
    pub known: usize,
}

/// What a word is found by: in small letters, with one kind of apostrophe.
pub fn key(word: &str) -> String {
    word.chars()
        .filter(|letter| *letter != '\u{ad}')
        .map(|letter| if letter == '\'' { '’' } else { letter })
        .flat_map(char::to_lowercase)
        .collect()
}

/// The word as it should stand in a list. The capital a sentence begins with
/// is no part of it.
pub fn form(word: &str, opens_sentence: bool) -> String {
    let word: String = word.chars().filter(|letter| *letter != '\u{ad}').collect();
    if opens_sentence {
        key(&word)
    } else {
        word
    }
}

impl Words {
    pub fn get(&self, key: &str) -> Option<Knowing> {
        self.held.get(key).map(|held| held.knowing)
    }

    pub fn form<'a>(&'a self, key: &'a str) -> &'a str {
        self.held.get(key).map_or(key, |held| held.form.as_str())
    }

    /// Puts a word in one of the lists. One that is in the other moves and
    /// keeps the form it was first met in.
    pub fn set(&mut self, form: &str, knowing: Knowing) {
        self.held
            .entry(key(form))
            .and_modify(|held| held.knowing = knowing)
            .or_insert_with(|| Held {
                knowing,
                form: form.to_owned(),
            });
    }

    pub fn forget(&mut self, key: &str) {
        self.held.remove(key);
    }

    pub fn counts(&self) -> Counts {
        let known = self
            .held
            .values()
            .filter(|held| held.knowing == Knowing::Known)
            .count();
        Counts {
            new: 0,
            learning: self.held.len() - known,
            known,
        }
    }

    /// The words of one list as they would stand in a dictionary, an accent
    /// making no difference to the order.
    pub fn list(&self, knowing: Knowing) -> Vec<String> {
        let mut out: Vec<(String, &String)> = self
            .held
            .iter()
            .filter(|(_, held)| held.knowing == knowing)
            .map(|(key, _)| (key.chars().map(plain).collect(), key))
            .collect();
        out.sort();
        out.into_iter().map(|(_, key)| key.clone()).collect()
    }

    /// How long the saved list is, in bytes.
    pub fn size(&self) -> usize {
        HEAD.len()
            + 1
            + self
                .held
                .values()
                .map(|held| held.form.len() + 2)
                .sum::<usize>()
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = String::with_capacity(self.size());
        out.push_str(HEAD);
        out.push('\n');
        for held in self.held.values() {
            out.push(match held.knowing {
                Knowing::Learning => '?',
                Knowing::Known => '=',
            });
            out.push_str(&held.form);
            out.push('\n');
        }
        out.into_bytes()
    }

    /// Reads a saved list, passing over a line that is damaged. `None` if
    /// this is not a list at all, or is one from a later version, so that it
    /// is not written over.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let text = String::from_utf8_lossy(bytes);
        let rest = text.strip_prefix(HEAD)?;
        let mut out = Self::default();
        for line in rest.lines() {
            let mut letters = line.chars();
            let knowing = match letters.next() {
                Some('?') => Knowing::Learning,
                Some('=') => Knowing::Known,
                _ => continue,
            };
            let form = letters.as_str();
            if form.chars().any(char::is_alphabetic) && !form.contains('\u{fffd}') {
                out.set(form, knowing);
            }
        }
        Some(out)
    }

    /// Both lists as a Markdown document, for the owner's computer.
    pub fn markdown(&self, language: &str) -> String {
        use std::fmt::Write as _;
        let mut out = format!("# Words in {language}\n");
        for (title, knowing) in [("Learning", Knowing::Learning), ("Known", Knowing::Known)] {
            let words = self.list(knowing);
            if words.is_empty() {
                continue;
            }
            let _ = write!(out, "\n## {title}\n\n");
            for key in &words {
                let _ = writeln!(out, "- {}", self.form(key));
            }
        }
        out
    }
}

/// A letter without its accent, for putting words in order.
const fn plain(letter: char) -> char {
    match letter {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'æ' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' | 'đ' | 'ð' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => 'e',
        'ğ' | 'ģ' => 'g',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' => 'i',
        'ł' | 'ľ' | 'ļ' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ő' | 'œ' => 'o',
        'ŕ' | 'ř' => 'r',
        'ś' | 'š' | 'ş' | 'ș' | 'ß' => 's',
        'ť' | 'ţ' | 'ț' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        letter => letter,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words() -> Words {
        let mut words = Words::default();
        words.set("zebra", Knowing::Known);
        words.set("été", Knowing::Known);
        words.set("Wald", Knowing::Learning);
        words.set("eau", Knowing::Known);
        words
    }

    #[test]
    fn a_word_is_the_same_word_with_a_capital_or_another_apostrophe() {
        assert_eq!(key("L'Homme"), "l’homme");
        assert_eq!(key("ÉTÉ"), "été");
        assert_eq!(key("Wald\u{ad}weg"), "waldweg");
        assert_eq!(form("Elle", true), "elle");
        assert_eq!(form("Wald", false), "Wald");
    }

    #[test]
    fn a_word_moves_from_one_list_to_the_other_and_keeps_its_form() {
        let mut words = words();
        assert_eq!(words.get("wald"), Some(Knowing::Learning));
        words.set("wald", Knowing::Known);
        assert_eq!(words.get("wald"), Some(Knowing::Known));
        assert_eq!(words.form("wald"), "Wald");
        assert_eq!(
            words.counts(),
            Counts {
                new: 0,
                learning: 0,
                known: 4
            }
        );
        words.forget("wald");
        assert_eq!(words.get("wald"), None);
        assert_eq!(words.form("wald"), "wald");
    }

    #[test]
    fn a_saved_list_is_read_back_as_it_was() {
        let words = words();
        assert_eq!(words.encode().len(), words.size());
        assert_eq!(Words::decode(&words.encode()), Some(words));
        assert_eq!(
            Words::decode(&Words::default().encode()),
            Some(Words::default())
        );
    }

    #[test]
    fn a_damaged_line_costs_one_word_and_another_file_is_left_alone() {
        let mut bytes = words().encode();
        bytes.extend_from_slice(b"!what\n=\xff\xfe\n=fin\n?\n");
        let words = Words::decode(&bytes).expect("a list");
        assert_eq!(words.get("fin"), Some(Knowing::Known));
        assert_eq!(words.counts().known, 4);
        assert_eq!(Words::decode(b"known-words 2\n=fin\n"), None);
        assert_eq!(Words::decode(b""), None);
    }

    #[test]
    fn an_accent_makes_no_difference_to_the_order_of_a_list() {
        assert_eq!(words().list(Knowing::Known), ["eau", "été", "zebra"]);
    }

    #[test]
    fn the_copy_for_the_computer_has_both_lists_under_their_names() {
        assert_eq!(
            words().markdown("French"),
            "# Words in French\n\n## Learning\n\n- Wald\n\n## Known\n\n- eau\n- été\n- zebra\n"
        );
        assert_eq!(Words::default().markdown("French"), "# Words in French\n");
    }
}
