//! The bundled symbols, in the groups they are offered in.
//!
//! `make/build.py` draws them from the Mulberry set and writes the table. The
//! pictures stay packed until one is shown, since a page needs nine at most.

use kobo_image::Picture;
use std::sync::OnceLock;

const TABLE: &str = include_str!("../data/symbols.tsv");
const PACK: &[u8] = include_bytes!("../data/symbols.bin");
/// The group whose symbols the app uses itself and does not offer.
const OWN: &str = "Own";

#[derive(Debug, Eq, PartialEq)]
pub struct Symbol {
    /// What a saved day calls it. Never changed once released.
    pub key: &'static str,
    pub word: &'static str,
    group: usize,
    at: usize,
    size: usize,
}

struct Table {
    symbols: Vec<Symbol>,
    groups: Vec<&'static str>,
}

fn table() -> &'static Table {
    static READ: OnceLock<Table> = OnceLock::new();
    READ.get_or_init(|| {
        let mut table = Table {
            symbols: Vec::new(),
            groups: Vec::new(),
        };
        for line in TABLE.lines() {
            let mut cells = line.split('\t');
            let mut cell = || cells.next().unwrap_or_default();
            let (key, word, name) = (cell(), cell(), cell());
            let (at, size) = (cell().parse(), cell().parse());
            let (Ok(at), Ok(size)) = (at, size) else {
                continue;
            };
            if table.groups.last() != Some(&name) {
                table.groups.push(name);
            }
            table.symbols.push(Symbol {
                key,
                word,
                group: table.groups.len() - 1,
                at,
                size,
            });
        }
        table
    })
}

/// The symbol at `index`, or the first one for an index out of range, which
/// only a fault in this app could ask for.
pub fn get(index: usize) -> &'static Symbol {
    let symbols = &table().symbols;
    symbols.get(index).unwrap_or(&symbols[0])
}

pub fn find(key: &str) -> Option<usize> {
    table().symbols.iter().position(|symbol| symbol.key == key)
}

/// "Not sure yet", which stands in for a picture that is not here.
pub fn unsure() -> usize {
    find("what").unwrap_or(0)
}

/// The mark for the end of the day.
pub fn finished() -> usize {
    find("finish").unwrap_or(0)
}

/// The names of the groups, in order.
pub fn groups() -> impl Iterator<Item = &'static str> {
    table().groups.iter().copied().filter(|name| *name != OWN)
}

/// The symbols of the group at `index`, by their place in the table.
pub fn in_group(index: usize) -> Vec<usize> {
    let symbols = table().symbols.iter().enumerate();
    symbols
        .filter(|(_, symbol)| symbol.group == index)
        .map(|(place, _)| place)
        .collect()
}

/// Unpacks a symbol at its full size.
pub fn picture(index: usize) -> Option<Picture> {
    let symbol = get(index);
    let bytes = PACK.get(symbol.at..symbol.at + symbol.size)?;
    kobo_image::decode(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_symbol_unpacks_to_dark_lines_on_something_light() {
        for (index, symbol) in table().symbols.iter().enumerate() {
            let picture = picture(index).unwrap_or_else(|| panic!("{} is damaged", symbol.key));
            assert!(
                picture.width() <= 801 && picture.height() <= 640,
                "{} is too large",
                symbol.key
            );
            // Each fills the room it was cut to in one direction at least.
            assert!(
                picture.width() >= 799 || picture.height() >= 639,
                "{} is too small",
                symbol.key
            );
            let grey = picture.grey();
            assert!(grey.iter().any(|level| *level < 60), "{}", symbol.key);
            // The weekend is a framed page of a calendar with no white in it.
            assert!(grey.iter().any(|level| *level > 200), "{}", symbol.key);
        }
    }

    #[test]
    fn keys_and_words_are_used_once_and_words_are_short() {
        let mut keys = HashSet::new();
        let mut words = HashSet::new();
        for symbol in &table().symbols {
            assert!(keys.insert(symbol.key), "{} is there twice", symbol.key);
            assert!(words.insert(symbol.word), "{} is there twice", symbol.word);
            assert!(symbol.word.chars().count() <= 20, "{}", symbol.word);
        }
        assert_eq!(keys.len(), TABLE.lines().count(), "a line was not read");
    }

    #[test]
    fn the_symbols_the_app_uses_itself_are_there_and_not_offered() {
        assert_eq!(get(unsure()).word, "Not sure yet");
        assert_eq!(get(finished()).word, "Finished");
        assert!(!groups().any(|name| name == OWN));
        let offered: usize = groups()
            .enumerate()
            .map(|(index, _)| in_group(index).len())
            .sum();
        assert_eq!(
            offered,
            table().symbols.len() - in_group(groups().count()).len()
        );
        assert!(offered >= 150);
    }
}
