//! The bundled puzzles: a grid, its words, and the sentence left over.
//!
//! `make/generate.py` writes them from the lists in `make/lists.txt`. A grid
//! holds no letter that is only there to fill a square. What the words leave
//! free spells a sentence about the subject, so the last word found is not
//! quite the end.

use std::sync::OnceLock;

/// Squares along each side. Eleven gives a finger seven millimetres a square
/// on a six inch panel and room for a word of eleven letters.
pub const SIDE: usize = 11;
pub const SQUARES: usize = SIDE * SIDE;

const TEXT: &str = include_str!("../assets/puzzles.txt");

/// East, then round the compass by eighths, as the generator numbers them.
const STEPS: [(isize, isize); 8] = [
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
    (0, -1),
    (1, -1),
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Word {
    /// As a person would write it, with its spaces and capitals.
    pub text: String,
    /// The squares it lies on, from its first letter to its last.
    pub cells: Vec<usize>,
}

impl Word {
    /// The letters as they stand in the grid.
    pub fn letters(&self) -> String {
        letters(&self.text)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Puzzle {
    pub id: String,
    pub title: String,
    pub section: String,
    /// The sentence the unused letters spell.
    pub sentence: String,
    /// The page the sentence was checked against.
    pub source: String,
    pub grid: Vec<char>,
    pub words: Vec<Word>,
}

impl Puzzle {
    /// Which squares belong to a word, so that the rest can be read.
    pub fn used(&self) -> Vec<bool> {
        let mut used = vec![false; SQUARES];
        for cell in self.words.iter().flat_map(|word| &word.cells) {
            used[*cell] = true;
        }
        used
    }
}

/// The capitals a phrase puts in the grid, without its spaces and marks.
pub fn letters(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphabetic)
        .map(|letter| letter.to_ascii_uppercase())
        .collect()
}

/// The squares from `start` for `length` letters, or `None` where they would
/// leave the grid.
fn run(start: (usize, usize), way: usize, length: usize) -> Option<Vec<usize>> {
    let (across, down) = *STEPS.get(way)?;
    let (mut column, mut row) = start;
    let mut cells = Vec::with_capacity(length);
    for step in 0..length {
        if step > 0 {
            column = column.checked_add_signed(across)?;
            row = row.checked_add_signed(down)?;
        }
        if column >= SIDE || row >= SIDE {
            return None;
        }
        cells.push(row * SIDE + column);
    }
    Some(cells)
}

fn word(line: &str) -> Option<Word> {
    let mut fields = line.split('|');
    let text = fields.next()?.to_owned();
    let mut number = || fields.next()?.parse::<usize>().ok();
    let start = (number()?, number()?);
    let cells = run(start, number()?, letters(&text).len())?;
    Some(Word { text, cells })
}

/// Reads the bundled text. A line it cannot follow is left out, and the
/// tests insist that there is none.
fn parse(text: &str) -> Vec<Puzzle> {
    let mut puzzles: Vec<Puzzle> = Vec::new();
    for line in text.lines() {
        let Some(mark) = line.chars().next() else {
            continue;
        };
        let rest = &line[mark.len_utf8()..];
        if mark == '=' {
            let mut fields = rest.split('|').map(str::to_owned);
            if let (Some(id), Some(title), Some(section)) =
                (fields.next(), fields.next(), fields.next())
            {
                puzzles.push(Puzzle {
                    id,
                    title,
                    section,
                    sentence: String::new(),
                    source: String::new(),
                    grid: Vec::new(),
                    words: Vec::new(),
                });
            }
            continue;
        }
        let Some(puzzle) = puzzles.last_mut() else {
            continue;
        };
        match mark {
            '>' => rest.clone_into(&mut puzzle.sentence),
            '@' => rest.clone_into(&mut puzzle.source),
            '+' => puzzle.grid = rest.chars().collect(),
            '-' => puzzle.words.extend(word(rest)),
            _ => {}
        }
    }
    puzzles
}

/// Every puzzle, in the order the list shows them.
pub fn all() -> &'static [Puzzle] {
    static PUZZLES: OnceLock<Vec<Puzzle>> = OnceLock::new();
    PUZZLES.get_or_init(|| parse(TEXT))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// How often a word can be read in a grid, in any of the eight ways.
    fn readings(puzzle: &Puzzle, word: &str) -> usize {
        let word: Vec<char> = word.chars().collect();
        (0..SQUARES)
            .flat_map(|cell| (0..STEPS.len()).map(move |way| (cell, way)))
            .filter_map(|(cell, way)| run((cell % SIDE, cell / SIDE), way, word.len()))
            .filter(|cells| {
                cells
                    .iter()
                    .zip(&word)
                    .all(|(cell, letter)| puzzle.grid[*cell] == *letter)
            })
            .count()
    }

    #[test]
    fn every_line_of_the_bundled_text_is_understood() {
        let words = TEXT.lines().filter(|line| line.starts_with('-')).count();
        let grids = TEXT.lines().filter(|line| line.starts_with('=')).count();
        assert_eq!(all().len(), grids);
        assert_eq!(all().iter().map(|p| p.words.len()).sum::<usize>(), words);
        let ids: BTreeSet<_> = all().iter().map(|p| &p.id).collect();
        assert_eq!(ids.len(), all().len(), "two puzzles share a name");
    }

    #[test]
    fn every_word_is_where_the_puzzle_says_and_nowhere_else() {
        for puzzle in all() {
            assert_eq!(puzzle.grid.len(), SQUARES, "{}", puzzle.id);
            assert!(puzzle.grid.iter().all(char::is_ascii_uppercase));
            assert!((9..=16).contains(&puzzle.words.len()), "{}", puzzle.id);
            for word in &puzzle.words {
                let read: String = word.cells.iter().map(|cell| puzzle.grid[*cell]).collect();
                assert_eq!(read, word.letters(), "{}", puzzle.id);
                assert_eq!(readings(puzzle, &read), 1, "{}: {read}", puzzle.id);
            }
        }
    }

    #[test]
    fn the_letters_no_word_uses_spell_the_sentence_and_nothing_else() {
        for puzzle in all() {
            let spare: String = puzzle
                .used()
                .iter()
                .zip(&puzzle.grid)
                .filter(|(used, _)| !**used)
                .map(|(_, letter)| *letter)
                .collect();
            assert_eq!(spare, letters(&puzzle.sentence), "{}", puzzle.id);
            assert!(!puzzle.source.is_empty(), "{}", puzzle.id);
        }
    }

    #[test]
    fn a_damaged_line_is_left_out_and_the_rest_is_kept() {
        let text = "stray\n=a|One|Things\n+ABC\n-Cat|0|0|0\n-Dog|9|0|0\n-Owl|x|0|0\n-Emu|1\n";
        let puzzles = parse(text);
        assert_eq!(puzzles.len(), 1);
        assert_eq!(puzzles[0].words.len(), 1);
        assert_eq!(puzzles[0].words[0].cells, [0, 1, 2]);
    }
}
