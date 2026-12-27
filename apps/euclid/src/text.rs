//! The words of the Elements, as `tools/build.py` writes them.
//!
//! `elements.txt` opens with the definitions, postulates and axioms, one to a
//! line. Each proposition after them is a header and then a line for every
//! step: what kind of step it is, which figure it speaks of, what it names in
//! that figure, and its words. Everything here borrows from the text built
//! into the application, so reading it costs an index and no copies.

use std::collections::BTreeSet;

const ELEMENTS: &str = include_str!("../assets/elements.txt");

/// Where a proposition stands: its book, then its number in that book.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Number {
    pub book: u16,
    pub at: u16,
}

impl Number {
    pub fn parse(text: &str) -> Option<Self> {
        let (book, at) = text.split_once('.')?;
        Some(Self {
            book: book.parse().ok()?,
            at: at.parse().ok()?,
        })
    }

    /// How the application names a proposition in its own words.
    pub fn title(self) -> String {
        format!("Book {}. Proposition {}", roman(self.book), self.at)
    }

    pub fn key(self) -> String {
        format!("{}.{}", self.book, self.at)
    }
}

/// What a step does in the argument.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Part {
    Statement,
    Construction,
    Proof,
    Corollary,
    Definition,
}

#[derive(Clone, Copy, Debug)]
pub struct Step {
    pub part: Part,
    /// The key of the figure, never empty: a corollary carries on with the
    /// figure of the proof before it.
    pub figure: &'static str,
    /// What the step names, for the figure to show, separated by spaces.
    pub marks: &'static str,
    pub words: &'static str,
}

#[derive(Clone, Debug)]
pub struct Proposition {
    pub number: Number,
    /// "Problem" or "Theorem".
    pub kind: &'static str,
    pub steps: Vec<Step>,
}

impl Proposition {
    /// The words set in bold before a step: once where each part of the
    /// argument opens, and before every corollary, as the edition prints them.
    pub fn opening(&self, index: usize) -> Option<String> {
        let step = self.steps.get(index)?;
        let first = self.steps.iter().position(|other| other.part == step.part) == Some(index);
        match step.part {
            Part::Statement => first.then(|| format!("{}.", self.kind)),
            Part::Construction => first.then(|| "Construction.".to_owned()),
            Part::Proof => first.then(|| "Proof.".to_owned()),
            Part::Definition => Some("Definition.".to_owned()),
            Part::Corollary => {
                let same = |step: &&Step| step.part == Part::Corollary;
                if self.steps.iter().filter(same).count() == 1 {
                    Some("Corollary.".to_owned())
                } else {
                    let nth = self.steps[..=index].iter().filter(same).count();
                    Some(format!("Corollary {nth}."))
                }
            }
        }
    }

    /// The statement as it reads in a list, without the letters that point
    /// into the figure.
    pub fn summary(&self) -> String {
        let whole = self
            .steps
            .iter()
            .filter(|step| step.part == Part::Statement)
            .map(|step| Set::new(step.words).text)
            .collect::<Vec<_>>()
            .join(" ");
        without_letters(&whole)
    }

    /// The earlier propositions this one cites.
    pub fn uses(&self) -> BTreeSet<Number> {
        self.steps
            .iter()
            .flat_map(|step| Set::new(step.words).links)
            .filter_map(|link| Number::parse(link.target))
            .filter(|cited| *cited < self.number)
            .collect()
    }
}

/// The whole work: the front matter by key, and the propositions in order.
#[derive(Debug, Default)]
pub struct Elements {
    pub front: Vec<(&'static str, &'static str)>,
    pub propositions: Vec<Proposition>,
}

impl Elements {
    pub fn read() -> Self {
        Self::parse(ELEMENTS)
    }

    fn parse(text: &'static str) -> Self {
        let mut all = Self::default();
        for line in text.lines() {
            if let Some(header) = line.strip_prefix("= ") {
                let mut fields = header.split('\t');
                if let (Some(number), Some(kind)) =
                    (fields.next().and_then(Number::parse), fields.next())
                {
                    all.propositions.push(Proposition {
                        number,
                        kind,
                        steps: Vec::new(),
                    });
                }
                continue;
            }
            let fields = line.split('\t').collect::<Vec<_>>();
            match (fields.as_slice(), all.propositions.last_mut()) {
                (&[key, words], None) => all.front.push((key, words)),
                (&[tag, figure, marks, words], Some(proposition)) => {
                    let part = match tag {
                        "P" => Part::Statement,
                        "S" => Part::Construction,
                        "D" => Part::Proof,
                        "C" => Part::Corollary,
                        "N" => Part::Definition,
                        _ => continue,
                    };
                    let before = proposition.steps.last().map_or("", |step| step.figure);
                    proposition.steps.push(Step {
                        part,
                        figure: if figure.is_empty() { before } else { figure },
                        marks,
                        words,
                    });
                }
                _ => {}
            }
        }
        all
    }

    pub fn find(&self, number: Number) -> Option<usize> {
        self.propositions
            .binary_search_by_key(&number, |proposition| proposition.number)
            .ok()
    }

    /// The later propositions that cite this one.
    pub fn used_by(&self, number: Number) -> Vec<usize> {
        self.propositions
            .iter()
            .enumerate()
            .filter(|(_, other)| other.number > number && other.uses().contains(&number))
            .map(|(index, _)| index)
            .collect()
    }

    /// What a citation says when it is looked up: its name and its words.
    pub fn cited(&self, target: &str) -> Option<(String, Set)> {
        if let Some(number) = Number::parse(target) {
            let proposition = &self.propositions[self.find(number)?];
            let words = proposition
                .steps
                .iter()
                .find(|step| step.part == Part::Statement)?
                .words;
            return Some((number.title(), Set::new(words)));
        }
        let (_, words) = self.front.iter().find(|(key, _)| *key == target)?;
        Some((entry_title(target)?, Set::new(words)))
    }
}

/// The groups the front matter is read in, with the keys each one takes.
pub const FRONT: [(&str, &str); 6] = [
    ("Definitions of Book I", "D1."),
    ("Definitions of Book II", "D2."),
    ("Definitions of Book III", "D3."),
    ("Definitions of Book IV", "D4."),
    ("Postulates", "P"),
    ("Axioms", "A"),
];

/// The edition starts its numbering again for three definitions about
/// parallel lines, which it gives after Proposition 26 of Book I. They follow
/// the others here, under the number the edition gives them.
const BEFORE_PARALLELS: u16 = 34;

/// The number an entry carries where it is printed under its group's heading.
pub fn entry_number(key: &str) -> Option<String> {
    if let Some(definition) = key.strip_prefix('D') {
        let number = Number::parse(definition)?;
        if number.book == 1 && number.at > BEFORE_PARALLELS {
            return Some(format!(
                "Parallel lines, {}.",
                roman(number.at - BEFORE_PARALLELS)
            ));
        }
        return Some(format!("{}.", roman(number.at)));
    }
    let at = key.strip_prefix(['P', 'A'])?.parse().ok()?;
    Some(format!("{}.", roman(at)))
}

fn entry_title(key: &str) -> Option<String> {
    if let Some(definition) = key.strip_prefix('D') {
        let number = Number::parse(definition)?;
        if number.book == 1 && number.at > BEFORE_PARALLELS {
            return Some(format!(
                "Parallel lines. Definition {}",
                roman(number.at - BEFORE_PARALLELS)
            ));
        }
        return Some(format!(
            "Book {}. Definition {}",
            roman(number.book),
            roman(number.at)
        ));
    }
    let kind = if key.starts_with('P') {
        "Postulate"
    } else {
        "Axiom"
    };
    let at = key.strip_prefix(['P', 'A'])?.parse().ok()?;
    Some(format!("{kind} {}", roman(at)))
}

pub fn roman(mut number: u16) -> String {
    const STEPS: [(u16, &str); 9] = [
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for (value, letters) in STEPS {
        while number >= value {
            out.push_str(letters);
            number -= value;
        }
    }
    out
}

/// A citation inside a line of text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Link {
    pub target: &'static str,
    pub start: usize,
    pub end: usize,
}

/// A line of the text with its marks taken out and remembered as ranges.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Set {
    pub text: String,
    pub italics: Vec<(usize, usize)>,
    pub links: Vec<Link>,
}

impl Set {
    /// `_AB_` are letters of the figure and `/.../` are words the edition
    /// prints in italic; both are set the same. `{1.4|[IV.]}` shows `[IV.]`
    /// and opens Proposition 4 of Book I.
    pub fn new(marked: &'static str) -> Self {
        let mut set = Self::default();
        let (mut slanted, mut lettered) = (false, false);
        let mut from = 0;
        let mut link = None;
        let mut rest = marked;
        while let Some(character) = rest.chars().next() {
            rest = &rest[character.len_utf8()..];
            let was = slanted || lettered;
            match character {
                '_' => lettered = !lettered,
                '/' => slanted = !slanted,
                '{' => {
                    if let Some((target, shown)) = rest.split_once('|') {
                        link = Some((target, set.text.len()));
                        rest = shown;
                    }
                }
                '}' => {
                    if let Some((target, start)) = link.take() {
                        set.links.push(Link {
                            target,
                            start,
                            end: set.text.len(),
                        });
                    }
                }
                other => set.text.push(other),
            }
            let is = slanted || lettered;
            if is && !was {
                from = set.text.len();
            } else if was && !is && from < set.text.len() {
                set.italics.push((from, set.text.len()));
            }
        }
        set
    }

    /// The part between two places in the text, with its marks moved to fit.
    pub fn part(&self, start: usize, end: usize) -> Self {
        let cut = |from: usize, to: usize| {
            let (from, to) = (from.max(start), to.min(end));
            (from < to).then(|| (from - start, to - start))
        };
        Self {
            text: self.text[start..end].to_owned(),
            italics: self
                .italics
                .iter()
                .filter_map(|&(from, to)| cut(from, to))
                .collect(),
            links: self
                .links
                .iter()
                .filter_map(|link| {
                    cut(link.start, link.end).map(|(start, end)| Link {
                        target: link.target,
                        start,
                        end,
                    })
                })
                .collect(),
        }
    }

    /// Where the text may be cut to turn a page: after a space, and never
    /// inside a citation, which has to stay whole to be tapped.
    pub fn breaks(&self) -> Vec<usize> {
        let inside = |at: usize| {
            self.links
                .iter()
                .any(|link| at > link.start && at < link.end)
        };
        self.text
            .match_indices(' ')
            .map(|(at, _)| at + 1)
            .filter(|&at| at < self.text.len() && !inside(at))
            .collect()
    }
}

/// Takes out "(AB)" and "(ABC, DEF)", which mean nothing away from the figure.
fn without_letters(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('(') {
        let Some(close) = rest[open..].find(')').map(|at| at + open) else {
            break;
        };
        let inside = &rest[open + 1..close];
        let letters = inside
            .split([' ', ','])
            .all(|word| word == "and" || word.chars().all(|c| c.is_ascii_uppercase()));
        if letters {
            out.push_str(rest[..open].trim_end());
        } else {
            out.push_str(&rest[..=close]);
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_books_hold_every_proposition_once_and_in_order() {
        let all = Elements::read();
        for (book, count) in [(1, 48), (2, 14), (3, 37), (4, 16)] {
            let numbers = all
                .propositions
                .iter()
                .filter(|proposition| proposition.number.book == book)
                .map(|proposition| proposition.number.at)
                .collect::<Vec<_>>();
            assert_eq!(numbers, (1..=count).collect::<Vec<_>>(), "Book {book}");
        }
        assert_eq!(all.propositions.len(), 115);
    }

    #[test]
    fn every_proposition_opens_with_its_statement_and_has_a_proof() {
        for proposition in Elements::read().propositions {
            assert_eq!(proposition.steps[0].part, Part::Statement);
            assert!(
                proposition
                    .steps
                    .iter()
                    .any(|step| matches!(step.part, Part::Proof | Part::Construction)),
                "{} has no argument",
                proposition.number.title()
            );
            assert!(proposition.steps.iter().all(|step| !step.figure.is_empty()));
        }
    }

    #[test]
    fn every_citation_leads_to_something_earlier_that_exists() {
        let all = Elements::read();
        for proposition in &all.propositions {
            for step in &proposition.steps {
                for link in Set::new(step.words).links {
                    assert!(
                        all.cited(link.target).is_some(),
                        "{} cites {}",
                        proposition.number.title(),
                        link.target
                    );
                    // One corollary points ahead, with "compare".
                    if step.part == Part::Corollary {
                        continue;
                    }
                    if let Some(cited) = Number::parse(link.target) {
                        assert!(
                            cited <= proposition.number,
                            "{} cites the later {}",
                            proposition.number.title(),
                            cited.title()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn no_mark_of_the_transcription_is_left_in_the_words() {
        let all = Elements::read();
        let steps = all.propositions.iter().flat_map(|p| p.steps.iter());
        let words = steps
            .map(|step| step.words)
            .chain(all.front.iter().map(|(_, words)| *words));
        for words in words {
            let set = Set::new(words);
            assert!(
                !set.text.contains(['_', '/', '{', '}', '|', '\\', '$']),
                "{}",
                set.text
            );
            assert_eq!(set.text, set.text.trim(), "stray space");
            assert!(!set.text.contains("  "), "{}", set.text);
        }
    }

    #[test]
    fn marks_become_ranges_of_the_plain_text() {
        let set = Set::new("Join _AB_ {P1|(Post. I.)}; /then _AB_ is/ drawn.");
        assert_eq!(set.text, "Join AB (Post. I.); then AB is drawn.");
        assert_eq!(set.italics, [(5, 7), (20, 30)]);
        assert_eq!(set.links.len(), 1);
        assert_eq!(set.links[0].target, "P1");
        assert_eq!(
            &set.text[set.links[0].start..set.links[0].end],
            "(Post. I.)"
        );
    }

    #[test]
    fn a_part_keeps_the_marks_that_fall_inside_it() {
        let set = Set::new("Join _AB_ {P1|(Post. I.)}; /then/ stop.");
        let part = set.part(5, 19);
        assert_eq!(part.text, "AB (Post. I.);");
        assert_eq!(part.italics, [(0, 2)]);
        assert_eq!((part.links[0].start, part.links[0].end), (3, 13));
        assert!(!set.breaks().contains(&15), "a citation was cut in two");
    }

    #[test]
    fn a_statement_in_a_list_leaves_out_the_letters_of_the_figure() {
        assert_eq!(
            without_letters("On a line (AB) to draw a square (see below), or (ABC, DEF) not."),
            "On a line to draw a square (see below), or not."
        );
        for proposition in Elements::read().propositions {
            assert!(!proposition.summary().is_empty());
        }
    }

    #[test]
    fn what_a_proposition_uses_and_what_uses_it_agree() {
        let all = Elements::read();
        let fourth = Number { book: 1, at: 4 };
        let fifth = all.find(Number { book: 1, at: 5 }).unwrap();
        assert!(all.propositions[fifth].uses().contains(&fourth));
        assert!(all.used_by(fourth).contains(&fifth));
    }

    #[test]
    fn numbers_are_written_as_the_edition_writes_them() {
        for (number, letters) in [(1, "I"), (4, "IV"), (9, "IX"), (14, "XIV"), (48, "XLVIII")] {
            assert_eq!(roman(number), letters);
        }
        assert_eq!(entry_number("D1.32").as_deref(), Some("XXXII."));
        assert_eq!(entry_number("D1.35").as_deref(), Some("Parallel lines, I."));
        assert_eq!(entry_number("A12").as_deref(), Some("XII."));
        assert_eq!(entry_title("P3").as_deref(), Some("Postulate III"));
    }

    #[test]
    fn the_front_matter_is_whole() {
        let all = Elements::read();
        let count = |prefix: &str| {
            all.front
                .iter()
                .filter(|(key, _)| key.starts_with(prefix))
                .count()
        };
        let counts = FRONT.map(|(_, prefix)| count(prefix));
        assert_eq!(counts, [37, 6, 14, 4, 3, 12]);
        assert_eq!(counts.iter().sum::<usize>(), all.front.len());
    }

    #[test]
    fn damaged_lines_are_left_out_rather_than_stopping_the_book() {
        let all = Elements::parse("D1.1\tA point.\nnonsense\n= x\tProblem\n= 1.1\tProblem\nZ\t\t\tno\nP\t1.1\t\tyes\nP\tshort");
        assert_eq!(all.front.len(), 1);
        assert_eq!(all.propositions.len(), 1);
        assert_eq!(all.propositions[0].steps.len(), 1);
    }
}
