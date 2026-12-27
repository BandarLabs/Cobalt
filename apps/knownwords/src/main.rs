//! Known Words: read in another language and mark the words you know.

mod language;
mod reading;
mod saved;
mod screens;
mod sent;
#[cfg(test)]
mod tests;
mod texts;
mod words;

use kobo_gloss::{CardFaces, Faces, Touch};
use kobo_sdk::exports::{Export, Format};
use kobo_sdk::prelude::*;
use kobo_sdk::BannerLevel;
use reading::{Chosen, Meaning, Open};
use saved::Saved;
use sent::{Desk, Outcome};
use std::borrow::Cow;
use std::process::ExitCode;
use texts::SAMPLES;
use words::{Counts, Knowing, Words};

/// The runtime's own face for Cyrillic, which it does not lend out by name.
static CYRILLIC: &[u8] = include_bytes!("../../../crates/kobo-text/fonts/NotoSans-Cyrillic.ttf");

/// The numbers the app gives its pictures: those of the page, and those of a
/// list of words.
const PAGE_PICTURES: u32 = 100;
const LIST_PICTURES: u32 = 200;

/// The faces a text is printed with.
fn print() -> Option<Faces> {
    Faces::new(&[kobo_text::SERIF_FONT, CYRILLIC])
}

struct Type {
    text: Faces,
    /// The same faces again, since a note borrows two of them at once.
    head: Faces,
    italic: Faces,
}

impl Type {
    fn new() -> Option<Self> {
        Some(Self {
            text: print()?,
            head: print()?,
            italic: Faces::new(&[kobo_text::SERIF_ITALIC_FONT])?,
        })
    }

    fn card(&mut self) -> CardFaces<'_> {
        CardFaces {
            head: &mut self.head,
            text: &mut self.text,
            kind: &mut self.italic,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Route {
    #[default]
    Library,
    /// How to put another text on the reader.
    Add,
    /// Waiting for a text from the shelf.
    Opening,
    Reading,
    /// The parts of a long text.
    Parts,
    /// Which language a text of the owner's is in.
    Language,
    /// All that the dictionaries say about the chosen word.
    Meaning,
    /// The languages there are words in.
    Languages,
    /// The words of one language.
    List,
    /// The copy of a list for the computer.
    Copy,
}

/// A question or a notice laid over a screen.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Ask {
    /// What the marks under the words mean, said once.
    Marks,
    /// The list of this language can hold no more.
    Full,
    /// The list of this language could not be read.
    Lost,
    Remove,
    /// What to do with a word of a list.
    Word(String),
}

/// What is known of the reader's dictionaries since the app came to the front.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Dictionaries {
    /// Nobody has asked. The first answer takes a moment, while they are
    /// opened.
    #[default]
    Unasked,
    /// They have answered, and will do so at once.
    Open,
    /// The reader has none.
    None,
}

/// The words of one language, as far as the store has answered.
#[derive(Default)]
struct Shelf {
    language: String,
    words: Words,
    loaded: bool,
    /// Whether they may be written. A list that could not be read is left as
    /// it is rather than written over.
    keeps: bool,
}

#[derive(Default)]
struct Known {
    saved: Saved,
    /// Whether the saved places have been read. Nothing is written before
    /// that, or a slow store would be answered with an empty list.
    loaded: bool,
    keeps: bool,
    faces: Option<Type>,
    route: Route,
    /// The screen a list of words was opened from.
    behind: Route,
    open: Option<Open>,
    fetching: Option<(String, ShelfDownload)>,
    shelf: Shelf,
    /// Which list is on the screen, and its words in order.
    listing: Option<(Knowing, Vec<String>)>,
    copy: Option<Export>,
    ask: Option<Ask>,
    menu: bool,
    list_page: usize,
    desk: Desk,
    dictionaries: Dictionaries,
    notice: Option<(BannerLevel, String)>,
}

fn store_key(language: &str) -> String {
    format!("words-{language}")
}

impl Known {
    fn save(&self, context: &mut Context) {
        if self.loaded && self.keeps {
            context.store().save(saved::KEY, self.saved.encode());
        }
    }

    /// Writes the words down, and how many there are for the first screens.
    fn save_words(&mut self, context: &mut Context) {
        if self.shelf.loaded && self.shelf.keeps {
            context
                .store()
                .save(store_key(&self.shelf.language), self.shelf.words.encode());
            let counts = self.shelf.words.counts();
            self.saved.count(&self.shelf.language, counts);
        }
        self.save(context);
    }

    /// Asks for the words of a language, unless they are here.
    fn need(&mut self, context: &mut Context, language: &str) {
        if self.shelf.language == language {
            return;
        }
        self.shelf = Shelf {
            language: language.to_owned(),
            ..Shelf::default()
        };
        context.store().load(store_key(language));
    }

    fn title_of(&self, id: &str) -> String {
        self.saved
            .shelf
            .iter()
            .find(|own| own.id == id)
            .map(|own| own.title.clone())
            .or_else(|| {
                SAMPLES
                    .iter()
                    .find(|sample| sample.id == id)
                    .map(|sample| sample.title.to_owned())
            })
            .unwrap_or_default()
    }

    fn is_own(&self, id: &str) -> bool {
        self.saved.shelf.iter().any(|own| own.id == id)
    }

    fn choose(&mut self, context: &mut Context, id: &str) {
        self.notice = None;
        self.menu = false;
        self.ask = None;
        if let Some(sample) = SAMPLES.iter().find(|sample| sample.id == id) {
            self.opened(context, id, Cow::Borrowed(sample.text));
            return;
        }
        let mut download = ShelfDownload::new(id).at_most(texts::MAX_TEXT);
        download.start(context);
        self.fetching = Some((id.to_owned(), download));
        self.open = None;
        self.route = Route::Opening;
    }

    fn not_opened(&mut self, id: &str, reason: &str) {
        self.route = Route::Library;
        self.saved.open = None;
        self.notice = Some((
            BannerLevel::Error,
            format!("{} could not be opened. {reason}", self.title_of(id)),
        ));
    }

    /// Takes the text in, and goes on to it once its words are known too.
    fn opened(&mut self, context: &mut Context, id: &str, text: Cow<'static, str>) {
        let language = self
            .saved
            .shelf
            .iter()
            .find(|own| own.id == id)
            .map(|own| own.language.clone())
            .or_else(|| {
                SAMPLES
                    .iter()
                    .find(|sample| sample.id == id)
                    .map(|sample| sample.language.to_owned())
            })
            .unwrap_or_else(|| language::OTHER.to_owned());
        self.need(context, &language);
        self.open = Some(Open::new(
            id.to_owned(),
            self.title_of(id),
            language,
            text,
            context.metrics(),
        ));
        self.route = Route::Opening;
        self.read_on(context);
    }

    /// Shows the open text at its place, when its words have been read.
    fn read_on(&mut self, context: &mut Context) {
        if !self.shelf.loaded || self.route != Route::Opening {
            return;
        }
        let Some(id) = self.open.as_ref().map(|open| open.id.clone()) else {
            return;
        };
        self.route = Route::Reading;
        self.saved.open = Some(id);
        if !self.shelf.keeps {
            self.ask = Some(Ask::Lost);
        } else if !self.saved.told {
            self.ask = Some(Ask::Marks);
        }
        self.set_type(context);
        self.keep_place();
        self.save(context);
    }

    /// Sets the page again at the saved place. The place itself does not
    /// move, so trying a larger size and going back loses nothing.
    fn set_type(&mut self, context: &Context) {
        let (Some(open), Some(faces)) = (&mut self.open, &mut self.faces) else {
            return;
        };
        let (part, place) = self.saved.place(&open.id).map_or((0, (0, 0)), |place| {
            (place.part, (place.paragraph, place.byte))
        });
        open.set(
            part,
            place,
            self.saved.size,
            context.metrics(),
            &mut faces.text,
        );
    }

    fn keep_place(&mut self) {
        let Some(open) = self.open.as_ref().filter(|open| open.book.pages() > 0) else {
            return;
        };
        let (paragraph, byte) = open.book.place(open.page);
        let place = self.saved.place_mut(&open.id);
        place.part = open.part;
        place.paragraph = paragraph;
        place.byte = byte;
        place.read = open.read();
    }

    fn turn(&mut self, context: &mut Context, forward: bool) -> bool {
        let (Some(open), Some(faces)) = (&mut self.open, &mut self.faces) else {
            return false;
        };
        let size = self.saved.size;
        if forward && open.page + 1 < open.book.pages() {
            open.open(open.page + 1);
        } else if !forward && open.page > 0 {
            open.open(open.page - 1);
        } else if forward && open.part + 1 < open.parts.len() {
            open.set(
                open.part + 1,
                (0, 0),
                size,
                context.metrics(),
                &mut faces.text,
            );
        } else if !forward && open.part > 0 {
            open.set(
                open.part - 1,
                (usize::MAX, 0),
                size,
                context.metrics(),
                &mut faces.text,
            );
        } else {
            return false;
        }
        self.keep_place();
        self.save(context);
        true
    }

    /// Puts a word in one of the lists, if there is room for it.
    fn mark(&mut self, form: &str, knowing: Knowing) -> bool {
        let is_new = self.shelf.words.get(&words::key(form)).is_none();
        if is_new && self.shelf.words.size() + form.len() + 2 > kobo_sdk::MAX_STORE_VALUE {
            self.ask = Some(Ask::Full);
            return false;
        }
        self.shelf.words.set(form, knowing);
        true
    }

    /// Marks the words of the page that nobody has tapped as known.
    fn mark_rest(&mut self, context: &mut Context) {
        let Some(open) = &mut self.open else {
            return;
        };
        open.chosen = None;
        let mut marked = Vec::new();
        for form in open.new_words(&self.shelf.words) {
            if !self.mark(&form, Knowing::Known) {
                break;
            }
            marked.push(words::key(&form));
        }
        if let Some(open) = &mut self.open {
            open.undo = marked;
        }
        self.save_words(context);
    }

    fn undo(&mut self, context: &mut Context) {
        if let Some(open) = &mut self.open {
            for key in std::mem::take(&mut open.undo) {
                // One that was tapped since is being learned, and stays so.
                if self.shelf.words.get(&key) == Some(Knowing::Known) {
                    self.shelf.words.forget(&key);
                }
            }
        }
        self.save_words(context);
    }

    /// Answers a tap on the page. Returns whether the screen has to be drawn
    /// now, which it does not while a dictionary is about to answer.
    fn touched(&mut self, context: &mut Context, touch: Touch) -> bool {
        let Some(open) = &mut self.open else {
            return false;
        };
        let chosen = open.chosen.take();
        match touch {
            Touch::Blank => chosen.is_some(),
            Touch::Word { paragraph, word } => {
                let at = (paragraph, word);
                if chosen.is_some_and(|chosen| chosen.at == at) {
                    return true;
                }
                let (Some(form), Some(key)) = (open.form(at), open.key(at).map(str::to_owned))
                else {
                    return true;
                };
                if self.shelf.words.get(&key).is_none() {
                    // A word worth a tap is a word to learn.
                    if !self.mark(&form, Knowing::Learning) {
                        return true;
                    }
                    self.save_words(context);
                }
                self.look_up(context, at, key)
            }
            Touch::Card(0) => {
                let has_more = chosen
                    .as_ref()
                    .is_some_and(|chosen| chosen.meaning != Meaning::Asked);
                open.chosen = chosen;
                if has_more {
                    self.list_page = 0;
                    self.route = Route::Meaning;
                }
                has_more
            }
            Touch::Card(_) => {
                if let Some(chosen) = chosen {
                    let form = self.shelf.words.form(&chosen.key).to_owned();
                    let known = self.shelf.words.get(&chosen.key) == Some(Knowing::Known);
                    let knowing = if known {
                        Knowing::Learning
                    } else {
                        Knowing::Known
                    };
                    self.mark(&form, knowing);
                    // The note of a word that is known has done its work.
                    if known {
                        if let Some(open) = &mut self.open {
                            open.chosen = Some(chosen);
                        }
                    }
                    self.save_words(context);
                }
                true
            }
        }
    }

    fn look_up(&mut self, context: &mut Context, at: (usize, usize), key: String) -> bool {
        let asked = self.shelf.words.form(&key).to_owned();
        let language = Some(self.shelf.language.clone()).filter(|tag| tag != language::OTHER);
        let meaning = if self.dictionaries == Dictionaries::None {
            Meaning::Without
        } else if context.device().lookup_word(asked.clone(), language) {
            Meaning::Asked
        } else {
            Meaning::Missing
        };
        let waits = meaning == Meaning::Asked && self.dictionaries == Dictionaries::Open;
        if let Some(open) = &mut self.open {
            open.chosen = Some(Chosen {
                at,
                key,
                asked,
                meaning,
            });
        }
        !waits
    }

    /// Opens the words of a language, once they have been read.
    fn list(&mut self, context: &mut Context, language: &str) {
        self.need(context, language);
        self.route = Route::List;
        self.list_page = 0;
        self.listing = None;
        self.fill_list(None);
    }

    fn fill_list(&mut self, knowing: Option<Knowing>) {
        if !self.shelf.loaded {
            return;
        }
        // The words being learned are the ones to go over, so they are first
        // unless there are none.
        let knowing = knowing.unwrap_or(if self.shelf.words.counts().learning > 0 {
            Knowing::Learning
        } else {
            Knowing::Known
        });
        self.listing = Some((knowing, self.shelf.words.list(knowing)));
    }

    fn open_words(&mut self, context: &mut Context) {
        self.behind = self.route;
        self.menu = false;
        if let Some(open) = self.open.as_ref().filter(|_| self.route == Route::Reading) {
            let language = open.language.clone();
            self.list(context, &language);
        } else if let [(language, _)] = self.saved.languages.as_slice() {
            let language = language.clone();
            self.list(context, &language);
        } else {
            self.list_page = 0;
            self.route = Route::Languages;
        }
    }

    fn act_on_list(&mut self, context: &mut Context, action: ActionId) {
        let Some((knowing, words)) = &self.listing else {
            return;
        };
        let other = match knowing {
            Knowing::Learning => Knowing::Known,
            Knowing::Known => Knowing::Learning,
        };
        if action == action_id("learning") || action == action_id("known") {
            let wanted = if action == action_id("known") {
                Knowing::Known
            } else {
                Knowing::Learning
            };
            self.list_page = 0;
            self.fill_list(Some(wanted));
        } else if action == action_id("copy") {
            let name = language::within(&self.shelf.language);
            let bytes = self.shelf.words.markdown(name).into_bytes();
            if let Ok(copy) = Export::new(&format!("Words in {name}"), Format::Markdown, bytes) {
                self.copy = Some(copy);
                self.route = Route::Copy;
            }
        } else if let Some(Ask::Word(key)) = self.ask.take() {
            let knowing = *knowing;
            if action == action_id("move") {
                let form = self.shelf.words.form(&key).to_owned();
                self.mark(&form, other);
            } else if action == action_id("drop") {
                self.shelf.words.forget(&key);
            } else {
                return;
            }
            self.fill_list(Some(knowing));
            self.save_words(context);
        } else if let Some(word) = (0..words.len())
            .find(|at| action == action_id(&format!("listed-{at}")))
            .and_then(|at| words.get(at))
        {
            self.ask = Some(Ask::Word(word.clone()));
        }
    }

    fn act_on_page(&mut self, context: &mut Context, action: ActionId) -> bool {
        let had_menu = std::mem::take(&mut self.menu);
        let had_question = self.ask.take();
        if had_question == Some(Ask::Marks) {
            self.saved.told = true;
            self.save(context);
        }
        if had_question == Some(Ask::Remove) && action == action_id("remove-now") {
            self.remove_open(context);
            return true;
        }
        if had_question.is_some() {
            return true;
        }
        if action == action_id("menu") {
            self.menu = !had_menu;
        } else if action == action_id("next") {
            return self.turn(context, true) || had_menu;
        } else if action == action_id("previous") {
            return self.turn(context, false) || had_menu;
        } else if action == action_id("rest") {
            self.mark_rest(context);
        } else if action == action_id("undo") {
            self.undo(context);
        } else if action == action_id("library") {
            self.close(context);
        } else if action == action_id("smaller") || action == action_id("larger") {
            self.menu = true;
            if let Some(size) = self.saved.resized(action == action_id("larger")) {
                self.saved.size = size;
                self.set_type(context);
                self.save(context);
            }
        } else if action == action_id("parts") {
            self.list_page = 0;
            self.route = Route::Parts;
        } else if action == action_id("language") {
            self.list_page = 0;
            self.route = Route::Language;
        } else if action == action_id("words") {
            self.open_words(context);
        } else if action == action_id("remove") {
            self.ask = Some(Ask::Remove);
        } else if !had_menu {
            // With the panel open a tap beside it only puts the panel away.
            let touch = self
                .open
                .as_ref()
                .and_then(|open| open.leaf.touched(action));
            if let Some(touch) = touch {
                return self.touched(context, touch);
            }
        }
        true
    }

    fn act_on_rows(&mut self, context: &mut Context, action: ActionId) {
        match self.route {
            Route::Library => {
                if action == action_id("add") {
                    self.notice = None;
                    self.route = Route::Add;
                } else if action == action_id("words") {
                    self.open_words(context);
                } else {
                    let chosen = (0..self.saved.shelf.len() + SAMPLES.len())
                        .find(|at| action == action_id(&format!("text-{at}")))
                        .map(|at| self.id_at(at));
                    if let Some(id) = chosen {
                        self.choose(context, &id);
                    }
                }
            }
            Route::Languages => {
                let chosen = self
                    .saved
                    .languages
                    .iter()
                    .find(|(tag, _)| action == action_id(&format!("words-{tag}")))
                    .map(|(tag, _)| tag.clone());
                if let Some(tag) = chosen {
                    self.list(context, &tag);
                }
            }
            Route::Parts => {
                let count = self.open.as_ref().map_or(0, |open| open.parts.len());
                let chosen = (0..count).find(|at| action == action_id(&format!("part-{at}")));
                if let Some(part) = chosen {
                    if let Some(id) = self.open.as_ref().map(|open| open.id.clone()) {
                        let place = self.saved.place_mut(&id);
                        place.part = part;
                        place.paragraph = 0;
                        place.byte = 0;
                    }
                    self.route = Route::Reading;
                    self.set_type(context);
                    self.keep_place();
                    self.save(context);
                }
            }
            Route::Language => {
                let chosen = language::LANGUAGES
                    .iter()
                    .find(|language| action == action_id(&format!("in-{}", language.tag)));
                if let Some(language) = chosen {
                    self.set_language(context, language.tag);
                }
            }
            _ => {}
        }
    }

    /// The text at a place in the library's order: the owner's own first,
    /// because those are the ones they went to the trouble of sending.
    fn id_at(&self, at: usize) -> String {
        let own = &self.saved.shelf;
        own.get(at)
            .map(|own| own.id.clone())
            .or_else(|| {
                SAMPLES
                    .get(at.checked_sub(own.len())?)
                    .map(|sample| sample.id.to_owned())
            })
            .unwrap_or_default()
    }

    fn set_language(&mut self, context: &mut Context, tag: &str) {
        let Some(open) = &mut self.open else {
            return;
        };
        tag.clone_into(&mut open.language);
        open.chosen = None;
        open.undo.clear();
        let id = open.id.clone();
        if let Some(own) = self.saved.shelf.iter_mut().find(|own| own.id == id) {
            tag.clone_into(&mut own.language);
        }
        self.need(context, tag);
        self.route = Route::Opening;
        self.read_on(context);
        self.save(context);
    }

    fn remove_open(&mut self, context: &mut Context) {
        let Some(open) = self.open.take() else {
            return;
        };
        context.shelf().remove(&open.id);
        // The receipt the import kept beside it.
        context.store().forget(&open.id);
        self.saved.forget(&open.id);
        self.list_page = 0;
        self.route = Route::Library;
        self.save(context);
    }

    fn close(&mut self, context: &mut Context) {
        self.fetching = None;
        self.open = None;
        self.saved.open = None;
        self.list_page = 0;
        self.route = Route::Library;
        self.save(context);
    }

    fn back(&mut self, context: &mut Context) {
        if std::mem::take(&mut self.menu) {
            return;
        }
        if let Some(ask) = self.ask.take() {
            if ask == Ask::Marks {
                self.saved.told = true;
                self.save(context);
            }
            return;
        }
        match self.route {
            Route::Library => {}
            Route::Reading => {
                if let Some(open) = self.open.as_mut().filter(|open| open.chosen.is_some()) {
                    open.chosen = None;
                } else {
                    self.close(context);
                }
            }
            Route::Opening => self.close(context),
            Route::Parts | Route::Language | Route::Meaning => self.route = Route::Reading,
            Route::Copy => {
                self.copy = None;
                self.route = Route::List;
            }
            Route::List if self.behind == Route::Reading => {
                self.listing = None;
                self.route = Route::Reading;
            }
            Route::List if self.saved.languages.len() > 1 => {
                self.listing = None;
                self.list_page = 0;
                self.route = Route::Languages;
            }
            Route::Add | Route::Languages | Route::List => {
                self.listing = None;
                self.list_page = 0;
                self.route = Route::Library;
            }
        }
    }

    /// Takes in a text that has just been put on the shelf.
    fn settle(&mut self, context: &mut Context, outcome: Outcome) {
        match outcome {
            Outcome::Elsewhere | Outcome::Nothing => return,
            Outcome::Added(own) => {
                self.saved.shelf.retain(|known| known.id != own.id);
                self.notice = Some((BannerLevel::Success, format!("Added {}.", own.title)));
                self.saved.shelf.insert(0, own);
                self.save(context);
            }
            Outcome::Refused => {
                if let Some(reason) = self.desk.refused.take() {
                    self.notice = Some((BannerLevel::Attention, reason));
                }
            }
        }
        if matches!(self.route, Route::Library | Route::Add) {
            self.show(context);
        }
    }

    fn show(&mut self, context: &mut Context) {
        // The text is here and its words are on their way, which takes a
        // moment. What is on the screen stays there until both are.
        let waits = match self.route {
            Route::Opening => self.open.is_some(),
            Route::List => self.listing.is_none(),
            _ => false,
        };
        if waits {
            return;
        }
        // The panel can be turned and the size of the interface type changed
        // while a text is open, and either moves every line of it.
        let metrics = context.metrics();
        if self
            .open
            .as_ref()
            .is_some_and(|open| open.metrics != metrics)
        {
            self.set_type(context);
        }
        let screen = self.screen(context);
        context.set_screen(screen);
    }
}

impl KoboApp for Known {
    fn on_start(&mut self, context: &mut Context) {
        self.faces = Type::new();
        context.store().load(saved::KEY);
        self.show(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        // A dictionary may have been put on the reader in the meantime.
        self.dictionaries = Dictionaries::Unasked;
        if self.loaded {
            self.desk.look(context);
        }
        self.show(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if action == ActionId::BACK {
            self.back(context);
            self.show(context);
            return;
        }
        let turning = action == action_id("next") || action == action_id("previous");
        match self.route {
            Route::Reading => {
                if !self.act_on_page(context, action) {
                    return;
                }
            }
            _ if turning => {
                self.list_page = if action == action_id("next") {
                    self.list_page + 1
                } else {
                    self.list_page.saturating_sub(1)
                };
            }
            Route::List => self.act_on_list(context, action),
            Route::Copy => {
                if action == action_id("export-confirm") || action == action_id("export-retry") {
                    if let Some(copy) = &mut self.copy {
                        copy.begin(context);
                    }
                }
            }
            _ => self.act_on_rows(context, action),
        }
        self.show(context);
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        if self.menu || self.ask.is_some() {
            return;
        }
        if self.route == Route::Reading {
            if !self.turn(context, forward) {
                return;
            }
        } else if forward {
            // Every other screen stops at its last page by itself.
            self.list_page += 1;
        } else {
            self.list_page = self.list_page.saturating_sub(1);
        }
        self.show(context);
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        let DeviceRequest::LookupWord { word, .. } = request else {
            return;
        };
        let meaning = match result {
            DeviceResult::Dictionary { entries, .. } if !entries.is_empty() => Meaning::Found(
                entries
                    .into_iter()
                    .map(|entry| (entry.dictionary, entry.definition))
                    .collect(),
            ),
            DeviceResult::Denied(DenyReason::Unsupported) => Meaning::Without,
            _ => Meaning::Missing,
        };
        self.dictionaries = if meaning == Meaning::Without {
            Dictionaries::None
        } else {
            Dictionaries::Open
        };
        // An answer for a word that has been let go of is of no use.
        let chosen = self
            .open
            .as_mut()
            .and_then(|open| open.chosen.as_mut())
            .filter(|chosen| chosen.asked == word && chosen.meaning == Meaning::Asked);
        if let Some(chosen) = chosen {
            chosen.meaning = meaning;
            if self.route == Route::Reading {
                self.show(context);
            }
        }
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == saved::KEY && !self.loaded {
            self.loaded = true;
            if let StoreResult::Loaded { value, .. } = result {
                self.keeps = true;
                self.saved = value.map(|bytes| Saved::decode(&bytes)).unwrap_or_default();
            } else {
                self.notice = Some((
                    BannerLevel::Attention,
                    "The places you had reached could not be read, and new ones are not being \
                     saved. Close Known Words and open it again."
                        .to_owned(),
                ));
            }
            let open = self.saved.open.clone();
            if let Some(id) = open.filter(|id| !self.title_of(id).is_empty()) {
                self.choose(context, &id);
            }
            self.desk.look(context);
            self.show(context);
        } else if key == store_key(&self.shelf.language) && !self.shelf.loaded {
            self.words_read(result);
            self.read_on(context);
            if self.route == Route::List {
                self.fill_list(None);
            }
            self.show(context);
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let is_saved = matches!(result, StoreResult::Saved { .. });
        if key == saved::KEY || key.starts_with("words-") {
            if !is_saved {
                self.notice = Some((
                    BannerLevel::Attention,
                    "The last words or your place could not be saved. The reader may be out of \
                     room."
                        .to_owned(),
                ));
            } else if key == saved::KEY {
                self.desk.tidy(context);
            }
            return;
        }
        if let Some(copy) = &mut self.copy {
            if copy.on_save(context, key, &result) {
                if self.route == Route::Copy {
                    self.show(context);
                }
                return;
            }
        }
        let outcome = self.desk.on_save(context, key, &result);
        self.settle(context, outcome);
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if self.fetching.as_ref().is_some_and(|(id, _)| id == name) {
            self.fetched(context, &result);
            return;
        }
        if let Some(copy) = &mut self.copy {
            if copy.on_shelf(context, name, &result) {
                if self.route == Route::Copy {
                    self.show(context);
                }
                return;
            }
        }
        let outcome = self.desk.on_shelf(
            context,
            name,
            &result,
            &self.saved.shelf,
            self.faces.as_ref().map(|faces| &faces.text),
        );
        self.settle(context, outcome);
    }
}

impl Known {
    fn words_read(&mut self, result: StoreResult) {
        self.shelf.loaded = true;
        let words = match result {
            StoreResult::Loaded { value: None, .. } => Some(Words::default()),
            StoreResult::Loaded {
                value: Some(bytes), ..
            } => Words::decode(&bytes),
            _ => None,
        };
        self.shelf.keeps = words.is_some();
        self.shelf.words = words.unwrap_or_default();
        if !self.shelf.keeps {
            self.notice = Some((
                BannerLevel::Attention,
                format!(
                    "The words in {} could not be read, and new ones are not being saved. Close \
                     Known Words and open it again.",
                    language::within(&self.shelf.language)
                ),
            ));
        }
    }

    /// Takes the next piece of a text from the shelf.
    fn fetched(&mut self, context: &mut Context, result: &StoreResult) {
        let Some((id, mut download)) = self.fetching.take() else {
            return;
        };
        match download.advance(context, result) {
            ShelfProgress::Done => match String::from_utf8(download.take()) {
                Ok(text) => self.opened(context, &id, Cow::Owned(text)),
                Err(_) => {
                    self.not_opened(&id, "The copy on the reader is damaged. Send it again.");
                }
            },
            ShelfProgress::Failed(_) => {
                self.not_opened(&id, "Its file could not be read. Send it again.");
            }
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                self.fetching = Some((id, download));
                return;
            }
        }
        self.show(context);
    }

    /// What the words of the open page come to.
    fn counts(&self) -> Counts {
        self.open
            .as_ref()
            .map(|open| open.counts(&self.shelf.words))
            .unwrap_or_default()
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("knownwords", Known::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-knownwords: {error}");
            ExitCode::FAILURE
        }
    }
}
