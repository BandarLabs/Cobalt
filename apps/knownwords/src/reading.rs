//! The text that is open: its pages, the marks under its words, and the note
//! at the foot of the page about the word that was tapped.

use crate::texts::{self, Part};
use crate::words::{self, Counts, Knowing, Words};
use crate::Type;
use kobo_gloss::show::Room;
use kobo_gloss::{
    Book, Card, CardPlace, Faces, Kind, Laid, Leaf, Mark, Paragraph, Sense, Setting, Sheet, Way,
};
use kobo_sdk::prelude::*;
use kobo_sdk::{DisplayMetrics, Glyph, TilePicture};
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

/// What the dictionaries of the reader say about a word.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum Meaning {
    #[default]
    Asked,
    /// The name of each dictionary that has the word, and what it says.
    Found(Vec<(String, String)>),
    /// The dictionaries here do not have it.
    Missing,
    /// There is no dictionary on this reader.
    Without,
}

/// The word whose note is on the page.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Chosen {
    pub at: (usize, usize),
    pub key: String,
    /// The word as the dictionaries were asked for it.
    pub asked: String,
    pub meaning: Meaning,
}

pub struct Open {
    pub id: String,
    pub title: String,
    pub language: String,
    text: Cow<'static, str>,
    pub parts: Vec<Part>,
    pub part: usize,
    paragraphs: Vec<Paragraph>,
    pub metrics: DisplayMetrics,
    setting: Setting,
    pub book: Book,
    pub page: usize,
    pub leaf: Leaf,
    pub pictures: Vec<Option<TilePicture>>,
    /// What each word of the page is found by in the lists.
    keys: HashMap<(usize, usize), String>,
    pub chosen: Option<Chosen>,
    /// The words the last tap on the button at the foot marked as known.
    pub undo: Vec<String>,
}

/// What stands around every page of a text. The bar stays: hidden, it would
/// be called back by a tap on the first two lines, whose words could then not
/// be tapped.
pub fn frame(title: &str) -> ScreenBuilder {
    ScreenBuilder::new("reading")
        .top_bar(title)
        .top_bar_glyph("menu", "Options", Glyph::MoreVertical)
        .owns_back(true)
        .reading(true)
}

fn setting(metrics: &DisplayMetrics, size: i32) -> Setting {
    let room = Room::under(frame("").bottom_action("next", "Next page"), metrics);
    let set = |percent: i32| Setting::new(metrics, Way::Spaced, false, percent, room.height);
    // The two choices of size multiply. Below this the words are too small to
    // tap and there are more of them than one screen may have places to tap.
    let least = metrics.tenth_mm(30);
    let wanted = set(size);
    if wanted.size >= least {
        wanted
    } else {
        set(size * least / wanted.size + 1)
    }
}

impl Open {
    pub fn new(
        id: String,
        title: String,
        language: String,
        text: Cow<'static, str>,
        metrics: DisplayMetrics,
    ) -> Self {
        let setting = setting(&metrics, 100);
        Self {
            id,
            title,
            language,
            parts: texts::parts(&text),
            text,
            part: 0,
            paragraphs: Vec::new(),
            metrics,
            setting,
            book: Book::default(),
            page: 0,
            leaf: Leaf::new(setting, &[]),
            pictures: Vec::new(),
            keys: HashMap::new(),
            chosen: None,
            undo: Vec::new(),
        }
    }

    /// Breaks a part of the text into lines and pages, and opens the page
    /// that holds a place in it.
    pub fn set(
        &mut self,
        part: usize,
        place: (usize, usize),
        size: i32,
        metrics: DisplayMetrics,
        faces: &mut Faces,
    ) {
        let part = part.min(self.parts.len() - 1);
        if part != self.part || self.paragraphs.is_empty() {
            self.part = part;
            self.paragraphs = texts::paragraphs(&self.text[self.parts[part].range.clone()]);
        }
        self.metrics = metrics;
        self.setting = setting(&metrics, size);
        self.book = Book::set(&self.paragraphs, &self.setting, faces);
        self.open(self.book.page_of(place));
    }

    pub fn open(&mut self, page: usize) {
        self.page = page;
        self.leaf = Leaf::new(self.setting, self.book.page(page));
        self.pictures = vec![None; self.leaf.sizes().count()];
        self.keys = self
            .leaf
            .words(&self.paragraphs)
            .into_iter()
            .filter_map(|(paragraph, word)| {
                let held = self.paragraphs.get(paragraph)?;
                let key = words::key(held.word(held.words.get(word)?));
                Some(((paragraph, word), key))
            })
            .collect();
        self.chosen = None;
        self.undo.clear();
    }

    pub fn is_last(&self) -> bool {
        self.part + 1 >= self.parts.len() && self.page + 1 >= self.book.pages()
    }

    /// How much of the text is behind the end of this page, in hundredths.
    pub fn read(&self) -> u32 {
        let range = &self.parts[self.part].range;
        let done = range.len() * (self.page + 1) / self.book.pages().max(1);
        let whole = self.text.len().max(1);
        u32::try_from((range.start + done) * 100 / whole)
            .unwrap_or(100)
            .min(100)
    }

    /// The word as it should be listed.
    pub fn form(&self, (paragraph, word): (usize, usize)) -> Option<String> {
        let paragraph = self.paragraphs.get(paragraph)?;
        let word = paragraph.words.get(word)?;
        let opens = paragraph.kind == Kind::Heading || texts::opens_sentence(paragraph, word.start);
        Some(words::form(paragraph.word(word), opens))
    }

    pub fn key(&self, at: (usize, usize)) -> Option<&str> {
        self.keys.get(&at).map(String::as_str)
    }

    /// The first word of the page that is in this list, for a test to tap.
    #[cfg(test)]
    pub fn first(&self, words: &Words, knowing: Option<Knowing>) -> Option<(usize, usize)> {
        self.keys
            .iter()
            .filter(|(_, key)| words.get(key) == knowing)
            .map(|(at, _)| *at)
            .min()
    }

    /// How many different words of each kind are on the page.
    pub fn counts(&self, words: &Words) -> Counts {
        let mut counts = Counts::default();
        for key in self.keys.values().collect::<BTreeSet<_>>() {
            match words.get(key) {
                None => counts.new += 1,
                Some(Knowing::Learning) => counts.learning += 1,
                Some(Knowing::Known) => counts.known += 1,
            }
        }
        counts
    }

    /// The new words of the page as they should be listed, each once.
    pub fn new_words(&self, words: &Words) -> Vec<String> {
        let mut seen = BTreeSet::new();
        self.leaf
            .words(&self.paragraphs)
            .into_iter()
            .filter(|at| {
                self.keys
                    .get(at)
                    .is_some_and(|key| words.get(key).is_none() && seen.insert(key.as_str()))
            })
            .filter_map(|at| self.form(at))
            .collect()
    }

    /// Draws what has changed on the page and says which pictures those are.
    pub fn refresh(&mut self, words: &Words, faces: &mut Type) -> Vec<(usize, Sheet)> {
        let laid = self
            .chosen
            .as_ref()
            .and_then(|chosen| self.lay(chosen, words, faces));
        let chosen = self.chosen.as_ref().map(|chosen| chosen.at);
        let keys = &self.keys;
        let marks = |paragraph: usize, word: usize| {
            if chosen == Some((paragraph, word)) {
                return Mark::Chosen;
            }
            match keys.get(&(paragraph, word)).map(|key| words.get(key)) {
                Some(None) => Mark::Dotted,
                Some(Some(Knowing::Learning)) => Mark::Lined,
                _ => Mark::Plain,
            }
        };
        self.leaf
            .refresh(&self.paragraphs, &mut faces.text, &marks, laid.as_ref())
    }

    /// The note about a word: what it means, which list it is in, and a
    /// button that moves it to the other.
    fn lay(&self, chosen: &Chosen, words: &Words, faces: &mut Type) -> Option<Laid> {
        let place = self.leaf.place(chosen.at.0, chosen.at.1)?;
        let known = words.get(&chosen.key) == Some(Knowing::Known);
        let found: Vec<String> = match &chosen.meaning {
            Meaning::Found(entries) => entries
                .iter()
                .map(|(_, meaning)| printable(meaning, &faces.text))
                .collect(),
            Meaning::Asked => vec!["Looking it up.".to_owned()],
            Meaning::Missing => vec!["The dictionaries here do not have this word.".to_owned()],
            Meaning::Without => vec!["There is no dictionary on this reader.".to_owned()],
        };
        let senses: Vec<Sense<'_>> = found
            .iter()
            .map(|meaning| Sense { kind: "", meaning })
            .collect();
        let card = Card {
            head: words.form(&chosen.key),
            reading: if known { "known" } else { "learning" },
            senses: &senses,
            above: false,
        };
        let button = if known {
            "Learn it again"
        } else {
            "I know this word"
        };
        Some(note(
            &card,
            button,
            place,
            self.setting.width,
            &self.metrics,
            faces,
        ))
    }
}

/// A meaning on one line, without the letters the page has no shapes for,
/// which are mostly those of a pronunciation.
fn printable(meaning: &str, faces: &Faces) -> String {
    let kept: String = meaning
        .chars()
        .filter(|letter| letter.is_whitespace() || faces.holds(*letter))
        .collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// How tall the button in a note is.
const BUTTON: i32 = 90;

fn note(
    card: &Card<'_>,
    button: &str,
    place: CardPlace,
    width: i32,
    metrics: &DisplayMetrics,
    faces: &mut Type,
) -> Laid {
    let mut sheet = Sheet::new(width, place.height);
    let tall = metrics.tenth_mm(BUTTON);
    let rule = metrics.tenth_mm(2).max(2);
    let top = place.height - tall;
    let (words, _, _) = kobo_gloss::card(card, metrics, width, top, &mut faces.card());
    sheet.paste(&words, 0, 0);
    if place.above {
        // The line that parts the note from the text goes under it here.
        sheet.fill(0, 0, width, rule, 255);
        sheet.fill(0, place.height - rule, width, rule, 0);
    }
    let size = metrics.scaled_type_tenth_mm(38).min(tall * 55 / 100);
    let pad = metrics.tenth_mm(50);
    #[allow(clippy::cast_possible_truncation)]
    let across = (faces.text.width(button, size).ceil() as i32 + 2 * pad).min(width);
    let (y, height) = (top + rule, tall - 4 * rule);
    sheet.fill(0, y, across, rule, 0);
    sheet.fill(0, y + height - rule, across, rule, 0);
    sheet.fill(0, y, rule, height, 0);
    sheet.fill(across - rule, y, rule, height, 0);
    let baseline = y + height / 2 + size * 34 / 100;
    #[allow(clippy::cast_precision_loss)]
    let from = pad as f32;
    faces.text.text(&mut sheet, button, from, baseline, size);
    Laid {
        place,
        sheet,
        areas: vec![(0, top), (top, tall)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::{TextScale, CLARA_BW_METRICS};

    fn open(id: usize, faces: &mut Type) -> Open {
        let sample = &texts::SAMPLES[id];
        let mut open = Open::new(
            sample.id.to_owned(),
            sample.title.to_owned(),
            sample.language.to_owned(),
            Cow::Borrowed(sample.text),
            CLARA_BW_METRICS,
        );
        open.set(0, (0, 0), 100, CLARA_BW_METRICS, &mut faces.text);
        open
    }

    #[test]
    fn a_page_begins_with_every_word_new_and_ends_with_every_word_known() {
        let mut faces = Type::new().expect("the faces");
        let open = open(0, &mut faces);
        let mut words = Words::default();
        let before = open.counts(&words);
        assert!(before.new > 60, "{before:?}");
        assert_eq!((before.learning, before.known), (0, 0));
        let new = open.new_words(&words);
        assert_eq!(new.len(), before.new);
        for form in &new {
            words.set(form, Knowing::Known);
        }
        let after = open.counts(&words);
        assert_eq!((after.new, after.known), (0, before.new));
        assert!(open.new_words(&words).is_empty());
    }

    #[test]
    fn a_word_marked_once_loses_its_dots_wherever_it_stands_on_the_page() {
        let mut faces = Type::new().expect("the faces");
        let mut open = open(2, &mut faces);
        let mut words = Words::default();
        let all = open.refresh(&words, &mut faces).len();
        assert!(all > 1);
        assert!(open.refresh(&words, &mut faces).is_empty());
        words.set("und", Knowing::Known);
        assert!(!open.refresh(&words, &mut faces).is_empty());
        assert!(open.refresh(&words, &mut faces).is_empty());
    }

    #[test]
    fn a_word_that_opens_a_sentence_is_listed_without_its_capital() {
        let mut faces = Type::new().expect("the faces");
        let open = open(2, &mut faces);
        let new = open.new_words(&Words::default());
        assert!(new.contains(&"vor".to_owned()), "{new:?}");
        assert!(new.contains(&"Walde".to_owned()));
    }

    #[test]
    fn the_words_of_a_page_are_large_enough_and_few_enough_to_tap() {
        let mut faces = Type::new().expect("the faces");
        for (width, height, pixels_per_inch) in [(1072, 1448, 300), (758, 1024, 212)] {
            for text_scale in [TextScale::Smallest, TextScale::Default, TextScale::Largest] {
                let metrics = DisplayMetrics {
                    width,
                    height,
                    pixels_per_inch,
                    text_scale,
                };
                for size in crate::saved::SIZES {
                    let mut open = open(3, &mut faces);
                    open.set(0, (4, 0), size, metrics, &mut faces.text);
                    assert!(open.setting.size >= metrics.tenth_mm(30));
                    open.refresh(&Words::default(), &mut faces);
                    let links: usize = (0..open.pictures.len())
                        .map(|slot| open.leaf.links(slot).len())
                        .sum();
                    assert!(links < 450, "{links} at {size} {text_scale:?}");
                }
            }
        }
    }

    #[test]
    fn what_has_been_read_grows_to_the_whole() {
        let mut faces = Type::new().expect("the faces");
        let mut open = open(4, &mut faces);
        let first = open.read();
        assert!(first > 0 && first < 30);
        open.open(open.book.pages() - 1);
        assert!(open.is_last());
        assert_eq!(open.read(), 100);
    }

    #[test]
    fn a_meaning_loses_only_the_letters_that_cannot_be_printed() {
        let faces = Type::new().expect("the faces");
        assert_eq!(
            printable("house\n  [ha\u{28a}s]", &faces.text),
            "house [has]"
        );
    }
}
