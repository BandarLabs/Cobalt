//! A book in two languages, as the lines of a file.
//!
//! Each line is a sentence, a tab, and the same sentence in the other
//! language. A blank line starts a new paragraph in both. The marks are few,
//! so a file made by hand or by a spreadsheet reads as well as one made by
//! the aligner:
//!
//! ```text
//! #title      the two titles
//! #author     the author
//! #translator the translator
//! #languages  the two languages
//! #chapter    the two titles of a chapter
//! ¶           in front of a sentence: a paragraph starts there on that side
//! ¦           a line of verse ends
//! _words_     set in italic
//! ```

use std::borrow::Cow;
use std::ops::Range;

/// The largest file taken, the same figure the app's description gives the
/// computer.
pub const MAX_BOOK: usize = 4 * 1024 * 1024;

/// How many pairs a file without chapters is cut into for the list of places
/// to go to, and the fewest worth cutting.
const STRETCH: usize = 100;
const WORTH_CUTTING: usize = 200;

/// A sentence, or a few, opposite what says the same in the other language.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Pair {
    sides: [(u32, u32); 2],
    /// Whether a paragraph starts here in both languages.
    opens: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Chapter {
    pub titles: [String; 2],
    /// Its pairs, counted through the whole book.
    pub pairs: Range<usize>,
}

/// What a file says about itself above its first sentence.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Head {
    pub titles: [String; 2],
    pub author: String,
    pub translator: String,
    pub languages: [String; 2],
}

impl Head {
    /// The title in both languages, or once when they are the same.
    pub fn title(&self) -> String {
        joined(&self.titles, " · ")
    }

    /// Both languages, for a line under a title.
    pub fn languages(&self) -> String {
        joined(&self.languages, " and ")
    }

    /// Who wrote it and who translated it.
    pub fn people(&self) -> String {
        match (self.author.is_empty(), self.translator.is_empty()) {
            (_, true) => self.author.clone(),
            (true, false) => format!("Translated by {}", self.translator),
            (false, false) => format!("{}, translated by {}", self.author, self.translator),
        }
    }

    /// Reads the lines above the first sentence and no further, so a list of
    /// books costs nothing to draw.
    pub fn read(text: &str) -> Self {
        let mut head = Self::default();
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line.trim_end();
            if line.is_empty() {
                continue;
            }
            if line.starts_with("#chapter") || !head.take(line) {
                break;
            }
        }
        head
    }

    /// Takes in a line that is one of ours.
    fn take(&mut self, line: &str) -> bool {
        let mut fields = line.split('\t');
        let name = fields.next().unwrap_or_default();
        let mut next = || fields.next().unwrap_or_default().trim().to_owned();
        match name {
            "#title" => self.titles = [next(), next()],
            "#author" => self.author = next(),
            "#translator" => self.translator = next(),
            "#languages" => self.languages = [next(), next()],
            _ => return false,
        }
        true
    }
}

fn joined(both: &[String; 2], between: &str) -> String {
    let [first, second] = both;
    if second.is_empty() || first == second {
        first.clone()
    } else if first.is_empty() {
        second.clone()
    } else {
        format!("{first}{between}{second}")
    }
}

#[derive(Clone, Debug, Default)]
pub struct Book {
    text: Cow<'static, str>,
    pub head: Head,
    pub chapters: Vec<Chapter>,
    pairs: Vec<Pair>,
}

impl Book {
    /// Reads a whole file.
    ///
    /// Only places in it are kept for each sentence, so a long novel costs
    /// its own size and a little more.
    ///
    /// # Errors
    ///
    /// When there is nothing in it that could be read in two languages.
    pub fn parse(text: impl Into<Cow<'static, str>>) -> Result<Self, String> {
        let text = text.into();
        if text.len() > MAX_BOOK {
            return Err("It is larger than 4 MB, the most the app takes.".to_owned());
        }
        let mut head = Head::default();
        let mut chapters: Vec<Chapter> = Vec::new();
        let mut pairs: Vec<Pair> = Vec::new();
        let mut opens = true;
        // A list of sentences with no blank line in it has no paragraphs, and
        // running its lines together would join what was never joined.
        let mut has_paragraphs = false;
        let mut facing = 0;
        let mut at = 0;
        for raw in text.split_inclusive('\n') {
            let start = at;
            at += raw.len();
            let line = raw.trim_end_matches(['\n', '\r']);
            let bare = line.trim_start_matches('\u{feff}');
            let start = start + line.len() - bare.len();
            if bare.trim().is_empty() {
                has_paragraphs |= !pairs.is_empty();
                opens = true;
                continue;
            }
            if let Some(titles) = bare.strip_prefix("#chapter\t") {
                close(&mut chapters, pairs.len());
                let mut fields = titles.split('\t').map(|title| title.trim().to_owned());
                chapters.push(Chapter {
                    titles: [
                        fields.next().unwrap_or_default(),
                        fields.next().unwrap_or_default(),
                    ],
                    pairs: pairs.len()..pairs.len(),
                });
                opens = true;
                continue;
            }
            if pairs.is_empty() && head.take(bare) {
                continue;
            }
            let (left, rest) = bare.split_once('\t').unwrap_or((bare, ""));
            let right = rest.split('\t').next().unwrap_or_default();
            let place = |from: usize, words: &str| {
                let lead = words.len() - words.trim_start().len();
                let from = start + from + lead;
                (offset(from), offset(from + words.trim().len()))
            };
            let sides = [place(0, left), place(left.len() + 1, right)];
            let empty = |(from, to): (u32, u32)| from == to;
            if empty(sides[0]) && empty(sides[1]) {
                continue;
            }
            facing += usize::from(!empty(sides[0]) && !empty(sides[1]));
            pairs.push(Pair { sides, opens });
            opens = false;
        }
        if pairs.is_empty() {
            return Err("There is no text in it.".to_owned());
        }
        if facing * 2 < pairs.len() {
            return Err(
                "Each line has to hold a sentence, a tab, and the same sentence in the other \
                 language."
                    .to_owned(),
            );
        }
        if !has_paragraphs && chapters.is_empty() {
            for pair in &mut pairs {
                pair.opens = true;
            }
        }
        close(&mut chapters, pairs.len());
        divide(&mut chapters, pairs.len());
        Ok(Self {
            text,
            head,
            chapters,
            pairs,
        })
    }

    /// How many pairs there are, which is the length places are counted in.
    pub fn count(&self) -> usize {
        self.pairs.len()
    }

    /// The words of a pair in one of the languages, with their marks.
    pub fn words(&self, pair: usize, side: usize) -> &str {
        self.pairs
            .get(pair)
            .and_then(|pair| {
                let (from, to) = pair.sides[side.min(1)];
                self.text.get(from as usize..to as usize)
            })
            .unwrap_or_default()
    }

    /// How long the longer side of a pair is.
    pub fn length(&self, pair: usize) -> usize {
        self.pairs.get(pair).map_or(0, |pair| {
            let long = |(from, to): (u32, u32)| (to - from) as usize;
            long(pair.sides[0]).max(long(pair.sides[1]))
        })
    }

    /// Whether a paragraph starts at a pair in both languages.
    pub fn opens(&self, pair: usize) -> bool {
        self.pairs.get(pair).is_none_or(|pair| pair.opens)
    }

    /// Which chapter a pair is in.
    pub fn chapter_at(&self, pair: usize) -> usize {
        self.chapters
            .partition_point(|chapter| chapter.pairs.start <= pair)
            .saturating_sub(1)
    }

    /// How a chapter is named in a list, in both languages.
    pub fn chapter_title(&self, chapter: usize) -> String {
        self.chapters
            .get(chapter)
            .map(|chapter| joined(&chapter.titles, " · "))
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| format!("Chapter {}", chapter + 1))
    }
}

fn offset(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX)
}

/// Ends the last chapter where the next one starts. One with nothing in it
/// is taken out again.
fn close(chapters: &mut Vec<Chapter>, end: usize) {
    if let Some(last) = chapters.last_mut() {
        last.pairs.end = end;
        if last.pairs.is_empty() {
            chapters.pop();
        }
    }
}

/// Makes the chapters cover every pair.
fn divide(chapters: &mut Vec<Chapter>, count: usize) {
    if let Some(first) = chapters.first().map(|first| first.pairs.start) {
        // What stands before the first chapter is a part of its own.
        if first > 0 {
            chapters.insert(
                0,
                Chapter {
                    titles: [String::new(), String::new()],
                    pairs: 0..first,
                },
            );
        }
        return;
    }
    let size = if count > WORTH_CUTTING {
        STRETCH
    } else {
        count
    };
    for start in (0..count).step_by(size.max(1)) {
        let end = (start + size).min(count);
        let title = if count > size {
            format!("{} to {end}", start + 1)
        } else {
            String::new()
        };
        chapters.push(Chapter {
            titles: [title, String::new()],
            pairs: start..end,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_file_reads_with_its_chapters_and_its_paragraphs() {
        let book = Book::parse(
            "#title\tUn\tOne\n#author\tA. Writer\n#translator\tB. Hand\n\
             #languages\tFrench\tEnglish\n\n#chapter\tPremier\tFirst\n\nOui.\tYes.\n\
             Non.\t¶No.\n\nBien.\tWell.\n\n#chapter\tVide\tEmpty\n\n#chapter\tFin\tEnd\n\n\
             Adieu.\tGoodbye.\n",
        )
        .expect("a book");
        assert_eq!(book.head.title(), "Un · One");
        assert_eq!(book.head.people(), "A. Writer, translated by B. Hand");
        assert_eq!(book.head.languages(), "French and English");
        assert_eq!(book.count(), 4);
        assert_eq!(book.words(1, 0), "Non.");
        assert_eq!(book.words(1, 1), "¶No.");
        let opens: Vec<bool> = (0..4).map(|pair| book.opens(pair)).collect();
        assert_eq!(opens, [true, false, true, true]);
        let places: Vec<Range<usize>> = book
            .chapters
            .iter()
            .map(|chapter| chapter.pairs.clone())
            .collect();
        assert_eq!(places, [0..3, 3..4]);
        assert_eq!(book.chapter_title(1), "Fin · End");
        assert_eq!((book.chapter_at(2), book.chapter_at(3)), (0, 1));
    }

    #[test]
    fn a_plain_list_of_sentences_reads_with_a_paragraph_to_a_line() {
        let book =
            Book::parse("\u{feff}Oui.\tYes.\r\nNon.\tNo.\tthird column\r\n").expect("a book");
        assert_eq!((book.words(0, 0), book.words(1, 1)), ("Oui.", "No."));
        assert!(book.opens(0) && book.opens(1));
        assert_eq!(book.chapters.len(), 1);
        assert_eq!(book.chapter_title(0), "Chapter 1");
    }

    #[test]
    fn a_long_list_without_chapters_is_cut_into_places_to_go_to() {
        let mut lines = String::new();
        for number in 0..250 {
            lines.push_str(&format!("un {number}\tone {number}\n"));
        }
        let book = Book::parse(lines).expect("a book");
        assert_eq!(book.chapters.len(), 3);
        assert_eq!(book.chapter_title(2), "201 to 250");
        assert_eq!(book.chapters[2].pairs, 200..250);
    }

    #[test]
    fn sentences_before_the_first_chapter_are_not_lost() {
        let book = Book::parse("A.\tB.\n\n#chapter\tUn\tOne\nC.\tD.\n").expect("a book");
        assert_eq!(book.chapters[0].pairs, 0..1);
        assert_eq!(book.chapters[1].pairs, 1..2);
    }

    #[test]
    fn a_file_that_is_not_in_two_languages_is_refused_with_a_reason() {
        let prose = Book::parse("One line.\nAnother line.\nA\tB\n").expect_err("prose");
        assert!(prose.contains("a tab"));
        assert!(Book::parse("").is_err());
        assert!(Book::parse("#title\tOnly\ta title\n").is_err());
        assert!(Book::parse("x\ty\n".repeat(MAX_BOOK / 4 + 1)).is_err());
    }
}
