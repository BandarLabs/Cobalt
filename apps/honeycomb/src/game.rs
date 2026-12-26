//! The puzzles, the letters in hand and what has been found in each puzzle.
use std::ops::Range;

/// How many letters a puzzle has.
pub const LETTERS: usize = 7;
/// How many ways there are to play.
pub const WAYS: usize = 2;
/// Where the middle letter stands in a row of seven.
pub const MIDDLE: usize = 3;
/// The fewest letters in a word that counts.
pub const SHORTEST: usize = 4;

/// The two ways to make words from seven letters. Each has puzzles of its own,
/// since letters that are good for one make too few or too many words in the
/// other.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Way {
    /// Every word uses the middle letter, and a letter can be used again.
    Middle,
    /// Each letter is used once in a word.
    Once,
}

impl Way {
    pub const ALL: [Self; WAYS] = [Self::Middle, Self::Once];

    /// The most letters in hand. With the middle letter the longest word in
    /// the collection has fifteen, and a longer run would not fit on its line.
    pub const fn longest(self) -> usize {
        match self {
            Self::Middle => 16,
            Self::Once => LETTERS,
        }
    }

    /// Names a row of seven whatever order it lies in: its letters in the
    /// alphabet's order, with the middle one first where it matters.
    pub fn key(self, row: &str) -> String {
        let mut others: Vec<char> = row.chars().collect();
        let middle = (self == Self::Middle && others.len() > MIDDLE).then(|| others.remove(MIDDLE));
        others.sort_unstable();
        middle.into_iter().chain(others).collect()
    }

    /// The bundled puzzles, in the order they are numbered.
    pub fn pack(self) -> Vec<Puzzle> {
        match self {
            Self::Middle => include_str!("../assets/middle.txt"),
            Self::Once => include_str!("../assets/once.txt"),
        }
        .lines()
        .map(|line| Puzzle::parse(self, line))
        .collect()
    }
}

/// One line of the bundled collection.
pub struct Puzzle {
    pub way: Way,
    /// The letters in the order they are first dealt. The fourth is the
    /// middle one.
    pub letters: &'static str,
    /// The words to find: common ones only, by length and then alphabet.
    pub needed: Vec<&'static str>,
    /// Every rarer word the letters make. It is taken when typed, and the
    /// puzzle can be finished without it.
    pub others: Vec<&'static str>,
    /// Rude words, as sums. They are taken when typed too, but the collection
    /// holds only their sums, so no part of the app is able to show one.
    unlisted: Vec<u32>,
}

/// What the word lists say about a word.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verdict {
    Needed(usize),
    Other(usize),
    Unlisted(u32),
    Short,
    /// The word leaves out the middle letter.
    NoMiddle,
    Unknown,
}

/// FNV-1a in 32 bits, the same sum `tools/words.py` writes.
pub fn fingerprint(word: &str) -> u32 {
    word.bytes().fold(0x811c_9dc5, |sum, byte| {
        (sum ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

impl Puzzle {
    fn parse(way: Way, line: &'static str) -> Self {
        let mut parts = line.split('|');
        let mut next = || parts.next().expect("four parts in a bundled puzzle");
        Self {
            way,
            letters: next(),
            needed: next().split_whitespace().collect(),
            others: next().split_whitespace().collect(),
            unlisted: next()
                .split_whitespace()
                .map(|sum| u32::from_str_radix(sum, 16).expect("a bundled sum"))
                .collect(),
        }
    }

    pub fn middle(&self) -> char {
        char::from(self.letters.as_bytes()[MIDDLE])
    }

    /// What names the puzzle in a saved record, whatever order a later
    /// collection deals its letters in.
    pub fn key(&self) -> String {
        self.way.key(self.letters)
    }

    /// Whether a word that can be made here uses all seven letters.
    pub fn whole(&self, word: &str) -> bool {
        word.len() >= LETTERS && self.letters.chars().all(|letter| word.contains(letter))
    }

    pub fn judge(&self, word: &str) -> Verdict {
        if word.len() < SHORTEST {
            return Verdict::Short;
        }
        if self.way == Way::Middle && !word.contains(self.middle()) {
            return Verdict::NoMiddle;
        }
        if let Some(index) = self.needed.iter().position(|known| *known == word) {
            return Verdict::Needed(index);
        }
        if let Some(index) = self.others.iter().position(|known| *known == word) {
            return Verdict::Other(index);
        }
        let sum = fingerprint(word);
        if self.is_unlisted(sum) {
            Verdict::Unlisted(sum)
        } else {
            Verdict::Unknown
        }
    }

    pub fn is_unlisted(&self, sum: u32) -> bool {
        self.unlisted.contains(&sum)
    }

    /// The words to find, as one range for each length.
    pub fn lengths(&self) -> Vec<Range<usize>> {
        let mut groups: Vec<Range<usize>> = Vec::new();
        for (index, word) in self.needed.iter().enumerate() {
            match groups.last_mut() {
                Some(group) if self.needed[group.start].len() == word.len() => {
                    group.end = index + 1;
                }
                _ => groups.push(Range {
                    start: index,
                    end: index + 1,
                }),
            }
        }
        groups
    }

    /// Whether the letters in this order read as a word where they lie: an
    /// answer given away, or a rude word dealt by chance.
    fn spells(&self, order: &str) -> bool {
        (0..order.len()).any(|start| {
            (start + 2..order.len()).any(|last| {
                let run = &order[start..=last];
                self.is_unlisted(fingerprint(run))
                    || (run.len() >= SHORTEST
                        && self
                            .needed
                            .iter()
                            .chain(&self.others)
                            .any(|word| *word == run))
            })
        })
    }
}

/// What has been found in one puzzle, as places in its lists.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Progress {
    pub found: Vec<usize>,
    /// Needed words filled in for the player rather than found.
    pub shown: Vec<usize>,
    pub others: Vec<usize>,
    pub unlisted: Vec<u32>,
}

impl Progress {
    pub fn started(&self) -> bool {
        *self != Self::default()
    }
    pub fn finished(&self, puzzle: &Puzzle) -> bool {
        self.found.len() + self.shown.len() == puzzle.needed.len()
    }
    pub fn has(&self, needed: usize) -> bool {
        self.found.contains(&needed) || self.shown.contains(&needed)
    }
    /// Accepted words that were not asked for, the unlisted ones included.
    pub fn extra(&self) -> usize {
        self.others.len() + self.unlisted.len()
    }
    fn missing(&self, puzzle: &Puzzle) -> Vec<usize> {
        (0..puzzle.needed.len())
            .filter(|&index| !self.has(index))
            .collect()
    }
}

/// What came of tapping Enter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    Empty,
    Short,
    NoMiddle,
    Unknown,
    Again,
    /// A word to find, by its place in the puzzle's list.
    Found(usize),
    Other(String),
    Unlisted,
}

pub struct Game {
    pub way: Way,
    pub puzzle: usize,
    /// The letters as they lie, which Shuffle changes.
    pub order: String,
    /// The letters taken for the word, as places in `order`.
    pub typed: Vec<usize>,
    /// The word in hand has been answered and refused. It stays to be read,
    /// and the next letter starts another.
    pub entered: bool,
    /// It was refused because it is no word here, and not for being found
    /// already.
    pub struck: bool,
    /// Whether the page gives the first letter of each word still to find.
    pub hints: bool,
    pub progress: Vec<Progress>,
    /// Where the shuffles have got to. It is not saved: it only has to differ
    /// from one shuffle to the next.
    chance: u32,
}

impl Game {
    pub fn new(puzzles: &[Puzzle]) -> Self {
        Self {
            way: puzzles[0].way,
            puzzle: 0,
            order: puzzles[0].letters.to_owned(),
            typed: Vec::new(),
            entered: false,
            struck: false,
            hints: false,
            progress: vec![Progress::default(); puzzles.len()],
            chance: 0x9e37_79b9,
        }
    }

    pub fn progress(&self) -> &Progress {
        &self.progress[self.puzzle]
    }

    pub fn finished(&self, puzzles: &[Puzzle]) -> bool {
        self.progress().finished(&puzzles[self.puzzle])
    }

    /// The word in hand.
    pub fn word(&self) -> String {
        self.typed
            .iter()
            .filter_map(|&place| self.order.chars().nth(place))
            .collect()
    }

    /// Whether the letter at this place can go into the word.
    pub fn free(&self, place: usize) -> bool {
        place < LETTERS
            && self.typed.len() < self.way.longest()
            && (self.way == Way::Middle || !self.typed.contains(&place))
    }

    /// The word in hand is one to go on with again.
    fn resume(&mut self) {
        self.entered = false;
        self.struck = false;
    }

    /// Empties the hand.
    fn put_down(&mut self) {
        self.typed.clear();
        self.resume();
    }

    /// Takes back the last letter, of a refused word as well: it is often the
    /// only one that is wrong.
    pub fn erase(&mut self) {
        self.typed.pop();
        self.resume();
    }

    /// Adds the letter at this place in the row to the end of the word, or
    /// begins a new one where the last has been answered.
    pub fn take(&mut self, place: usize) {
        if self.entered {
            self.put_down();
        }
        if self.free(place) {
            self.typed.push(place);
        }
    }

    /// Takes the letter at this place in the word out of it.
    pub fn put_back(&mut self, position: usize) {
        if position < self.typed.len() {
            self.resume();
            self.typed.remove(position);
        }
    }

    pub fn enter(&mut self, puzzles: &[Puzzle]) -> Outcome {
        let word = self.word();
        if word.is_empty() {
            return Outcome::Empty;
        }
        let progress = &mut self.progress[self.puzzle];
        let outcome = match puzzles[self.puzzle].judge(&word) {
            // Not a word yet, so the next letter goes on with it.
            Verdict::Short => return Outcome::Short,
            Verdict::NoMiddle => Outcome::NoMiddle,
            Verdict::Unknown => Outcome::Unknown,
            Verdict::Needed(index) if progress.has(index) => Outcome::Again,
            Verdict::Needed(index) => {
                progress.found.push(index);
                Outcome::Found(index)
            }
            Verdict::Other(index) if progress.others.contains(&index) => Outcome::Again,
            Verdict::Other(index) => {
                progress.others.push(index);
                Outcome::Other(word)
            }
            Verdict::Unlisted(sum) if progress.unlisted.contains(&sum) => Outcome::Again,
            Verdict::Unlisted(sum) => {
                progress.unlisted.push(sum);
                Outcome::Unlisted
            }
        };
        self.struck = matches!(outcome, Outcome::NoMiddle | Outcome::Unknown);
        self.entered = self.struck || outcome == Outcome::Again;
        if !self.entered {
            self.typed.clear();
        }
        outcome
    }

    /// A number below `bound`, from a small generator that needs no clock.
    fn below(&mut self, bound: usize) -> usize {
        self.chance ^= self.chance << 13;
        self.chance ^= self.chance >> 17;
        self.chance ^= self.chance << 5;
        let bound = u32::try_from(bound).unwrap_or(1).max(1);
        usize::try_from(self.chance % bound).unwrap_or(0)
    }

    /// Lays the letters in a new order. Those already in the word stay in it,
    /// and the middle one stays where it is if every word uses it.
    pub fn shuffle(&mut self, puzzles: &[Puzzle]) {
        let puzzle = &puzzles[self.puzzle];
        let letters: Vec<char> = self.order.chars().collect();
        let moving: Vec<usize> = (0..letters.len())
            .filter(|&place| self.way == Way::Once || place != MIDDLE)
            .collect();
        // Nearly every order passes at once. The bound only makes sure that
        // the tap always ends.
        for _ in 0..200 {
            let mut places: Vec<usize> = (0..letters.len()).collect();
            for last in (1..moving.len()).rev() {
                let other = self.below(last + 1);
                places.swap(moving[last], moving[other]);
            }
            let order: String = places.iter().map(|&place| letters[place]).collect();
            if order == self.order || puzzle.spells(&order) {
                continue;
            }
            self.typed = self
                .typed
                .iter()
                .filter_map(|taken| places.iter().position(|place| place == taken))
                .collect();
            self.order = order;
            return;
        }
    }

    /// Fills in the first word still missing, and says which it was.
    pub fn show_word(&mut self, puzzles: &[Puzzle]) -> Option<usize> {
        let puzzle = &puzzles[self.puzzle];
        let progress = &mut self.progress[self.puzzle];
        let index = *progress.missing(puzzle).first()?;
        progress.shown.push(index);
        self.put_down();
        Some(index)
    }

    pub fn show_all(&mut self, puzzles: &[Puzzle]) {
        let progress = &mut self.progress[self.puzzle];
        let missing = progress.missing(&puzzles[self.puzzle]);
        progress.shown.extend(missing);
        self.put_down();
    }

    /// Forgets everything found in this puzzle.
    pub fn clear(&mut self) {
        self.progress[self.puzzle] = Progress::default();
        self.put_down();
    }

    pub fn open(&mut self, puzzle: usize, puzzles: &[Puzzle]) {
        if puzzle < puzzles.len() && puzzle != self.puzzle {
            self.puzzle = puzzle;
            puzzles[puzzle].letters.clone_into(&mut self.order);
            self.put_down();
        }
    }

    /// The puzzle a new game opens: the next one not started, then the next
    /// one not finished, then simply the next one.
    pub fn next(&self, puzzles: &[Puzzle]) -> usize {
        let after = |step: usize| (self.puzzle + step) % puzzles.len();
        (1..puzzles.len())
            .map(after)
            .find(|&index| !self.progress[index].started())
            .or_else(|| {
                (1..puzzles.len())
                    .map(after)
                    .find(|&index| !self.progress[index].finished(&puzzles[index]))
            })
            .unwrap_or_else(|| after(1))
    }
}
