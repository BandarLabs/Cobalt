//! Matches the sentences of two editions of a chapter.
//!
//! Three published ideas, in our own code. The pairs that come out are the
//! cheapest way through both chapters from start to end, where a pair costs
//! more the more its two sides differ in length for sentences of their size
//! (W. A. Gale and K. W. Church, "A Program for Aligning Sentences in
//! Bilingual Corpora", Computational Linguistics 19, 1993). Words that are
//! spelled alike in both languages, names above all, make a pair cheaper
//! (M. Simard, G. F. Foster and P. Isabelle, "Using Cognates to Align
//! Sentences in Bilingual Corpora", 1992). Two further passes also use the
//! words that turned up opposite each other in the pass before (D. Varga and
//! others, "Parallel corpora for medium density languages", 2005).

use crate::sentences::{sentences, words};
use std::collections::{BTreeMap, HashMap, HashSet};

/// How many sentences each side gives to a pair, and how likely that is. The
/// shapes up to two and two have Gale and Church's figures. The larger ones
/// are ours, because translators of novels join short sentences freely.
const SHAPES: [(usize, usize, f64); 12] = [
    (1, 1, 0.89),
    (1, 0, 0.004_95),
    (0, 1, 0.004_95),
    (2, 1, 0.044_5),
    (1, 2, 0.044_5),
    (2, 2, 0.011),
    (3, 1, 0.006),
    (1, 3, 0.006),
    (3, 2, 0.002),
    (2, 3, 0.002),
    (4, 1, 0.001),
    (1, 4, 0.001),
];

/// How much lengths vary, squared, for each character: Gale and Church's.
const VARIANCE: f64 = 6.8;
/// Costs are a hundred times the natural logarithm of a probability.
const COST: f64 = 100.0;
/// The most that a difference in length can cost, so that one long passage
/// a translator left out does not pull its neighbours out of place.
const MOST: f64 = 900.0;
/// For running across the end of a paragraph on one side only.
const CROSSING: f64 = 60.0;
/// For ending where only one side's paragraph ends.
const ONE_ENDS: f64 = 45.0;
/// For ending where both sides' paragraphs end.
const BOTH_END: f64 = -90.0;
/// What a pair of words from the pass before is worth.
const KNOWN: f64 = 55.0;
/// A length difference, in standard deviations, past which a pair is counted
/// as unsure.
const UNSURE: f64 = 3.5;

/// One edition of a chapter, cut into sentences.
#[derive(Debug, Default)]
pub struct Side {
    pub text: Vec<String>,
    /// Whether each sentence closes its paragraph.
    pub ends: Vec<bool>,
    length: Vec<f64>,
    words: Vec<Vec<String>>,
    keys: Vec<HashSet<String>>,
}

fn count(value: usize) -> f64 {
    f64::from(u32::try_from(value).unwrap_or(u32::MAX))
}

/// What the spellings of one word have in common in two languages: its first
/// four letters, or all of a number.
fn key(word: &str) -> Option<String> {
    if word.starts_with(|first: char| first.is_ascii_digit()) {
        return Some(word.to_owned());
    }
    (word.chars().count() >= 4).then(|| word.chars().take(4).collect())
}

impl Side {
    #[must_use]
    pub fn new(paragraphs: &[String]) -> Self {
        let mut side = Self::default();
        for paragraph in paragraphs {
            let cut = sentences(paragraph);
            for (place, sentence) in cut.iter().enumerate() {
                let words = words(sentence);
                side.length.push(count(sentence.chars().count()));
                side.keys
                    .push(words.iter().filter_map(|word| key(word)).collect());
                side.words.push(words);
                side.ends.push(place + 1 == cut.len());
                side.text.push((*sentence).to_owned());
            }
        }
        side
    }

    #[must_use]
    pub fn characters(&self) -> f64 {
        self.length.iter().sum()
    }
}

/// A pair: the sentences from `left.0` to `left.1` opposite those from
/// `right.0` to `right.1`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Pair {
    pub left: (usize, usize),
    pub right: (usize, usize),
}

/// What is known about the two books together.
struct Knowledge {
    /// How many characters the second language needs for one of the first.
    ratio: f64,
    /// What sharing each spelling is worth: a rare one says more.
    rarity: HashMap<String, f64>,
    /// Which words of the second language go with a word of the first, and
    /// how firmly.
    lexicon: HashMap<String, HashMap<String, f64>>,
}

/// Matches every chapter, and says how many characters the second language
/// takes for one of the first.
#[must_use]
pub fn match_chapters(chapters: &[(Side, Side)]) -> (Vec<Vec<Pair>>, f64) {
    let first: f64 = chapters.iter().map(|(side, _)| side.characters()).sum();
    let second: f64 = chapters.iter().map(|(_, side)| side.characters()).sum();
    let mut knowledge = Knowledge {
        ratio: if first > 0.0 && second > 0.0 {
            second / first
        } else {
            1.0
        },
        rarity: rarity(chapters),
        lexicon: HashMap::new(),
    };
    let pass = |knowledge: &Knowledge| -> Vec<Vec<Pair>> {
        chapters
            .iter()
            .map(|(first, second)| align(first, second, knowledge))
            .collect()
    };
    let mut matched = pass(&knowledge);
    for _ in 0..2 {
        knowledge.lexicon = lexicon(chapters, &matched);
        matched = pass(&knowledge);
    }
    (matched, knowledge.ratio)
}

fn rarity(chapters: &[(Side, Side)]) -> HashMap<String, f64> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut all = 0;
    for side in chapters.iter().flat_map(|(first, second)| [first, second]) {
        for keys in &side.keys {
            all += 1;
            for key in keys {
                *seen.entry(key).or_default() += 1;
            }
        }
    }
    seen.into_iter()
        .filter(|(_, times)| all > times * 20)
        .map(|(key, times)| {
            let worth = (12.0 * (count(all) / count(times)).ln()).min(90.0);
            (key.to_owned(), worth)
        })
        .collect()
}

/// Words that keep turning up opposite each other where one sentence was
/// matched to one.
fn lexicon(
    chapters: &[(Side, Side)],
    matched: &[Vec<Pair>],
) -> HashMap<String, HashMap<String, f64>> {
    let mut left: HashMap<&str, usize> = HashMap::new();
    let mut right: HashMap<&str, usize> = HashMap::new();
    let mut both: HashMap<&str, HashMap<&str, usize>> = HashMap::new();
    for ((first, second), pairs) in chapters.iter().zip(matched) {
        for pair in pairs {
            if pair.left.1 - pair.left.0 != 1 || pair.right.1 - pair.right.0 != 1 {
                continue;
            }
            let here: HashSet<&str> = first.words[pair.left.0]
                .iter()
                .map(String::as_str)
                .collect();
            let there: HashSet<&str> = second.words[pair.right.0]
                .iter()
                .map(String::as_str)
                .collect();
            for &word in &there {
                *right.entry(word).or_default() += 1;
            }
            for word in here {
                *left.entry(word).or_default() += 1;
                let with = both.entry(word).or_default();
                for &other in &there {
                    *with.entry(other).or_default() += 1;
                }
            }
        }
    }
    let mut out = HashMap::new();
    for (word, with) in both {
        let times = left[word];
        if times < 3 {
            continue;
        }
        let good: HashMap<String, f64> = with
            .into_iter()
            .filter(|(_, together)| *together >= 3)
            .map(|(other, together)| {
                let strength = 2.0 * count(together) / count(times + right[other]);
                (other.to_owned(), strength)
            })
            .filter(|(_, strength)| *strength >= 0.35)
            .collect();
        if !good.is_empty() {
            out.insert(word.to_owned(), good);
        }
    }
    out
}

/// The complementary error function, which gives the chance of a difference
/// at least this large. A series near zero and a continued fraction past two.
fn erfc(x: f64) -> f64 {
    let square = x * x;
    if x < 2.0 {
        let mut term = x;
        let mut sum = x;
        let mut n = 0.0;
        while term.abs() > 1e-12 && n < 100.0 {
            n += 1.0;
            term *= -square / n;
            sum += term / (2.0 * n + 1.0);
        }
        return 1.0 - sum * std::f64::consts::FRAC_2_SQRT_PI;
    }
    let mut tail = x;
    for step in (1..=40).rev() {
        tail = x + f64::from(step) / 2.0 / tail;
    }
    (-square).exp() / tail * std::f64::consts::FRAC_2_SQRT_PI / 2.0
}

/// How far apart two lengths are, in standard deviations.
fn difference(first: f64, second: f64, ratio: f64) -> f64 {
    let mean = f64::midpoint(first, second / ratio).max(1.0);
    (second - first * ratio) / (mean * VARIANCE).sqrt()
}

fn length_cost(first: f64, second: f64, ratio: f64) -> f64 {
    let delta = difference(first, second, ratio).abs();
    let chance = erfc(delta / std::f64::consts::SQRT_2).max(1e-12);
    (-COST * chance.ln()).min(MOST)
}

/// What a sentence of each side has in common, as a saving.
fn shared(first: &Side, second: &Side, i: usize, j: usize, knowledge: &Knowledge) -> f64 {
    let there = &second.keys[j];
    let alike: f64 = first.keys[i]
        .iter()
        .filter(|key| there.contains(*key))
        .filter_map(|key| knowledge.rarity.get(key))
        .sum();
    if knowledge.lexicon.is_empty() {
        return alike;
    }
    let here: HashSet<&str> = first.words[i].iter().map(String::as_str).collect();
    let known: f64 = here
        .into_iter()
        .filter_map(|word| knowledge.lexicon.get(word))
        .map(|choices| {
            second.words[j]
                .iter()
                .filter_map(|word| choices.get(word))
                .fold(0.0, |best: f64, strength| best.max(*strength))
        })
        .sum();
    alike + KNOWN * known
}

/// Which cells of the table are kept: the ones near the line from one corner
/// to the other, which is where the answer can be. A whole table for a book
/// that is one long chapter would be millions of cells.
struct Band {
    rows: usize,
    columns: usize,
    half: usize,
}

impl Band {
    fn first(&self, row: usize) -> usize {
        (row * self.columns / self.rows.max(1)).saturating_sub(self.half)
    }

    fn width(&self) -> usize {
        2 * self.half + 1
    }

    fn cell(&self, row: usize, column: usize) -> Option<usize> {
        let along = column.checked_sub(self.first(row))?;
        (column <= self.columns && along < self.width()).then_some(row * self.width() + along)
    }

    fn table<T: Copy>(&self, fill: T) -> Vec<T> {
        vec![fill; (self.rows + 1) * self.width()]
    }
}

fn running(values: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut total = 0.0;
    let mut out = vec![0.0];
    for value in values {
        total += value;
        out.push(total);
    }
    out
}

/// The cheapest list of pairs that covers both sides from start to end.
fn align(first: &Side, second: &Side, knowledge: &Knowledge) -> Vec<Pair> {
    let (n, m) = (first.text.len(), second.text.len());
    if n == 0 || m == 0 {
        // A chapter that one edition does not have, a sentence to a pair.
        return (0..n.max(m))
            .map(|at| Pair {
                left: (at.min(n), (at + 1).min(n)),
                right: (at.min(m), (at + 1).min(m)),
            })
            .collect();
    }
    // Wide enough for a chapter whose halves are translated at different
    // lengths. The line from corner to corner takes care of the rest.
    let band = Band {
        rows: n,
        columns: m,
        half: (n.abs_diff(m) + ((n + m) / 16).max(30)).min(m),
    };
    let mut best = band.table(f64::INFINITY);
    let mut from = band.table(u8::MAX);
    let mut saving = band.table(f64::NAN);
    let (left, right) = (
        running(first.length.iter().copied()),
        running(second.length.iter().copied()),
    );
    let mark = |end: &bool| if *end { 1.0 } else { 0.0 };
    let left_ends = running(first.ends.iter().map(mark));
    let right_ends = running(second.ends.iter().map(mark));
    best[0] = 0.0;
    for i in 0..=n {
        for j in band.first(i)..=m {
            let Some(here) = band.cell(i, j) else {
                break;
            };
            let so_far = best[here];
            if so_far.is_infinite() {
                continue;
            }
            for (number, &(a, b, chance)) in SHAPES.iter().enumerate() {
                let (x, y) = (i + a, j + b);
                if x > n || y > m {
                    continue;
                }
                let Some(there) = band.cell(x, y) else {
                    continue;
                };
                let mut cost = so_far - COST * chance.ln()
                    + length_cost(left[x] - left[i], right[y] - right[j], knowledge.ratio);
                if a > 0 && b > 0 {
                    let mut alike = 0.0;
                    for p in i..x {
                        for q in j..y {
                            alike += band.cell(p, q).map_or(0.0, |cell| {
                                if saving[cell].is_nan() {
                                    saving[cell] = shared(first, second, p, q, knowledge);
                                }
                                saving[cell]
                            });
                        }
                    }
                    // Long passages share small words by chance, so what they
                    // share counts for less the more sentences there are.
                    cost -= alike / count(a.max(b)).sqrt();
                    cost += CROSSING * (left_ends[x - 1] - left_ends[i]);
                    cost += CROSSING * (right_ends[y - 1] - right_ends[j]);
                    cost += match (first.ends[x - 1], second.ends[y - 1]) {
                        (true, true) => BOTH_END,
                        (false, false) => 0.0,
                        _ => ONE_ENDS,
                    };
                }
                if cost < best[there] {
                    best[there] = cost;
                    from[there] = u8::try_from(number).unwrap_or(u8::MAX);
                }
            }
        }
    }
    walk_back((n, m), |i, j| {
        let shape = usize::from(from[band.cell(i, j)?]);
        SHAPES.get(shape).map(|&(left, right, _)| (left, right))
    })
}

/// Walks back along the cheapest way through a table, given how many of each
/// side the last step to every cell took.
fn walk_back(
    end: (usize, usize),
    step: impl Fn(usize, usize) -> Option<(usize, usize)>,
) -> Vec<Pair> {
    let mut pairs = Vec::new();
    let mut at = end;
    while at != (0, 0) {
        // There is always a way through, since each side can be gone along by
        // itself. Should that ever not hold, what is left is one pair rather
        // than nothing.
        let taken = step(at.0, at.1);
        debug_assert!(taken.is_some(), "no way through at {at:?}");
        let (left, right) = taken.unwrap_or(at);
        let from = (at.0 - left, at.1 - right);
        pairs.push(Pair {
            left: (from.0, at.0),
            right: (from.1, at.1),
        });
        at = from;
    }
    pairs.reverse();
    pairs
}

/// Whether a pair's two sides are so different in length that one of them
/// may be the wrong one, or whether it has one side only.
#[must_use]
pub fn is_unsure(first: &Side, second: &Side, pair: &Pair, ratio: f64) -> bool {
    if pair.left.0 == pair.left.1 || pair.right.0 == pair.right.1 {
        return true;
    }
    let left: f64 = first.length[pair.left.0..pair.left.1].iter().sum();
    let right: f64 = second.length[pair.right.0..pair.right.1].iter().sum();
    difference(left, right, ratio).abs() > UNSURE
}

/// What a chapter is known by when it is compared with the chapters of the
/// other edition: its length and its names.
#[derive(Debug, Default)]
pub struct Outline {
    pub characters: f64,
    /// How often each spelling turns up.
    pub keys: BTreeMap<String, usize>,
}

impl Outline {
    #[must_use]
    pub fn new(paragraphs: &[String]) -> Self {
        let mut outline = Self::default();
        for paragraph in paragraphs {
            outline.characters += count(paragraph.chars().count());
            for word in words(paragraph) {
                if let Some(key) = key(&word) {
                    *outline.keys.entry(key).or_default() += 1;
                }
            }
        }
        outline
    }
}

/// How much of what marks out each chapter in `of` turns up in each
/// chapter in `within`, from nothing to all of it.
///
/// A spelling marks a chapter out when both editions have it and neither has
/// it in more than half of its chapters. One that is everywhere says nothing
/// about which chapter this is.
fn likeness(of: &[Outline], within: &[Outline]) -> Vec<Vec<f64>> {
    fn spread(side: &[Outline]) -> HashMap<&str, usize> {
        let mut seen = HashMap::new();
        for key in side.iter().flat_map(|part| part.keys.keys()) {
            *seen.entry(key.as_str()).or_default() += 1;
        }
        seen
    }
    let (here, there) = (spread(of), spread(within));
    let rare = |seen: &HashMap<&str, usize>, key: &str, all: usize| {
        seen.get(key)
            .filter(|times| **times * 2 <= all)
            .map_or(0.0, |times| (count(all + 1) / count(*times)).ln())
    };
    of.iter()
        .map(|outline| {
            let telling: Vec<(&String, f64)> = outline
                .keys
                .iter()
                .map(|(key, times)| {
                    let worth = rare(&here, key, of.len()).min(rare(&there, key, within.len()));
                    (key, worth * count(*times).sqrt())
                })
                .filter(|(_, worth)| *worth > 0.0)
                .collect();
            let all: f64 = telling.iter().map(|(_, worth)| worth).sum();
            within
                .iter()
                .map(|other| {
                    let shared: f64 = telling
                        .iter()
                        .filter(|(key, _)| other.keys.contains_key(*key))
                        .map(|(_, worth)| worth)
                        .sum();
                    if all > 0.0 {
                        shared / all
                    } else {
                        0.0
                    }
                })
                .collect()
        })
        .collect()
}

/// How many chapters of each side go together, and what that costs. Editions
/// differ in where they divide a book, but seldom, so anything but one to one
/// has to earn its place.
const TOGETHER: [(usize, usize, f64); 5] = [
    (1, 1, 0.0),
    (1, 0, 160.0),
    (0, 1, 160.0),
    (2, 1, 115.0),
    (1, 2, 115.0),
];
/// What two chapters with every name in common earn.
const ALIKE: f64 = 150.0;

/// Which chapters of one edition go with which of the other, in order. A
/// chapter with nothing opposite it, such as a translator's introduction, has
/// an empty range on the other side.
#[must_use]
pub fn match_outlines(first: &[Outline], second: &[Outline]) -> Vec<Pair> {
    let (n, m) = (first.len(), second.len());
    let long = |side: &[Outline]| {
        let letters: f64 = side.iter().map(|part| part.characters).sum();
        letters.max(1.0)
    };
    let ratio = long(second) / long(first);
    let forward = likeness(first, second);
    let backward = likeness(second, first);
    let mut best = vec![vec![f64::INFINITY; m + 1]; n + 1];
    let mut from = vec![vec![0_usize; m + 1]; n + 1];
    best[0][0] = 0.0;
    for i in 0..=n {
        for j in 0..=m {
            if best[i][j].is_infinite() {
                continue;
            }
            for (number, &(one, two, start)) in TOGETHER.iter().enumerate() {
                let (x, y) = (i + one, j + two);
                if x > n || y > m {
                    continue;
                }
                let mut cost = best[i][j] + start;
                if one > 0 && two > 0 {
                    let apart = long(&second[j..y]) / (long(&first[i..x]) * ratio);
                    // Where two go with one, each of the two has to belong
                    // to it, or a preface would hide behind the first chapter.
                    let alike = if two > 1 {
                        backward[j][i].min(backward[j + 1][i])
                    } else {
                        (i..x).map(|i| forward[i][j]).fold(1.0, f64::min)
                    };
                    cost += COST * apart.ln().abs() - ALIKE * alike;
                }
                if cost < best[x][y] {
                    best[x][y] = cost;
                    from[x][y] = number;
                }
            }
        }
    }
    walk_back((n, m), |i, j| {
        let (left, right, _) = TOGETHER[from[i][j]];
        Some((left, right))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn side(paragraphs: &[&str]) -> Side {
        let owned: Vec<String> = paragraphs.iter().map(|text| (*text).to_owned()).collect();
        Side::new(&owned)
    }

    #[test]
    fn the_error_function_agrees_with_its_printed_values() {
        for (x, expected) in [
            (0.0, 1.0),
            (0.5, 0.479_500_122),
            (1.0, 0.157_299_207),
            (2.0, 0.004_677_735),
            (3.0, 0.000_022_090_5),
        ] {
            assert!((erfc(x) - expected).abs() < 1e-8, "{x}: {}", erfc(x));
        }
    }

    #[test]
    fn two_sentences_a_translator_joined_become_one_pair() {
        let first = side(&[
            "Phileas Fogg quitta sa maison à onze heures et demie.",
            "Il neigeait. Personne ne parlait de cette affaire dans les rues de Londres ce soir.",
            "Passepartout attendait devant la porte du numéro 7.",
        ]);
        let second = side(&[
            "Phileas Fogg left his house at half past eleven.",
            "It was snowing, and nobody was speaking of the affair in the streets of London \
             that evening.",
            "Passepartout was waiting in front of the door of number 7.",
        ]);
        let chapters = [(first, second)];
        let (matched, ratio) = match_chapters(&chapters);
        assert_eq!(
            matched[0],
            [
                Pair {
                    left: (0, 1),
                    right: (0, 1)
                },
                Pair {
                    left: (1, 3),
                    right: (1, 2)
                },
                Pair {
                    left: (3, 4),
                    right: (2, 3)
                },
            ]
        );
        let (first, second) = &chapters[0];
        assert!(!is_unsure(first, second, &matched[0][0], ratio));
    }

    #[test]
    fn a_passage_only_one_edition_has_is_kept_and_every_sentence_is_used_once() {
        let same = "The same words stand in both of them here, near number";
        let first: Vec<String> = (0..12).map(|n| format!("{same} {n}.")).collect();
        let mut second = first.clone();
        second.insert(
            6,
            "An afterthought of the translator’s about another matter altogether.".to_owned(),
        );
        let (matched, _) = match_chapters(&[(Side::new(&first), Side::new(&second))]);
        let (mut left, mut right) = (0, 0);
        for pair in &matched[0] {
            assert_eq!((pair.left.0, pair.right.0), (left, right));
            (left, right) = (pair.left.1, pair.right.1);
        }
        assert_eq!((left, right), (12, 13));
    }

    #[test]
    fn a_side_with_nothing_in_it_leaves_the_other_whole() {
        let (matched, ratio) = match_chapters(&[(side(&["One. Two."]), side(&[]))]);
        let covered: usize = matched[0]
            .iter()
            .map(|pair| pair.left.1 - pair.left.0)
            .sum();
        assert_eq!(covered, 2);
        assert!(ratio.is_finite());
    }

    #[test]
    fn an_introduction_does_not_push_every_chapter_along_by_one() {
        let chapter = |names: &str, times: usize| {
            Outline::new(&[format!("{names} walked and talked. ").repeat(times)])
        };
        let first = [
            chapter("Fogg", 20),
            chapter("Passepartout", 32),
            chapter("Aouda", 25),
        ];
        let second = [
            chapter("Translator", 30),
            chapter("Fogg", 21),
            chapter("Passepartout", 30),
            chapter("Aouda", 26),
        ];
        let pairs = match_outlines(&first, &second);
        assert_eq!(
            pairs[0],
            Pair {
                left: (0, 0),
                right: (0, 1)
            }
        );
        assert_eq!(pairs.len(), 4);
        assert_eq!(
            pairs[3],
            Pair {
                left: (2, 3),
                right: (3, 4)
            }
        );
    }
}
