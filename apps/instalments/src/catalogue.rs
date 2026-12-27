//! Every novel in English in Project Gutenberg's catalogue, to be looked for
//! by title and author.
//!
//! It is a third of a megabyte packed and under a megabyte open, so it is
//! opened when somebody goes to look for a novel and let go of afterwards.

use crate::novels::{self, words_in, Novel};

/// The most that a search gives back. Nobody turns more pages than these
/// make, and another word finds it sooner.
const MOST: usize = 120;

pub struct Catalogue {
    text: String,
}

impl Catalogue {
    pub fn open() -> Self {
        Self {
            text: novels::unpacked(include_bytes!("novels.z")),
        }
    }

    /// Novels with every word of `wanted` at the start of a word in their
    /// title or their author's name. Titles that start with it come first,
    /// then those most often fetched.
    pub fn search(&self, wanted: &str) -> Vec<Novel> {
        let wanted = folded(wanted);
        let words: Vec<&str> = wanted.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        let whole = words.join(" ");
        let mut found: Vec<(u32, &str, &str)> = Vec::new();
        let (mut author, mut by) = ("", String::new());
        for line in self.text.lines() {
            if let Some(name) = line.strip_prefix('@') {
                author = name;
                by = folded(name);
                continue;
            }
            let mut fields = line.split('\t');
            let (liked, title) = (fields.nth(2).unwrap_or("0"), fields.next().unwrap_or(""));
            let named = folded(title);
            let has = |text: &str, word: &str| text.split(' ').any(|known| known.starts_with(word));
            if !words.iter().all(|word| has(&named, word) || has(&by, word)) {
                continue;
            }
            let bare = named.strip_prefix("the ").unwrap_or(&named);
            let near = u32::from(named.starts_with(&whole) || bare.starts_with(&whole)) * 10
                + u32::from(bare == whole || named == whole) * 5
                + liked.parse::<u32>().unwrap_or(0);
            found.push((near, line, author));
        }
        found.sort_by_key(|(near, _, _)| std::cmp::Reverse(*near));
        found
            .into_iter()
            .take(MOST)
            .filter_map(|(_, line, author)| novel(line, author))
            .collect()
    }

    /// How many novels are in it.
    #[cfg(test)]
    fn count(&self) -> usize {
        self.text
            .lines()
            .filter(|line| !line.starts_with('@'))
            .count()
    }
}

fn novel(line: &str, author: &str) -> Option<Novel> {
    let mut fields = line.split('\t');
    let id = fields.next()?.parse().ok()?;
    if let Some(chosen) = novels::find(id) {
        return Some(chosen.clone());
    }
    let thousands = fields.next()?.parse().ok()?;
    let _liked = fields.next()?;
    let title = fields.next()?.to_owned();
    Some(Novel {
        id,
        files: vec![id],
        title,
        author: author.to_owned(),
        translator: fields.next().unwrap_or("").to_owned(),
        language: "en".to_owned(),
        words: words_in(thousands),
        thousands,
        ..Novel::default()
    })
}

/// Text in small letters without its accents and signs, one space between
/// words, so "Les Misérables" is found by somebody whose keyboard has no é.
pub fn folded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut gap = false;
    for sign in text.chars() {
        let plain = match sign {
            '\'' | '\u{2019}' | '.' => continue,
            'à'..='å' | 'À'..='Å' | 'ā' | 'ă' | 'ą' => "a",
            'æ' | 'Æ' => "ae",
            'ç' | 'Ç' | 'ć' | 'č' | 'Č' => "c",
            'è'..='ë' | 'È'..='Ë' | 'ē' | 'ę' | 'ě' => "e",
            'ì'..='ï' | 'Ì'..='Ï' | 'ī' => "i",
            'ñ' | 'Ñ' | 'ń' | 'ň' => "n",
            'ò'..='ö' | 'ø' | 'Ò'..='Ö' | 'Ø' | 'ō' | 'ő' => "o",
            'œ' | 'Œ' => "oe",
            'ù'..='ü' | 'Ù'..='Ü' | 'ū' | 'ů' => "u",
            'ý' | 'ÿ' => "y",
            'ł' | 'Ł' => "l",
            'ś' | 'š' | 'Š' | 'Ś' => "s",
            'ż' | 'ź' | 'ž' | 'Ż' | 'Ž' => "z",
            'ř' | 'Ř' => "r",
            'ß' => "ss",
            _ => "",
        };
        if plain.is_empty() && !sign.is_alphanumeric() {
            gap = !out.is_empty();
            continue;
        }
        if std::mem::take(&mut gap) {
            out.push(' ');
        }
        if plain.is_empty() {
            out.extend(sign.to_lowercase());
        } else {
            out.push_str(plain);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{folded, Catalogue};

    #[test]
    fn a_novel_is_found_by_its_title_its_author_or_a_piece_of_each() {
        let catalogue = Catalogue::open();
        // The figure on the front and on the page about the app.
        let said: usize = crate::pages::ALL_NOVELS.replace(',', "").parse().unwrap();
        assert_eq!(catalogue.count() / 100 * 100, said);
        let first = |words: &str| {
            catalogue
                .search(words)
                .first()
                .map(|novel| novel.title.clone())
        };
        assert_eq!(first("middlemarch").as_deref(), Some("Middlemarch"));
        assert!(catalogue
            .search("zola")
            .iter()
            .any(|novel| novel.author == "Émile Zola"));
        let both = catalogue.search("trollope ward");
        assert!(
            both.iter().any(|novel| novel.title == "The Warden"),
            "{both:?}"
        );
        assert!(catalogue.search("  ").is_empty());
        assert!(catalogue.search("qqqqzzzz").is_empty());
        assert!(catalogue.search("the").len() <= super::MOST);
    }

    #[test]
    fn a_book_the_catalogue_calls_copyrighted_is_in_neither_list() {
        // Two of the files Project Gutenberg gives out with the permission of
        // whoever holds the rights.
        let catalogue = Catalogue::open();
        for (words, id) in [
            ("metamorphosis", 5_200),
            ("little brother doctorow", 30_142),
        ] {
            let found = catalogue.search(words);
            assert!(found.iter().all(|novel| novel.id != id), "{words}");
        }
        assert!(super::novels::find(5_200).is_none());
    }

    #[test]
    fn accents_and_signs_do_not_matter_to_a_search() {
        assert_eq!(folded("Les  Misérables!"), "les miserables");
        assert_eq!(folded("Émile Zola, D’Artagnan"), "emile zola dartagnan");
        assert_eq!(folded("—"), "");
    }
}
