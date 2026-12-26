//! Japanese Reader: ten stories to read, a dictionary behind each word, and
//! the kanji behind the words.

mod dictionary;
mod faces;
mod kanji;
mod open;
mod saved;
mod say;
mod screens;
mod stories;
#[cfg(test)]
mod tests;

use dictionary::Dictionary;
use faces::Type;
use kanji::draw::part_action;
use kanji::{learned, Study};
use kobo_gloss::Touch;
use kobo_sdk::prelude::*;
use kobo_sdk::BannerLevel;
use open::Open;
use saved::{Saved, Tab};
use std::process::ExitCode;
use stories::{Card, STORIES};

/// The numbers the app gives its pictures. The page of a story is at most a
/// dozen, the rows of a list no more, and an entry or a kanji a few dozen.
const PAGE_PICTURES: u32 = 100;
const LIST_PICTURES: u32 = 200;
const ENTRY_PICTURES: u32 = 300;
const NOTE_PICTURES: u32 = 400;
const KANJI_PICTURES: u32 = 500;

/// How many things may be open one over another. From a story to a kanji to
/// another story one can go round for ever, and each story takes memory.
const DEEPEST: usize = 24;

/// An entry on the screen, and the parts of the word it was opened from.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Shown {
    entry: u32,
    parts: Vec<u32>,
}

/// Something opened from a tab, or from another thing opened before it.
enum Layer {
    Story(Box<Open>),
    /// The whole entry of a word.
    Entry(Shown),
    /// Where the story under it is from.
    Origin,
    /// A kanji, by its place among the thousand.
    Kanji(usize),
    Part(char),
    /// Where the stories, the dictionary, the kanji and the letters are from.
    Sources,
}

/// A layer, and the page of it that is shown. A story keeps its own.
struct Over {
    layer: Layer,
    page: usize,
}

/// How a record in the store stands.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Record {
    /// Not read yet. Nothing is written before that, or a slow store would be
    /// answered with an empty list.
    #[default]
    Awaited,
    Kept,
    /// It could not be read, and is left as it is rather than written over.
    Unread,
}

#[derive(Default)]
struct Reader {
    /// The places in the stories, and what has been learned of the kanji.
    /// Each has a record of its own in the store.
    saved: Saved,
    saved_record: Record,
    study: Study,
    study_record: Record,
    faces: Option<Type>,
    dictionary: Dictionary,
    cards: Vec<Card>,
    /// What has been opened over the tab, the last on the screen.
    trail: Vec<Over>,
    /// The page of each tab.
    pages: [usize; Tab::ALL.len()],
    menu: bool,
    notice: Option<(BannerLevel, String)>,
}

impl Reader {
    fn loaded(&self) -> bool {
        self.saved_record != Record::Awaited && self.study_record != Record::Awaited
    }

    fn save(&self, context: &mut Context) {
        if self.saved_record == Record::Kept {
            context.store().save(saved::KEY, self.saved.encode());
        }
    }

    fn save_study(&self, context: &mut Context) {
        if self.study_record == Record::Kept {
            let learned = self.study.saved.encode();
            context.store().save(learned::KEY, learned);
        }
    }

    /// The story on the screen, if that is what is on it.
    fn story_mut(&mut self) -> Option<&mut Open> {
        match self.trail.last_mut() {
            Some(Over {
                layer: Layer::Story(open),
                ..
            }) => Some(open),
            _ => None,
        }
    }

    fn put_over(&mut self, layer: Layer) {
        if !matches!(layer, Layer::Entry(_) | Layer::Origin) {
            for over in &mut self.trail {
                if let Layer::Story(open) = &mut over.layer {
                    open.cover();
                }
            }
        }
        if self.trail.len() >= DEEPEST {
            // The first is kept: it is what was being read.
            self.trail.remove(1);
        }
        self.trail.push(Over { layer, page: 0 });
    }

    fn choose_story(&mut self, context: &mut Context, index: usize) {
        let Some(story) = STORIES.get(index) else {
            return;
        };
        let metrics = context.metrics();
        let open = Open::at_its_place(index, &self.saved, metrics, self.faces.as_mut());
        self.notice = None;
        self.menu = false;
        self.trail.clear();
        self.put_over(Layer::Story(Box::new(open)));
        self.saved.open = Some(story.id.to_owned());
        self.keep_place();
        self.save(context);
    }

    /// Sets the open story again for the way the text is set now.
    fn set_type(&mut self, context: &Context) {
        if let Some(Over {
            layer: Layer::Story(open),
            ..
        }) = self.trail.last_mut()
        {
            open.set(&self.saved, context.metrics(), self.faces.as_mut());
        }
    }

    /// Keeps the page of the story being read. One that is only visited keeps
    /// the place it had.
    fn keep_place(&mut self) {
        let Some(Over {
            layer: Layer::Story(open),
            ..
        }) = self.trail.last()
        else {
            return;
        };
        if open.visit || open.book.pages() == 0 {
            return;
        }
        let (paragraph, byte) = open.book.place(open.page);
        let read = (open.page + 1) * 100 / open.book.pages();
        let place = self.saved.place_mut(STORIES[open.index].id);
        place.paragraph = paragraph;
        place.byte = byte;
        place.read = u32::try_from(read.min(100)).unwrap_or(100);
    }

    /// Turns the page of a story. False at either end.
    fn turn_story(&mut self, context: &mut Context, forward: bool) -> bool {
        let turned = self.story_mut().is_some_and(|open| open.turn(forward));
        if turned {
            self.keep_place();
            self.save(context);
        }
        turned
    }

    /// Turns the page of anything else. Every screen stops at its last page by
    /// itself.
    fn turn(&mut self, forward: bool) {
        let page = if self.study.saved.studying {
            &mut self.study.page
        } else if let Some(over) = self.trail.last_mut() {
            &mut over.page
        } else {
            &mut self.pages[self.saved.tab.at()]
        };
        *page = if forward {
            *page + 1
        } else {
            page.saturating_sub(1)
        };
    }

    fn touched(&mut self, touch: Touch) {
        let Some(open) = self.story_mut() else {
            return;
        };
        match touch {
            Touch::Word { paragraph, word } => {
                let tapped = Some((paragraph, word));
                open.chosen = if open.chosen == tapped { None } else { tapped };
            }
            Touch::Blank => open.chosen = None,
            Touch::Card(area) => {
                let Some((paragraph, word)) = open.chosen else {
                    return;
                };
                let word = &open.paragraphs[paragraph].words[word];
                let shown = if word.in_parts {
                    word.entries.get(area).map(|entry| Shown {
                        entry: *entry,
                        parts: Vec::new(),
                    })
                } else {
                    word.entries.split_first().map(|(entry, parts)| Shown {
                        entry: *entry,
                        parts: parts.to_vec(),
                    })
                };
                if let Some(shown) = shown {
                    self.put_over(Layer::Entry(shown));
                }
            }
        }
    }

    fn act_on_story(&mut self, context: &mut Context, action: ActionId) {
        let had_menu = std::mem::take(&mut self.menu);
        if action == action_id("menu") {
            self.menu = !had_menu;
        } else if action == action_id("next") {
            self.turn_story(context, true);
        } else if action == action_id("previous") {
            self.turn_story(context, false);
        } else if action == action_id("across") || action == action_id("down") {
            self.saved.down = action == action_id("down");
            self.menu = true;
            self.set_type(context);
            self.save(context);
        } else if action == action_id("readings") {
            self.saved.ruby = !self.saved.ruby;
            self.menu = true;
            self.set_type(context);
            self.save(context);
        } else if action == action_id("smaller") || action == action_id("larger") {
            self.menu = true;
            if let Some(size) = self.saved.resized(action == action_id("larger")) {
                self.saved.size = size;
                self.set_type(context);
                self.save(context);
            }
        } else if action == action_id("read-on") {
            if let Some(open) = self.story_mut() {
                open.visit = false;
                self.settle(context);
            }
        } else if action == action_id("origin") {
            self.put_over(Layer::Origin);
        } else if !had_menu {
            // With the panel open a tap beside it only puts the panel away.
            let touch = self.story_mut().and_then(|open| open.leaf.touched(action));
            if let Some(touch) = touch {
                self.touched(touch);
            }
        }
    }

    /// Notes which story is being read, if any, and where it is, after what is
    /// open has changed.
    fn settle(&mut self, context: &mut Context) {
        let before = self.saved.clone();
        self.saved.open = self.trail.iter().rev().find_map(|over| match &over.layer {
            Layer::Story(open) if !open.visit => Some(STORIES[open.index].id.to_owned()),
            _ => None,
        });
        self.keep_place();
        if self.saved != before {
            self.save(context);
        }
    }

    /// Answers a tap on a kanji or a part, wherever it stands.
    fn went_to_kanji(&mut self, action: ActionId) -> bool {
        let book = &self.study.book;
        let kanji = (0..book.kanji.len()).find(|at| action == action_id(&format!("kanji-{at}")));
        if let Some(at) = kanji {
            self.put_over(Layer::Kanji(at));
            return true;
        }
        let shapes: Vec<char> = match self.trail.last().map(|over| &over.layer) {
            Some(Layer::Kanji(at)) => book.kanji[*at].parts.chars().collect(),
            None if self.saved.tab == Tab::Parts => book.common_parts(),
            Some(_) | None => Vec::new(),
        };
        let shape = shapes
            .into_iter()
            .find(|shape| part_action(*shape) == action);
        if let Some(shape) = shape {
            // The kanji it is, where it is one of the thousand, or a page of
            // the kanji that have it.
            let form = book.form(shape);
            let layer = book.place(form).map_or(Layer::Part(form), Layer::Kanji);
            self.put_over(layer);
        }
        shape.is_some()
    }

    fn act_on_kanji(&mut self, context: &mut Context, at: usize, action: ActionId) {
        if action == action_id("learn") {
            self.study.choose(at);
            self.save_study(context);
        } else if action == action_id("leave") {
            self.study.leave(at);
            self.save_study(context);
        } else if let Some(story) =
            (0..STORIES.len()).find(|story| action == action_id(&format!("met-{story}")))
        {
            let letter = self.study.book.kanji[at].letter;
            let met = stories::met(letter, &self.dictionary);
            if let Some(met) = met.iter().find(|met| met.story == story) {
                let metrics = context.metrics();
                let open = Open::at_a_kanji(met, &self.saved, metrics, self.faces.as_mut());
                self.put_over(Layer::Story(Box::new(open)));
            }
        }
    }

    fn act_on_entry(&mut self, shown: &Shown, action: ActionId) {
        let piece = shown
            .parts
            .iter()
            .enumerate()
            .find(|(at, _)| action == action_id(&format!("piece-{at}")));
        if let Some((_, entry)) = piece {
            self.put_over(Layer::Entry(Shown {
                entry: *entry,
                parts: Vec::new(),
            }));
        }
    }

    fn act_on_tab(&mut self, context: &mut Context, action: ActionId) {
        let tab = Tab::ALL
            .iter()
            .find(|(_, name, _)| action == action_id(&format!("tab-{name}")));
        if let Some((tab, ..)) = tab {
            self.saved.tab = *tab;
            self.save(context);
        } else if action == action_id("sources") {
            self.notice = None;
            self.put_over(Layer::Sources);
        } else if self.saved.tab == Tab::Stories {
            let chosen =
                (0..STORIES.len()).find(|index| action == action_id(&format!("story-{index}")));
            if let Some(index) = chosen {
                self.choose_story(context, index);
            }
        } else if self.saved.tab == Tab::Learn {
            if action == action_id("study") {
                self.notice = None;
                self.study.begin();
                self.save_study(context);
            } else if self.study.set(action) {
                self.save_study(context);
            }
        }
    }

    fn back(&mut self, context: &mut Context) {
        if std::mem::take(&mut self.menu) {
            return;
        }
        if self.study.saved.studying {
            self.study.break_off();
            self.save_study(context);
            return;
        }
        if let Some(open) = self.story_mut() {
            // A word looked up is put away first, unless the story was opened
            // to show that very word.
            if open.chosen.is_some() && !(open.visit && open.chosen == open.shown_for) {
                open.chosen = None;
                return;
            }
        }
        let Some(left) = self.trail.pop() else {
            return;
        };
        if let Layer::Story(open) = left.layer {
            if self.trail.is_empty() {
                self.pages[Tab::Stories.at()] = self.list_page_of(context, open.index);
            }
            if !open.visit {
                self.settle(context);
            }
        } else if self.story_mut().is_some() {
            self.settle(context);
        }
    }

    fn show(&mut self, context: &mut Context) {
        if self.loaded() {
            self.study.turn_day();
        }
        // The panel can be turned and the size of the interface type changed
        // while a story is open, and either moves every line of it.
        let metrics = context.metrics();
        if self.story_mut().is_some_and(|open| open.metrics != metrics) {
            self.set_type(context);
        }
        self.refresh(context);
        let screen = self.screen(context);
        context.set_screen(screen);
    }

    fn refresh(&mut self, context: &mut Context) {
        if let (
            Some(Over {
                layer: Layer::Story(open),
                ..
            }),
            Some(faces),
        ) = (self.trail.last_mut(), &mut self.faces)
        {
            open.refresh(context, &self.dictionary, faces);
        }
    }
}

impl KoboApp for Reader {
    fn on_start(&mut self, context: &mut Context) {
        self.faces = Type::new();
        self.cards = STORIES.iter().map(stories::Bundled::card).collect();
        context.store().load(saved::KEY);
        context.store().load(learned::KEY);
        self.show(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.show(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if action == ActionId::BACK {
            self.back(context);
        } else if self.story_mut().is_some() {
            self.act_on_story(context, action);
        } else if action == action_id("next") || action == action_id("previous") {
            self.turn(action == action_id("next"));
        } else if self.study.saved.studying {
            if self.study.act(action) {
                self.save_study(context);
            }
        } else if !self.went_to_kanji(action) {
            match self.trail.last().map(|over| &over.layer) {
                None => self.act_on_tab(context, action),
                Some(Layer::Kanji(at)) => {
                    let at = *at;
                    self.act_on_kanji(context, at, action);
                }
                Some(Layer::Entry(shown)) => {
                    let shown = shown.clone();
                    self.act_on_entry(&shown, action);
                }
                Some(_) => {}
            }
        }
        self.show(context);
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        if self.menu {
            return;
        }
        if self.story_mut().is_none() {
            self.turn(forward);
        } else if !self.turn_story(context, forward) {
            return;
        }
        self.show(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let record = match key {
            saved::KEY => &mut self.saved_record,
            learned::KEY => &mut self.study_record,
            _ => return,
        };
        if *record != Record::Awaited {
            return;
        }
        if let StoreResult::Loaded { value, .. } = result {
            *record = Record::Kept;
            let bytes = value.unwrap_or_default();
            if key == saved::KEY {
                self.saved = Saved::decode(&bytes);
            } else {
                self.study.saved = learned::Learned::decode(&bytes);
            }
        } else {
            *record = Record::Unread;
            let both =
                [self.saved_record, self.study_record].map(|record| record == Record::Unread);
            let lost = if both == [true, true] {
                "Your places and the kanji you had learned could not be read, and new ones are"
            } else if key == saved::KEY {
                "The places you had reached could not be read, and new ones are"
            } else {
                "The kanji you had learned could not be read, and new answers are"
            };
            self.notice = Some((
                BannerLevel::Attention,
                format!("{lost} not being saved. Close Japanese Reader and open it again."),
            ));
        }
        if !self.loaded() {
            return;
        }
        if let Some(index) = self.saved.open.as_deref().and_then(stories::find) {
            let notice = self.notice.take();
            self.choose_story(context, index);
            self.notice = notice;
        }
        self.show(context);
    }

    fn on_save(&mut self, _context: &mut Context, key: &str, result: StoreResult) {
        // Said on the first screens, where there is room for it, and not over
        // a story.
        if matches!(result, StoreResult::Saved { .. }) {
            return;
        }
        let lost = match key {
            saved::KEY => "Your place could not be saved.",
            learned::KEY => "The last answers could not be saved.",
            _ => return,
        };
        self.notice = Some((
            BannerLevel::Attention,
            format!("{lost} The reader may be out of room."),
        ));
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("japanesereader", Reader::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-japanesereader: {error}");
            ExitCode::FAILURE
        }
    }
}
