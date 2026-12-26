//! The story that is open: its page, and the word looked up on it.

use crate::dictionary::{Dictionary, Entry};
use crate::faces::Type;
use crate::saved::Saved;
use crate::screens;
use crate::stories::{Card, Met, STORIES};
use crate::PAGE_PICTURES;
use kobo_gloss::show::{self, Room};
use kobo_gloss::{Book, Laid, Leaf, Mark, Paragraph, Setting, Sheet, Way};
use kobo_sdk::prelude::*;
use kobo_sdk::{DisplayMetrics, TilePicture};

/// A word by its paragraph and its place among the words there.
pub type Spot = (usize, usize);

pub struct Open {
    pub index: usize,
    pub card: Card,
    pub paragraphs: Vec<Paragraph>,
    pub metrics: DisplayMetrics,
    pub setting: Setting,
    pub book: Book,
    pub page: usize,
    pub leaf: Leaf,
    pub pictures: Vec<Option<TilePicture>>,
    /// The word whose entry is on the page.
    pub chosen: Option<Spot>,
    /// Where the page is held while the text is set in another way: a
    /// paragraph and a byte of it.
    place: (usize, usize),
    /// Opened to see a kanji in it, and not to be read from here. The place
    /// kept for the story does not move while it is.
    pub visit: bool,
    /// The word a visit was made for.
    pub shown_for: Option<Spot>,
    /// Whether the pictures the runtime holds are of this page.
    drawn: bool,
}

/// The text set the way the reader has chosen, on this panel.
fn setting(saved: &Saved, metrics: &DisplayMetrics) -> Setting {
    let way = if saved.down { Way::Down } else { Way::Across };
    let room = Room::under(screens::frame(""), metrics);
    Setting::new(metrics, way, saved.ruby, saved.size, room.height)
}

impl Open {
    fn new(
        index: usize,
        place: (usize, usize),
        saved: &Saved,
        metrics: DisplayMetrics,
        faces: Option<&mut Type>,
    ) -> Self {
        let story = &STORIES[index];
        let setting = setting(saved, &metrics);
        let mut open = Self {
            index,
            card: story.card(),
            paragraphs: story.paragraphs(),
            metrics,
            setting,
            book: Book::default(),
            page: 0,
            leaf: Leaf::new(setting, &[]),
            pictures: Vec::new(),
            chosen: None,
            place,
            visit: false,
            shown_for: None,
            drawn: false,
        };
        open.set(saved, metrics, faces);
        open
    }

    /// A story at the place it was left at.
    pub fn at_its_place(
        index: usize,
        saved: &Saved,
        metrics: DisplayMetrics,
        faces: Option<&mut Type>,
    ) -> Self {
        let place = saved
            .place(STORIES[index].id)
            .map_or((0, 0), |place| (place.paragraph, place.byte));
        Self::new(index, place, saved, metrics, faces)
    }

    /// A story at a kanji that is in it, with the word it is in looked up.
    pub fn at_a_kanji(
        met: &Met,
        saved: &Saved,
        metrics: DisplayMetrics,
        faces: Option<&mut Type>,
    ) -> Self {
        let place = (met.paragraph, met.byte);
        let chosen = met.word.map(|word| (met.paragraph, word));
        Self {
            chosen,
            visit: true,
            shown_for: chosen,
            ..Self::new(met.story, place, saved, metrics, faces)
        }
    }

    /// Breaks the story into lines and pages, and opens the page that holds
    /// its place. The place itself does not move, so trying a larger size and
    /// going back loses nothing.
    pub fn set(&mut self, saved: &Saved, metrics: DisplayMetrics, faces: Option<&mut Type>) {
        let Some(faces) = faces else {
            return;
        };
        self.metrics = metrics;
        self.setting = setting(saved, &metrics);
        self.book = Book::set(&self.paragraphs, &self.setting, &mut faces.japanese);
        self.page = self.book.page_of(self.place);
        self.chosen = None;
        self.cover();
    }

    /// Says that the pictures of the page can no longer be counted on. The
    /// runtime keeps a few megabytes of them for each app and lets go of the
    /// oldest, so a page that has had others drawn over it is drawn again.
    pub fn cover(&mut self) {
        self.leaf = Leaf::new(self.setting, self.book.page(self.page));
        self.pictures = vec![None; self.leaf.sizes().count()];
        self.drawn = false;
    }

    pub fn turn(&mut self, forward: bool) -> bool {
        let page = if forward {
            self.page + 1
        } else {
            self.page.wrapping_sub(1)
        };
        if page >= self.book.pages() {
            return false;
        }
        self.page = page;
        self.place = self.book.place(page);
        self.chosen = None;
        self.cover();
        true
    }

    /// Draws what has changed on the page and hands it over.
    pub fn refresh(&mut self, context: &mut Context, dictionary: &Dictionary, faces: &mut Type) {
        let chosen = self.chosen;
        let marks = |paragraph: usize, word: usize| {
            if chosen == Some((paragraph, word)) {
                Mark::Chosen
            } else {
                Mark::Plain
            }
        };
        let mut changed: Vec<(usize, Sheet)> = Vec::new();
        if chosen.is_some() && !self.drawn {
            // An entry goes where its word is not, and where the words are is
            // known once the page has been drawn.
            changed = self
                .leaf
                .refresh(&self.paragraphs, &mut faces.japanese, &marks, None);
        }
        let laid = chosen.and_then(|chosen| self.lay(chosen, dictionary, faces));
        let over = self
            .leaf
            .refresh(&self.paragraphs, &mut faces.japanese, &marks, laid.as_ref());
        changed.retain(|(slot, _)| !over.iter().any(|(again, _)| again == slot));
        changed.extend(over);
        for (slot, sheet) in changed {
            let number = PAGE_PICTURES + u32::try_from(slot).unwrap_or(0);
            let picture = show::put(context, number, sheet);
            if let Some(held) = self.pictures.get_mut(slot) {
                *held = picture;
            }
        }
        self.drawn = true;
    }

    /// The entry of a word, drawn for the place it has on the page.
    fn lay(
        &self,
        (paragraph, word): Spot,
        dictionary: &Dictionary,
        faces: &mut Type,
    ) -> Option<Laid> {
        let place = self.leaf.place(paragraph, word)?;
        let word = self.paragraphs.get(paragraph)?.words.get(word)?;
        let entries: Vec<_> = word
            .entries
            .iter()
            .filter_map(|number| dictionary.entry(*number))
            .collect();
        let width = self.setting.width;
        if word.in_parts {
            let beside: Vec<String> = entries.iter().map(Entry::beside).collect();
            let parts: Vec<(&str, &str, &str)> = entries
                .iter()
                .zip(&beside)
                .map(|(entry, beside)| (entry.head, beside.as_str(), entry.gist()))
                .collect();
            let (sheet, areas) = kobo_gloss::card_of_parts(
                &parts,
                place.above,
                &self.metrics,
                width,
                place.height,
                &mut faces.card(),
            );
            return Some(Laid {
                place,
                sheet,
                areas,
            });
        }
        let entry = entries.first()?;
        let beside = entry.beside();
        let mut draw = |height: i32| {
            let card = kobo_gloss::Card {
                head: entry.head,
                reading: &beside,
                senses: &entry.senses,
                above: place.above,
            };
            kobo_gloss::card(&card, &self.metrics, width, height, &mut faces.card())
        };
        let (mut sheet, _, used) = draw(place.height);
        let most = place.height;
        let place = self.leaf.snug(place, used);
        if place.height != most {
            sheet = draw(place.height).0;
        }
        Some(Laid {
            place,
            sheet,
            areas: vec![(0, place.height)],
        })
    }
}
