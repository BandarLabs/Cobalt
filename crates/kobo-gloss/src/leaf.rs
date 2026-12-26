//! The open page: which pictures it is made of, what each one shows now, and
//! what a tap on it means.
//!
//! A page is several pictures so that a tap changes as little of the panel as
//! it can. Choosing a word redraws the picture the word is in, to mark it,
//! and lays its entry over a picture the word is not in. The rest is neither
//! drawn nor sent again.

use crate::page::Marks;
use crate::{Faces, Line, Mark, Paragraph, Setting, Sheet, Spot, StripShape};
use kobo_ui::{ActionId, PictureLink, MAX_PICTURE_LINKS};

/// Where the entry of a word goes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CardPlace {
    /// The picture it covers.
    pub slot: usize,
    /// How far down that picture it begins, and how tall it is.
    pub y: i32,
    pub height: i32,
    /// Whether the text goes on under it.
    pub above: bool,
}

/// What a tap on the page fell on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Touch {
    Word {
        paragraph: usize,
        word: usize,
    },
    /// One of the areas of the entry, counted from the top.
    Card(usize),
    /// White paper or a full stop.
    Blank,
}

/// An entry laid over the page.
#[derive(Clone, Debug)]
pub struct Laid {
    pub place: CardPlace,
    pub sheet: Sheet,
    /// The parts of it that can be tapped, as a top and a height.
    pub areas: Vec<(i32, i32)>,
}

#[derive(Clone, Debug)]
struct Slot {
    shape: StripShape,
    spots: Vec<Spot>,
    /// The marks the picture was last drawn with, in the order of its words.
    /// None before it is drawn and while an entry covers it.
    marks: Option<Vec<Mark>>,
}

/// One page of a text.
#[derive(Clone, Debug)]
pub struct Leaf {
    setting: Setting,
    lines: Vec<Line>,
    slots: Vec<Slot>,
    laid: Option<(CardPlace, Vec<(i32, i32)>)>,
}

const BLANK: &str = "gloss-blank";

fn word_action(paragraph: usize, word: usize) -> ActionId {
    ActionId::from_name(&format!("word-{paragraph}-{word}"))
}

fn card_action(area: usize) -> ActionId {
    ActionId::from_name(&format!("card-{area}"))
}

fn pixels(value: i32) -> u32 {
    u32::try_from(value).unwrap_or(0)
}

impl Leaf {
    #[must_use]
    pub fn new(setting: Setting, lines: &[Line]) -> Self {
        Self {
            setting,
            lines: lines.to_vec(),
            slots: setting
                .strips()
                .into_iter()
                .map(|shape| Slot {
                    shape,
                    spots: Vec::new(),
                    marks: None,
                })
                .collect(),
            laid: None,
        }
    }

    /// The size of each picture, in the order they stand on the page.
    pub fn sizes(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.slots.iter().map(|slot| {
            (
                pixels(self.setting.width.max(1)),
                pixels(slot.shape.height.max(1)),
            )
        })
    }

    /// The words on the page, a word that runs over a line counted once.
    #[must_use]
    pub fn words(&self, paragraphs: &[Paragraph]) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for line in &self.lines {
            let Some(paragraph) = paragraphs.get(line.paragraph) else {
                continue;
            };
            let first = paragraph
                .words
                .partition_point(|word| word.end <= line.start);
            for (at, word) in paragraph.words.iter().enumerate().skip(first) {
                if word.start >= line.end {
                    break;
                }
                if out.last() != Some(&(line.paragraph, at)) {
                    out.push((line.paragraph, at));
                }
            }
        }
        out
    }

    /// Where the entry of a word goes: at the foot of the page, which is
    /// where notes are printed, or at the head of it for a word at the foot.
    #[must_use]
    pub fn place(&self, paragraph: usize, word: usize) -> Option<CardPlace> {
        let of = |spot: &&Spot| spot.paragraph == paragraph && spot.word == word;
        let last = self.slots.len().checked_sub(1)?;
        if last > 0 {
            // The rows, not the spots, because a picture that is covered now
            // has no spots.
            let slot = self
                .slots
                .iter()
                .rposition(|slot| slot.spots.iter().any(|spot| of(&spot)))?;
            let above = slot == last;
            let slot = if above { 0 } else { last };
            return Some(CardPlace {
                slot,
                y: 0,
                height: self.slots[slot].shape.height,
                above,
            });
        }
        // One picture for the whole page, so the entry covers a part of it.
        let height = self.setting.tallest.min(self.slots[0].shape.height / 2);
        let foot = self.slots[0].shape.height - height;
        let above = self.slots[0]
            .spots
            .iter()
            .filter(of)
            .any(|spot| spot.y + spot.height > foot);
        Some(CardPlace {
            slot: 0,
            y: if above { 0 } else { foot },
            height,
            above,
        })
    }

    /// The place of an entry that needs only `used` pixels. An entry that has
    /// a picture to itself fills it. One laid over a column page takes no more
    /// of the page than it needs, in whole letters, so that none is cut in two
    /// by its edge.
    #[must_use]
    pub fn snug(&self, place: CardPlace, used: i32) -> CardPlace {
        if self.slots.len() > 1 {
            return place;
        }
        let (page, letter) = (self.slots[0].shape.height, self.setting.size.max(1));
        let first = self.setting.inset();
        // Counted from where the first letters of the columns stand. A
        // word that ends above the usual edge ends above this one too.
        let (y, height) = if place.above {
            let tall = first + (used - first + letter - 1) / letter * letter;
            (0, tall.min(place.height))
        } else {
            let y = first + ((page - used).max(place.y) - first) / letter * letter;
            (y, page - y)
        };
        CardPlace { y, height, ..place }
    }

    /// Draws what has changed since the last call, and says which pictures
    /// those are.
    pub fn refresh(
        &mut self,
        paragraphs: &[Paragraph],
        faces: &mut Faces,
        marks: Marks<'_>,
        laid: Option<&Laid>,
    ) -> Vec<(usize, Sheet)> {
        let mut out = Vec::new();
        let whole = self.slots.len() > 1;
        for (at, slot) in self.slots.iter_mut().enumerate() {
            let over = laid.filter(|laid| laid.place.slot == at);
            if let (Some(laid), true) = (over, whole) {
                slot.marks = None;
                out.push((at, laid.sheet.clone()));
                continue;
            }
            let now: Vec<Mark> = slot
                .spots
                .iter()
                .map(|spot| marks(spot.paragraph, spot.word))
                .collect();
            if over.is_none() && slot.marks.as_ref() == Some(&now) {
                continue;
            }
            let strip = self
                .setting
                .draw(paragraphs, &self.lines, slot.shape, faces, marks);
            let mut sheet = strip.sheet;
            slot.marks = Some(
                strip
                    .spots
                    .iter()
                    .map(|spot| marks(spot.paragraph, spot.word))
                    .collect(),
            );
            slot.spots = strip.spots;
            if let Some(laid) = over {
                sheet.paste(&laid.sheet, 0, laid.place.y);
                slot.marks = None;
            }
            out.push((at, sheet));
        }
        self.laid = laid.map(|laid| (laid.place, laid.areas.clone()));
        out
    }

    /// What can be tapped on one picture.
    #[must_use]
    pub fn links(&self, slot: usize) -> Vec<PictureLink> {
        let Some(held) = self.slots.get(slot) else {
            return Vec::new();
        };
        let link = |action: ActionId, x: i32, y: i32, width: i32, height: i32| PictureLink {
            action,
            x: pixels(x),
            y: pixels(y),
            width: pixels(width),
            height: pixels(height),
        };
        let (width, height) = (self.setting.width, held.shape.height);
        if self.slots.len() == 1 {
            // A column page has more words than one picture may have links, so
            // it asks for the point that was touched instead.
            return vec![link(ActionId::PICTURE_POINT, 0, 0, width, height)];
        }
        // First, so that every link after it is found before it. Without it a
        // tap between two words would turn the page.
        let mut links = vec![link(ActionId::from_name(BLANK), 0, 0, width, height)];
        match &self.laid {
            Some((place, areas)) if place.slot == slot => {
                links.extend(
                    areas
                        .iter()
                        .enumerate()
                        .map(|(at, (y, height))| link(card_action(at), 0, *y, width, *height)),
                );
            }
            _ => links.extend(held.spots.iter().map(|spot| {
                link(
                    word_action(spot.paragraph, spot.word),
                    spot.x,
                    spot.y,
                    spot.width,
                    spot.height,
                )
            })),
        }
        links.truncate(MAX_PICTURE_LINKS);
        links
    }

    /// What an action from this page means, or nothing if it is not from it.
    #[must_use]
    pub fn touched(&self, action: ActionId) -> Option<Touch> {
        if action == ActionId::from_name(BLANK) {
            return Some(Touch::Blank);
        }
        if let Some((x, y)) = action.picture_point() {
            return Some(self.at(i32::try_from(x).unwrap_or(0), i32::try_from(y).unwrap_or(0)));
        }
        if let Some((_, areas)) = &self.laid {
            if let Some(area) = (0..areas.len()).find(|area| card_action(*area) == action) {
                return Some(Touch::Card(area));
            }
        }
        self.slots
            .iter()
            .flat_map(|slot| &slot.spots)
            .find(|spot| word_action(spot.paragraph, spot.word) == action)
            .map(|spot| Touch::Word {
                paragraph: spot.paragraph,
                word: spot.word,
            })
    }

    /// What is at a point of a page that is one picture.
    fn at(&self, x: i32, y: i32) -> Touch {
        if let Some((place, areas)) = &self.laid {
            let into = y - place.y;
            if (0..place.height).contains(&into) {
                return areas
                    .iter()
                    .position(|(top, height)| (*top..top + height).contains(&into))
                    .map_or(Touch::Blank, Touch::Card);
            }
        }
        self.slots
            .iter()
            .flat_map(|slot| &slot.spots)
            .find(|spot| spot.holds(x, y))
            .map_or(Touch::Blank, |spot| Touch::Word {
                paragraph: spot.paragraph,
                word: spot.word,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Book, Way};

    fn story() -> Vec<Paragraph> {
        vec![
            Paragraph::read("0　 [狐|きつね]/8 の/9 [親子|おやこ]/10 の/9 森/13 へ/14 。")
                .expect("a good line");
            16
        ]
    }

    struct Page {
        story: Vec<Paragraph>,
        faces: Faces,
        leaf: Leaf,
    }

    fn page(way: Way) -> Page {
        let story = story();
        let mut faces = Faces::new(&[kobo_text::HAN_FONT]).expect("a bundled face");
        let setting = Setting::new(&kobo_ui::CLARA_BW_METRICS, way, true, 100, 1200);
        let book = Book::set(&story, &setting, &mut faces);
        let leaf = Leaf::new(setting, book.page(0));
        Page { story, faces, leaf }
    }

    impl Page {
        fn choose(&mut self, word: Option<(usize, usize)>) -> Vec<usize> {
            let laid = word
                .and_then(|(paragraph, word)| self.leaf.place(paragraph, word))
                .map(|place| Laid {
                    place,
                    sheet: Sheet::new(980, place.height),
                    areas: vec![(0, place.height)],
                });
            let marks = |paragraph: usize, at: usize| {
                if word == Some((paragraph, at)) {
                    Mark::Chosen
                } else {
                    Mark::Plain
                }
            };
            self.leaf
                .refresh(&self.story, &mut self.faces, &marks, laid.as_ref())
                .into_iter()
                .map(|(slot, _)| slot)
                .collect()
        }
    }

    #[test]
    fn choosing_a_word_redraws_only_its_own_picture_and_the_one_under_its_entry() {
        let mut page = page(Way::Across);
        let all = page.choose(None);
        assert!(all.len() > 2);
        assert!(page.choose(None).is_empty());
        let last = all.len() - 1;
        assert_eq!(page.choose(Some((0, 2))), [0, last]);
        assert_eq!(page.choose(None), [0, last]);
    }

    #[test]
    fn the_entry_of_a_word_never_covers_the_word() {
        for way in [Way::Across, Way::Down] {
            let mut page = page(way);
            page.choose(None);
            for (paragraph, word) in page.leaf.words(&page.story) {
                let place = page
                    .leaf
                    .place(paragraph, word)
                    .expect("a word on the page");
                let hidden = page.leaf.slots[place.slot].spots.iter().any(|spot| {
                    (spot.paragraph, spot.word) == (paragraph, word)
                        && spot.y < place.y + place.height
                        && spot.y + spot.height > place.y
                });
                assert!(!hidden, "{way:?} {paragraph} {word}");
            }
        }
    }

    #[test]
    fn a_short_entry_takes_only_the_letters_it_needs_from_a_column_page() {
        let mut page = page(Way::Down);
        page.choose(None);
        let size = page.leaf.setting.size;
        for (paragraph, word) in page.leaf.words(&page.story) {
            let most = page.leaf.place(paragraph, word).expect("a place");
            let place = page.leaf.snug(most, 200);
            let edge = if place.above { place.height } else { place.y };
            assert_eq!((edge - page.leaf.setting.inset()) % size, 0, "{place:?}");
            assert!((200..200 + size).contains(&place.height), "{place:?}");
            // The longest entry still leaves the word itself in sight.
            let place = page.leaf.snug(most, most.height);
            let hidden = page.leaf.slots[0].spots.iter().any(|spot| {
                (spot.paragraph, spot.word) == (paragraph, word)
                    && spot.y < place.y + place.height
                    && spot.y + spot.height > place.y
            });
            assert!(!hidden, "{place:?}");
        }
    }

    #[test]
    fn a_tap_finds_the_word_the_entry_or_the_paper() {
        let mut page = page(Way::Across);
        page.choose(None);
        let links = page.leaf.links(0);
        assert_eq!(page.leaf.touched(links[0].action), Some(Touch::Blank));
        assert_eq!(
            page.leaf.touched(links[3].action),
            Some(Touch::Word {
                paragraph: 0,
                word: 2
            })
        );
        page.choose(Some((0, 2)));
        let last = page.leaf.slots.len() - 1;
        let card = page.leaf.links(last);
        assert_eq!(card.len(), 2);
        assert_eq!(page.leaf.touched(card[1].action), Some(Touch::Card(0)));
        assert_eq!(page.leaf.touched(ActionId::BACK), None);
    }

    #[test]
    fn a_tap_on_a_column_page_is_found_by_its_place() {
        let mut page = page(Way::Down);
        page.choose(None);
        assert_eq!(page.leaf.links(0).len(), 1);
        let spot = page.leaf.slots[0].spots[4];
        let touch = page
            .leaf
            .at(spot.x + spot.width / 2, spot.y + spot.height / 2);
        assert_eq!(
            touch,
            Touch::Word {
                paragraph: spot.paragraph,
                word: spot.word
            }
        );
        page.choose(Some((spot.paragraph, spot.word)));
        let place = page.leaf.laid.as_ref().expect("an entry").0;
        assert_eq!(page.leaf.at(10, place.y + 5), Touch::Card(0));
    }
}
