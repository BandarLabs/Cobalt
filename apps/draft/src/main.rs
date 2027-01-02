//! Draft: a page to write on.
//!
//! The page is the whole panel. There is no bar on it until the top of the
//! panel is touched, no count that moves while a sentence is being typed,
//! and nothing to name or save. The paragraph being written is set in full
//! ink and the ones before it step back to grey, so the eye rests where the
//! words are arriving.
//!
//! It is written on with a keyboard connected over Bluetooth, or with the
//! keys the platform draws, which can be put away. It works upright or with
//! the reader on its side: a reader that can tell which way up it is turns
//! the page by being turned, and one that cannot has a switch in the menu.
//! What is written is kept as it is typed, and a draft is copied to a
//! computer from its menu.

mod keyboards;
mod layout;
mod library;
mod manuscript;
mod pages;
mod shelf;

use keyboards::Keyboards;
use kobo_json::{ObjectBuilder, Value};
use kobo_sdk::clock::{Clock, SystemClock};
use kobo_sdk::exports::{Export, Format};
use kobo_sdk::keyboard::{Keyboard, Pressed, TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, DeviceRequest, DeviceResult, Glyph, Key, KeyPress,
    KoboApp, LandscapeTurn, Orientation, ParagraphPresentation, Position, RichTextSpan, Screen,
    ScreenBuilder, StoreResult, TaskId, TaskOutcome, TextPresentation, TextScale,
};
use kobo_state::record::{self, Schema};
use kobo_state::writing::{Books, BOOKS_KEY};
use library::{Naming, NEW_BOOK};
use manuscript::{Edit, Manuscript};
use pages::{Page, Pages};
use shelf::{piece_key, Saver, Shelf, LIST_KEY};
use std::collections::BTreeSet;

const APP: &str = "draft";
const SETTINGS_KEY: &str = "settings";

/// The mark that stands where the next character will go.
///
/// A solid bar as tall as a capital, drawn as a character at the end of the
/// paragraph so that it is set and wrapped with the words and arrives in the
/// same refresh as the letter before it. It never blinks: on this panel a
/// blink is a refresh, twice a second, for as long as nobody is typing.
const CARET: char = '\u{258e}';

const NEW: &str = "new";
const LIST_MORE: &str = "list-more";
const PAGE_MORE: &str = "page-more";
const KEYS: &str = "keys";
const TURN: &str = "turn";
const OTHER_WAY: &str = "other-way";
const LARGER: &str = "larger";
const SMALLER: &str = "smaller";
const KEYBOARD: &str = "keyboard";
const COPY: &str = "copy";
const DELETE: &str = "delete";
const DELETE_YES: &str = "delete-yes";
const DELETE_NO: &str = "delete-no";
const EARLIER: &str = "earlier";
const LATER: &str = "later";
const LIST_EARLIER: &str = "list-earlier";
const LIST_LATER: &str = "list-later";
const SAVE_AGAIN: &str = "save-again";
const COPY_CONFIRM: &str = "export-confirm";
const COPY_RETRY: &str = "export-retry";
/// What the keys drawn on the panel call the key that ends a paragraph.
const ENTER: &str = "Enter";

/// What the writer chose, kept between sessions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Settings {
    layout: layout::Layout,
    /// Whether the keys are drawn on the panel.
    keys: bool,
    /// Whether the reader is on its side.
    sideways: bool,
    /// Whether a sideways page lies the other way from the quarter turn
    /// clockwise it is given by default, for a stand or case that holds the
    /// reader on its other side. Only asked for on a reader that cannot tell
    /// which way it is held.
    other_side: bool,
    /// The size the page is set at, when the writer chose one. A page read
    /// from a keyboard's length away wants larger type than a book held in
    /// the hand, so the page has a size of its own.
    size: Option<TextScale>,
    /// The draft that was open when the application was last left, so the
    /// cover can be closed on a sentence and opened on the same one.
    open: Option<u32>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            // Shown until a key arrives from a real keyboard, because a
            // blank page with no keys and no keyboard is a dead end.
            layout: layout::US,
            keys: true,
            sideways: false,
            other_side: false,
            size: None,
            open: None,
        }
    }
}

impl Settings {
    fn schema() -> Schema {
        Schema::new("draft.settings", 1, 1024).expect("fixed settings schema")
    }

    fn encode(self) -> Vec<u8> {
        let mut record = ObjectBuilder::new()
            .set("keys", self.keys)
            .set("sideways", self.sideways)
            .set("other_side", self.other_side);
        if self.layout != layout::US {
            record = record.set("layout", self.layout.id);
        }
        if let Some(open) = self.open {
            record = record.set("open", open.to_string());
        }
        if let Some(size) = self.size {
            record = record.set("size", size.percent().to_string());
        }
        Self::schema().encode(&record.build()).unwrap_or_default()
    }

    /// Settings that cannot be read are the settings of a first run. Nothing
    /// here is worth refusing to start over.
    fn restore(bytes: Option<&[u8]>) -> Self {
        let Ok(Some(restored)) =
            Self::schema().restore(bytes, |_, _| Err(record::Error::MigrationUnavailable))
        else {
            return Self::default();
        };
        let flag = |key: &str| restored.payload.get(key).and_then(Value::as_bool);
        let defaults = Self::default();
        Self {
            layout: restored
                .payload
                .get("layout")
                .and_then(Value::as_str)
                .and_then(layout::by_id)
                .unwrap_or(layout::US),
            keys: flag("keys").unwrap_or(defaults.keys),
            sideways: flag("sideways").unwrap_or(defaults.sideways),
            other_side: flag("other_side").unwrap_or(defaults.other_side),
            // Kept as the percentage it sets type at, which says what was
            // chosen whatever the steps are called in a later release.
            size: restored
                .payload
                .get("size")
                .and_then(Value::as_str)
                .and_then(|size| size.parse::<i32>().ok())
                .and_then(|percent| {
                    TextScale::STEPS
                        .into_iter()
                        .find(|step| step.percent() == percent)
                }),
            open: restored
                .payload
                .get("open")
                .and_then(Value::as_str)
                .and_then(|open| open.parse().ok()),
        }
    }
}

/// Which screen is on the panel.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    /// Waiting for the store to say what is on the reader.
    #[default]
    Starting,
    Drafts,
    /// Waiting for the pieces of one draft.
    Opening,
    Page,
    Keyboards,
    Copy,
    /// Something saved here could not be read, and is being left alone.
    Unreadable,
}

/// Which menu is open, if one is.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Menu {
    #[default]
    Closed,
    List,
    New,
    Page,
    Row(u32),
}

/// The draft on the page.
#[derive(Debug)]
struct Writing {
    id: u32,
    words: Manuscript,
    pages: Pages,
    /// The page on the panel. The last one, except while reading back.
    shown: usize,
    /// The last page as it was last set, so drawing it again costs nothing.
    last: Page,
    /// How many pieces of this draft the store has been given.
    staged: usize,
    /// Whether the list of drafts has been saved with this draft in it.
    listed: bool,
}

/// A draft whose pieces are on their way from the store.
#[derive(Debug)]
struct Opening {
    id: u32,
    expected: usize,
    pieces: Vec<String>,
    /// Whether it is being opened to be copied to a computer.
    to_copy: bool,
}

// The four startup reads can complete independently and in any order.
#[allow(clippy::struct_excessive_bools)]
struct Draft {
    view: View,
    /// The screen Back returns to from the keyboards and from a copy.
    behind: View,
    settings: Settings,
    shelf: Shelf,
    linked_id: Option<u32>,
    books: Books,
    books_read: bool,
    books_damaged: bool,
    book: Option<usize>,
    moving: Option<u32>,
    /// Every key in the store: as it listed them, and as changed since.
    keys: BTreeSet<String>,
    settings_read: bool,
    list_read: bool,
    keys_read: bool,
    saver: Saver,
    /// A bounded wait also saves unfinished words when the writer pauses.
    checkpoint: Option<TaskId>,
    writing: Option<Writing>,
    opening: Option<Opening>,
    keyboard: Keyboard,
    menu: Menu,
    deleting: Option<u32>,
    /// The draft being given a name, while the field for it is open.
    renaming: Option<Naming>,
    name_entry: TextEntry,
    list_page: usize,
    selected_row: Option<u32>,
    keyboards: Keyboards,
    composer: layout::Composer,
    title_keys: Option<Keyboard>,
    copy: Option<Export>,
    /// One line said over the list of drafts, about the last thing asked.
    notice: Option<String>,
    /// Why nothing is being shown, when a record could not be read.
    unreadable: &'static str,
    /// How the reader is held, once it has said. A reader that has said
    /// turns the page itself, so the switch that does it by hand is left
    /// out of the menus; one that never says keeps the switch.
    held: Option<Orientation>,
    clock: SystemClock,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            view: View::default(),
            behind: View::Drafts,
            settings: Settings::default(),
            shelf: Shelf::default(),
            linked_id: None,
            books: Books::default(),
            books_read: false,
            books_damaged: false,
            book: None,
            moving: None,
            keys: BTreeSet::new(),
            settings_read: false,
            list_read: false,
            keys_read: false,
            saver: Saver::default(),
            checkpoint: None,
            writing: None,
            opening: None,
            keyboard: Keyboard::new(),
            menu: Menu::default(),
            deleting: None,
            renaming: None,
            name_entry: TextEntry::new(),
            list_page: 0,
            selected_row: None,
            keyboards: Keyboards::default(),
            composer: layout::Composer::default(),
            title_keys: None,
            copy: None,
            notice: None,
            unreadable: "",
            held: None,
            clock: SystemClock::reader(),
        }
    }
}

/// What is said when one draft cannot be read.
const STORE_UNREADABLE: &str =
    "Draft could not read storage. Reopen Draft to try again. Your writing was left in place.";
const DRAFT_UNREADABLE: &str = "This draft could not be read. It has been left as it is.";
/// What is said when the list of drafts was written by a later release.
const LIST_TOO_NEW: &str = "Update Draft to open the drafts on this reader.";

/// `count` with its thousands set apart, as a word count is written.
fn grouped(count: usize) -> String {
    let digits = count.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

fn word_count(count: usize) -> String {
    if count == 1 {
        "1 word".to_owned()
    } else {
        format!("{} words", grouped(count))
    }
}

/// The paragraphs of `words` as the page sets them: the finished ones, and
/// the one being written with the caret standing at its end.
fn with_caret(words: &Manuscript) -> (Vec<&str>, String) {
    let (last, finished) = words
        .paragraphs()
        .split_last()
        .map_or((String::new(), &[][..]), |(last, finished)| {
            (last.clone(), finished)
        });
    let mut written = last;
    written.push(CARET);
    (finished.iter().map(String::as_str).collect(), written)
}

impl Draft {
    const fn orientation(&self) -> Orientation {
        if self.settings.sideways {
            Orientation::Landscape
        } else {
            Orientation::Portrait
        }
    }

    const fn sideways_turn(&self) -> LandscapeTurn {
        if self.settings.other_side {
            LandscapeTurn::CounterClockwise
        } else {
            LandscapeTurn::Clockwise
        }
    }

    /// What the draft with `id` is called: the name the writer gave it, or
    /// else its first line, as `first_line` says it now.
    fn called(&self, id: u32, first_line: String) -> String {
        if let Some(title) = self.chapter_title(id) {
            return title;
        }
        self.shelf
            .get(id)
            .and_then(|entry| entry.name.clone())
            .unwrap_or(first_line)
    }

    fn now(&self) -> u64 {
        self.clock.now().map_or(0, |now| now.unix_millis)
    }

    fn stage_settings(&mut self) {
        self.saver.put(SETTINGS_KEY, self.settings.encode());
    }

    /// What stands under the words: the keys, or the one quiet line.
    fn foot(&self, screen: ScreenBuilder, line: &str) -> ScreenBuilder {
        if self.settings.keys {
            screen.keyboard(&self.keyboard, ENTER)
        } else {
            screen.fill().secondary(line)
        }
    }

    /// Something that sets paragraphs into pages for the page as it is now:
    /// this way up, with these things at its foot.
    fn setter(&self, context: &Context) -> impl pages::Setter {
        let measuring = context.measuring(self.orientation());
        // The line's words do not change its height, so any will do.
        let foot = self.foot(ScreenBuilder::new(APP), "0 words").build();
        let size = self.settings.size;
        let panel_keys = self.settings.keys;
        move |paragraphs: &[(u32, &str)]| {
            if panel_keys {
                measuring.paginate_page(paragraphs, Some(&foot), size)
            } else {
                pages::typewriter(paragraphs, measuring.metrics(), size)
            }
        }
    }

    /// Sets the whole draft again, after the page changed shape.
    fn lay_out(&mut self, context: &Context) {
        let setter = self.setter(context);
        let Some(writing) = self.writing.as_mut() else {
            return;
        };
        let (mut paragraphs, last) = with_caret(&writing.words);
        paragraphs.push(&last);
        writing.last = writing.pages.lay_out(&paragraphs, &setter);
        writing.shown = writing.pages.count() - 1;
    }

    /// Follows a key at the end of the draft: sets the last pages again,
    /// saves at the end of a word, and draws the page.
    fn edited(&mut self, context: &mut Context, edit: Edit, word_ended: bool) {
        let setter = self.setter(context);
        let Some(writing) = self.writing.as_mut() else {
            return;
        };
        let reading_back = writing.shown + 1 != writing.pages.count();
        if edit == Edit::Nothing && !reading_back {
            return;
        }
        let (mut paragraphs, last) = with_caret(&writing.words);
        paragraphs.push(&last);
        writing.last = writing.pages.follow(&paragraphs, &setter);
        // A key pressed while reading back is a key pressed to write, so
        // the page being written comes back.
        writing.shown = writing.pages.count() - 1;
        if edit == Edit::Paragraph || (edit == Edit::Typed && word_ended) {
            self.save_point(context, edit == Edit::Paragraph);
        } else if edit == Edit::Typed && self.checkpoint.is_none() {
            self.checkpoint = context.spawn(kobo_sdk::Task::Sleep { seconds: 2 });
            if self.checkpoint.is_none() {
                self.save_point(context, false);
            }
        }
        self.show(context);
    }

    /// Hands the store everything written since the last time.
    ///
    /// Called at the end of a word rather than on every key, so a sentence
    /// costs the storage a handful of writes, and whenever the page is left.
    /// `describe` also brings the list of drafts up to date, which is done
    /// at the end of a paragraph and on leaving.
    fn save_point(&mut self, context: &mut Context, describe: bool) {
        let now = self.now();
        let Some(writing) = self.writing.as_mut() else {
            return;
        };
        // A page nothing was ever written on is not a draft yet.
        if writing.words.is_blank() && writing.staged == 0 {
            return;
        }
        let pieces = writing.words.pieces();
        for gone in pieces..writing.staged {
            let key = piece_key(writing.id, gone);
            self.keys.remove(&key);
            self.saver.retire(key);
        }
        let first_changed = writing.staged.saturating_sub(1).min(pieces - 1);
        for piece in first_changed..pieces {
            let key = piece_key(writing.id, piece);
            self.saver.put(
                &key,
                writing.words.piece(piece).unwrap_or_default().into_bytes(),
            );
            self.keys.insert(key);
        }
        let resized = pieces != writing.staged;
        writing.staged = pieces;
        if describe || !writing.listed || resized {
            let changed = self.shelf.describe(
                writing.id,
                writing.words.title(),
                writing.words.words(),
                now,
            );
            let pieces_changed = self.shelf.note_pieces(writing.id, pieces);
            if changed || !writing.listed || pieces_changed {
                self.saver.put_index(LIST_KEY, self.shelf.encode());
                writing.listed = true;
            }
        }
        self.saver.flush(context);
    }

    /// Whether another draft can be started.
    fn has_room(&self) -> bool {
        self.shelf.can_add()
            && self
                .keys
                .iter()
                .filter(|key| shelf::piece_of(key).is_some())
                .count()
                < shelf::MAX_PIECES
    }

    fn new_draft(&mut self, context: &mut Context) {
        if !self.has_room() {
            self.notice = Some(
                "There is no room for another draft. Copy drafts to your computer, then delete some."
                    .to_owned(),
            );
            self.view = View::Drafts;
            self.menu = Menu::Closed;
            self.show(context);
            return;
        }
        let id = self.shelf.add(self.now());
        self.begin_writing(context, id, Manuscript::default(), 0, false);
        self.show(context);
    }

    /// Puts a draft on the page, ready to be drawn.
    fn begin_writing(
        &mut self,
        context: &mut Context,
        id: u32,
        words: Manuscript,
        staged: usize,
        listed: bool,
    ) {
        self.book = self.books.containing(id);
        self.writing = Some(Writing {
            id,
            words,
            pages: Pages::default(),
            shown: 0,
            last: Page::new(),
            staged,
            listed,
        });
        self.view = View::Page;
        self.menu = Menu::Closed;
        self.notice = None;
        self.settings.open = Some(id);
        self.stage_settings();
        self.saver.flush(context);
        self.lay_out(context);
    }

    /// Asks the store for the pieces of a draft.
    fn open(&mut self, context: &mut Context, id: u32, to_copy: bool) {
        let keys = self.keys.iter().cloned().collect::<Vec<_>>();
        let expected = shelf::pieces_of(id, &keys);
        if expected > kobo_sdk::MAX_STORE_KEYS || !self.shelf.complete(id, expected) {
            self.could_not_open(context);
            return;
        }
        self.opening = Some(Opening {
            id,
            expected,
            pieces: Vec::with_capacity(expected),
            to_copy,
        });
        self.menu = Menu::Closed;
        if expected == 0 {
            self.finish_opening(context);
            return;
        }
        for piece in 0..expected {
            context.store().load(piece_key(id, piece));
        }
        self.view = View::Opening;
        self.show(context);
    }

    fn piece_loaded(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let Some(opening) = self.opening.as_mut() else {
            return;
        };
        if key != piece_key(opening.id, opening.pieces.len()) {
            return;
        }
        // A piece that is missing, refused or not text is a draft with a
        // hole in it. It is left exactly as it is, and nothing is written
        // over it.
        //
        // Words the store has not taken yet are kept by the saver, and are
        // newer than anything it can send back. A piece written for the
        // first time and refused is not in the store at all.
        let text = match (self.saver.unsaved(key), result) {
            (Some(held), _) => String::from_utf8(held.to_vec()).ok(),
            (
                None,
                StoreResult::Loaded {
                    value: Some(bytes), ..
                },
            ) => String::from_utf8(bytes).ok(),
            _ => None,
        };
        let Some(text) = text.filter(|piece| piece.ends_with('\n') && !piece.contains('\0')) else {
            self.could_not_open(context);
            return;
        };
        opening.pieces.push(text);
        if opening.pieces.len() == opening.expected {
            self.finish_opening(context);
        }
    }

    fn could_not_open(&mut self, context: &mut Context) {
        self.opening = None;
        self.settings.open = None;
        self.stage_settings();
        self.saver.flush(context);
        self.unreadable = DRAFT_UNREADABLE;
        self.view = View::Unreadable;
        self.show(context);
    }

    fn finish_opening(&mut self, context: &mut Context) {
        let Some(opening) = self.opening.take() else {
            return;
        };
        let words = Manuscript::from_pieces(&opening.pieces);
        let staged = opening.pieces.len();
        for (piece, text) in opening.pieces.into_iter().enumerate() {
            self.saver
                .loaded(&piece_key(opening.id, piece), text.into_bytes());
        }
        if words.is_blank() && self.shelf.get(opening.id).is_some_and(|e| e.words > 0) {
            self.could_not_open(context);
            return;
        }
        // Recover a save interrupted after the text landed but before
        // the index did. Only trust pieces after reading and validating
        // the entire draft. Legacy lists have no stored piece count.
        let entry = self.shelf.get(opening.id);
        let listed = entry.is_some();
        let recovered = entry.is_some_and(|e| {
            (e.pieces != 0 && staged > e.pieces) || (e.words == 0 && !words.is_blank())
        });
        self.begin_writing(context, opening.id, words, staged, listed);
        if recovered {
            self.save_point(context, true);
        }
        if opening.to_copy {
            self.copy(context, View::Drafts);
        } else {
            self.show(context);
        }
    }

    /// Leaves the page for the list of drafts.
    fn close_page(&mut self, context: &mut Context) {
        self.composer.clear();
        self.save_point(context, true);
        if let Some(writing) = self.writing.take() {
            if writing.words.is_blank() && self.book.is_none() {
                // Nothing on it, so nothing to keep and nothing to list. A
                // page that never reached the store leaves no trace there.
                if writing.listed || writing.staged > 0 {
                    self.remove(context, writing.id);
                } else {
                    self.shelf.remove(writing.id);
                }
            }
        }
        self.settings.open = None;
        self.stage_settings();
        self.saver.flush(context);
        self.saver
            .release_settled(&[LIST_KEY, SETTINGS_KEY, BOOKS_KEY]);
        self.view = View::Drafts;
        self.menu = Menu::Closed;
        self.list_page = 0;
    }

    /// Removes a draft and every piece of it.
    fn remove(&mut self, context: &mut Context, id: u32) {
        let pieces = self
            .keys
            .iter()
            .filter(|key| shelf::piece_of(key).is_some_and(|(draft, _)| draft == id))
            .cloned()
            .collect::<Vec<_>>();
        for key in pieces {
            self.saver.forget(&key, context);
            self.keys.remove(&key);
        }
        if self.shelf.get(id).is_some() {
            self.detach(id);
            self.shelf.remove(id);
            self.saver.put_index(LIST_KEY, self.shelf.encode());
        }
        self.saver.flush(context);
    }

    /// Decides what to open on, once the store has said what is here.
    fn begin(&mut self, context: &mut Context) {
        if !(self.settings_read && self.list_read && self.keys_read && self.books_read)
            || self.view != View::Starting
        {
            return;
        }
        if !self.unreadable.is_empty() {
            self.view = View::Unreadable;
            self.show(context);
            return;
        }
        let keys = self.keys.iter().cloned().collect::<Vec<_>>();
        let recovered = self.shelf.reconcile(&keys);
        self.books.reconcile(&mut self.shelf);
        if recovered {
            self.saver.put_index(LIST_KEY, self.shelf.encode());
            self.saver.flush(context);
        }
        // A reader that has already said how it is held is believed over
        // what was chosen last time.
        if let Some(held) = self.held {
            self.settings.sideways = held == Orientation::Landscape;
        }
        if self.settings.sideways {
            // A reader that says how it is held turns the page by that.
            if self.held.is_none() && self.settings.other_side {
                context.turn_sideways(self.sideways_turn());
            }
            context.set_orientation(Orientation::Landscape);
        }
        match self
            .linked_id
            .take()
            .filter(|id| self.shelf.get(*id).is_some())
            .or_else(|| {
                self.settings
                    .open
                    .filter(|id| self.shelf.get(*id).is_some())
            }) {
            Some(id) => {
                self.book = self.books.containing(id);
                self.open(context, id, false);
            }
            // Nothing written yet, so the first thing shown is a page.
            None if self.shelf.is_empty() && !self.books_damaged => self.new_draft(context),
            None => {
                self.view = View::Drafts;
                self.show(context);
            }
        }
    }

    /// Starts offering the draft on the page to the computer. `from` is
    /// where Back goes afterwards.
    fn copy(&mut self, context: &mut Context, from: View) {
        // Saved first, so the copy and the reader agree.
        self.composer.clear();
        self.save_point(context, true);
        self.menu = Menu::Closed;
        let Some(writing) = self.writing.as_ref() else {
            return;
        };
        // An empty page has nothing to copy, and the menu simply closes.
        if let Ok(copy) = Export::new(
            &self.called(writing.id, writing.words.title()),
            Format::Text,
            writing.words.text().into_bytes(),
        ) {
            self.copy = Some(copy);
            self.behind = from;
            self.view = View::Copy;
            if from == View::Drafts {
                // Opened only to be copied, so it is put away again.
                self.writing = None;
                self.settings.open = None;
                self.stage_settings();
                self.saver.flush(context);
            }
        }
        self.show(context);
    }

    fn turn(&mut self, context: &mut Context) {
        self.turn_to(context, !self.settings.sideways);
    }

    /// Lays the sideways page the other way round, for a stand or case that
    /// holds the reader on its other side, and remembers it.
    fn turn_other_way(&mut self, context: &mut Context) {
        self.settings.other_side = !self.settings.other_side;
        context.turn_sideways(self.sideways_turn());
        // Asked again so the page is drawn the new way now.
        context.set_orientation(self.orientation());
        self.stage_settings();
        self.saver.flush(context);
        self.menu = Menu::Closed;
        self.show(context);
    }

    /// Sets everything for the reader upright or on its side, and
    /// remembers it.
    fn turn_to(&mut self, context: &mut Context, sideways: bool) {
        self.settings.sideways = sideways;
        if sideways && self.held.is_none() && self.settings.other_side {
            context.turn_sideways(self.sideways_turn());
        }
        context.set_orientation(self.orientation());
        self.stage_settings();
        self.saver.flush(context);
        self.menu = Menu::Closed;
        self.lay_out(context);
        self.show(context);
    }

    /// Sets the page one step larger or smaller.
    ///
    /// The menu stays open, so the size can be walked to with one finger
    /// resting where it is, and the page behind it shows each step.
    fn resize(&mut self, context: &mut Context, larger: bool) {
        let now = self.settings.size.unwrap_or(context.metrics().text_scale);
        let steps = TextScale::STEPS;
        let at = steps.iter().position(|step| *step == now).unwrap_or(0);
        let to = if larger {
            (at + 1).min(steps.len() - 1)
        } else {
            at.saturating_sub(1)
        };
        if to == at && self.settings.size.is_some() {
            return;
        }
        self.settings.size = Some(steps[to]);
        self.stage_settings();
        self.saver.flush(context);
        self.lay_out(context);
        self.show(context);
    }

    /// The switches that turn the page by hand, for a menu to offer: upright
    /// or sideways, and once sideways, the other way round.
    ///
    /// Nothing on a reader that has said how it is held. It turns the page
    /// by being turned, and a switch that the next tilt would undo is a
    /// switch that does not work.
    fn turn_items(&self) -> Vec<(&'static str, &'static str)> {
        match (self.held, self.settings.sideways) {
            (Some(_), _) => Vec::new(),
            (None, false) => vec![(TURN, "Turn sideways")],
            (None, true) => vec![(TURN, "Turn upright"), (OTHER_WAY, "Turn the other way")],
        }
    }

    fn show(&self, context: &mut Context) {
        let measuring = context.measuring(self.orientation());
        let screen = match self.view {
            View::Starting | View::Opening => ScreenBuilder::new(APP).top_bar("Draft").build(),
            View::Drafts if self.renaming.is_some() => self.naming_screen(),
            View::Drafts => self.drafts(&measuring),
            View::Page => self.page(context),
            View::Keyboards => self.keyboards.screen(&measuring, self.settings.layout),
            View::Copy => self
                .copy
                .as_ref()
                .map_or_else(|| self.drafts(&measuring), Export::screen),
            View::Unreadable => ScreenBuilder::new(APP)
                .top_bar("Draft")
                .text(self.unreadable)
                .build()
                // One draft that will not open has a list to go back to.
                // A list that will not open has only the way out.
                .with_own_back(self.unreadable == DRAFT_UNREADABLE),
        };
        context.set_screen(screen);
    }

    /// Adds the question asked before a draft is deleted, when one is being.
    fn confirming(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let Some(id) = self.deleting else {
            return screen;
        };
        let title = self
            .writing
            .as_ref()
            .filter(|writing| writing.id == id)
            .map(|writing| self.called(id, writing.words.title()))
            .or_else(|| self.shelf.get(id).map(|entry| entry.shown().to_owned()))
            .unwrap_or_default();
        screen.confirm_loss(
            if self.book.is_some() {
                "Delete this chapter?"
            } else {
                "Delete this draft?"
            },
            title,
            (DELETE_YES, "Delete"),
            (DELETE_NO, "Keep"),
        )
    }

    fn page(&self, context: &Context) -> Screen {
        let Some(writing) = self.writing.as_ref() else {
            return ScreenBuilder::new(APP).top_bar("Draft").build();
        };
        // Words that did not reach storage are said in place of the page,
        // because nothing else on it matters more and a line at its foot
        // could be typed straight past.
        if self.saver.failure().is_some() {
            return ScreenBuilder::new(APP)
                .top_bar("Not saved")
                .error_state(
                    "The last words could not be saved. They are kept while Draft stays open.",
                )
                .primary_button(SAVE_AGAIN, "Try again")
                .build()
                .with_own_back(true);
        }
        let pages = writing.pages.count();
        let at_the_end = writing.shown + 1 == pages;
        let shown = if at_the_end {
            writing.last.clone()
        } else {
            let setter = self.setter(context);
            let (mut paragraphs, last) = with_caret(&writing.words);
            paragraphs.push(&last);
            writing.pages.page(writing.shown, &paragraphs, &setter)
        };
        let current = writing.words.paragraphs().len() - 1;
        let mut screen = ScreenBuilder::new(APP)
            .top_bar(self.called(writing.id, writing.words.title()))
            .top_bar_action(
                KEYS,
                if self.settings.keys {
                    "Hide keys"
                } else {
                    "Show keys"
                },
            )
            .top_bar_overflow(
                PAGE_MORE,
                self.menu == Menu::Page,
                self.turn_items().into_iter().chain([
                    (LARGER, "Larger text"),
                    (SMALLER, "Smaller text"),
                    (KEYBOARD, "Bluetooth keyboard"),
                    (COPY, "Copy to computer"),
                    (
                        DELETE,
                        if self.book.is_some() {
                            "Delete chapter"
                        } else {
                            "Delete draft"
                        },
                    ),
                ]),
            );
        let dim = TextPresentation {
            muted: true,
            ..TextPresentation::default()
        };
        let dimmed = |text: &str| {
            vec![RichTextSpan {
                start: 0,
                end: text.len(),
                presentation: dim,
            }]
        };
        for (paragraph, text) in shown {
            // Only on the page being written. A page turned back to is read,
            // and reading is done in full ink.
            let spans = if at_the_end && paragraph != current {
                dimmed(&text)
            } else {
                Vec::new()
            };
            screen = screen.rich_text(text, spans, ParagraphPresentation::PLAIN);
        }
        if writing.words.is_blank() {
            let hint = self
                .chapter_title(writing.id)
                .unwrap_or_else(|| "Touch the top of the page for the menu.".into());
            screen = screen.rich_text(hint.as_str(), dimmed(&hint), ParagraphPresentation::PLAIN);
            if self.book.is_none() && !self.books_damaged && !writing.listed {
                screen = screen.inline_action(NEW_BOOK, "New book");
            }
        }
        let line = if at_the_end {
            word_count(writing.words.words())
        } else {
            format!("Page {} of {pages}", writing.shown + 1)
        };
        screen = self.foot(screen, &line);
        if pages > 1 {
            screen = screen.page_turns(EARLIER, LATER);
        }
        self.confirming(screen)
            .build()
            .with_reading(true)
            .with_auto_hidden_top_bar(true)
            .with_text_scale(self.settings.size)
            .with_own_back(true)
    }

    /// Turns the page being read back.
    fn turn_page(&mut self, context: &mut Context, forward: bool) {
        let Some(writing) = self.writing.as_mut() else {
            return;
        };
        let last = writing.pages.count() - 1;
        let to = if forward {
            (writing.shown + 1).min(last)
        } else {
            writing.shown.saturating_sub(1)
        };
        if to == writing.shown {
            return;
        }
        writing.shown = to;
        self.show(context);
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one arm for each thing the page can be asked to do"
    )]
    fn page_action(&mut self, context: &mut Context, action: ActionId) {
        if self.saver.failure().is_some() {
            if action == action_id(SAVE_AGAIN) {
                self.saver.retry(context);
            } else if action == ActionId::BACK {
                self.close_page(context);
            }
            self.show(context);
            return;
        }
        if self.deleting.is_some() {
            if action == action_id(DELETE_YES) {
                self.deleting = None;
                if let Some(writing) = self.writing.take() {
                    self.remove(context, writing.id);
                }
                self.close_page(context);
            } else if action == action_id(DELETE_NO) || action == ActionId::BACK {
                self.deleting = None;
            }
            self.show(context);
            return;
        }
        if action == ActionId::BACK {
            if self.menu == Menu::Closed {
                self.close_page(context);
            } else {
                self.menu = Menu::Closed;
            }
            self.show(context);
        } else if action == action_id(NEW_BOOK)
            && self
                .writing
                .as_ref()
                .is_some_and(|w| w.words.is_blank() && !w.listed)
            && !self.books_damaged
        {
            self.start_book_here(context);
        } else if action == action_id(PAGE_MORE) {
            self.menu = if self.menu == Menu::Page {
                Menu::Closed
            } else {
                Menu::Page
            };
            self.show(context);
        } else if action == action_id(KEYS) {
            self.settings.keys = !self.settings.keys;
            self.stage_settings();
            self.saver.flush(context);
            self.menu = Menu::Closed;
            self.lay_out(context);
            self.show(context);
        } else if action == action_id(TURN) {
            self.turn(context);
        } else if action == action_id(OTHER_WAY) {
            self.turn_other_way(context);
        } else if action == action_id(LARGER) {
            self.resize(context, true);
        } else if action == action_id(SMALLER) {
            self.resize(context, false);
        } else if action == action_id(KEYBOARD) {
            self.composer.clear();
            self.save_point(context, true);
            self.menu = Menu::Closed;
            self.behind = View::Page;
            self.view = View::Keyboards;
            self.keyboards.open(context);
            self.show(context);
        } else if action == action_id(COPY) {
            self.copy(context, View::Page);
        } else if action == action_id(DELETE) {
            self.menu = Menu::Closed;
            self.deleting = self.writing.as_ref().map(|writing| writing.id);
            self.show(context);
        } else if action == action_id(EARLIER) {
            self.turn_page(context, false);
        } else if action == action_id(LATER) {
            self.turn_page(context, true);
        } else {
            match self.keyboard.press(action) {
                Some(Pressed::Submitted) => {
                    let edit = self
                        .writing
                        .as_mut()
                        .map_or(Edit::Nothing, |writing| writing.words.new_paragraph());
                    self.edited(context, edit, true);
                }
                Some(Pressed::Edited) => {
                    // The keyboard collects what is typed on it, and this
                    // page takes each key as it comes. A key that edited and
                    // left nothing to take was the one that rubs out.
                    let typed = self.keyboard.take();
                    if typed.is_empty() {
                        self.erase(context, false);
                    } else {
                        self.type_text(context, &typed);
                    }
                }
                // The labels on the keys changed, so they are drawn again.
                Some(Pressed::Shifted) => self.show(context),
                None => {}
            }
        }
    }

    fn hide_panel_keys(&mut self, context: &mut Context) {
        if self.settings.keys {
            self.settings.keys = false;
            self.stage_settings();
            self.saver.flush(context);
            self.lay_out(context);
        }
    }

    fn type_text(&mut self, context: &mut Context, typed: &str) {
        let Some(writing) = self.writing.as_mut() else {
            return;
        };
        let mut edit = Edit::Nothing;
        for character in typed.chars() {
            match writing.words.type_character(character) {
                Edit::Nothing => {}
                Edit::Typed if edit == Edit::Paragraph => {}
                changed => edit = changed,
            }
        }
        // A sentence can end without a following space or time for the next checkpoint.
        let word_ended = typed.chars().last().is_some_and(|c| {
            c.is_whitespace() || matches!(c, '.' | '!' | '?' | '…' | '。' | '！' | '？')
        });
        self.edited(context, edit, word_ended);
    }

    /// Takes back a character, or a whole word.
    fn erase(&mut self, context: &mut Context, word: bool) {
        let Some(writing) = self.writing.as_mut() else {
            return;
        };
        let edit = if word {
            writing.words.erase_word()
        } else {
            writing.words.erase()
        };
        // Saved once a word is gone rather than at every letter of it, the
        // way typing one is.
        let word_gone = writing
            .words
            .paragraphs()
            .last()
            .is_none_or(|last| last.is_empty() || last.ends_with(char::is_whitespace));
        self.edited(context, edit, word_gone);
    }

    /// Gives a draft the name the writer typed, cut to the length a title
    /// from a first line is cut to. A name that is the draft's first line
    /// again is no name of its own, so the draft goes on following that
    /// line as it changes.
    fn rename(&mut self, context: &mut Context, id: u32, typed: &str) {
        let name = manuscript::title_of(&typed.split_whitespace().collect::<Vec<_>>().join(" "));
        let first_line = self.shelf.get(id).map(|entry| entry.title.clone());
        let name = (self.book.is_some() || Some(&name) != first_line.as_ref()).then_some(name);
        if self.shelf.rename(id, name) {
            self.saver.put_index(LIST_KEY, self.shelf.encode());
            self.saver.flush(context);
        }
    }

    fn row_action(&self, action: ActionId) -> Option<(u32, &'static str)> {
        let ids = self
            .shelf
            .newest_first()
            .iter()
            .filter(|entry| {
                self.moving.is_none()
                    && (self.books.containing(entry.id) == self.book
                        || (self.book.is_none()
                            && action == action_id(&format!("menu-{}", entry.id))))
            })
            .map(|entry| entry.id)
            .collect::<Vec<_>>();
        ids.into_iter().find_map(|id| {
            ["open", "menu", "rename", "copy", "delete"]
                .into_iter()
                .find(|verb| action == action_id(&format!("{verb}-{id}")))
                .map(|verb| (id, verb))
        })
    }

    fn drafts_action(&mut self, context: &mut Context, action: ActionId) {
        self.selected_row = None;
        if let Some(id) = self.renaming {
            self.naming_action(context, id, action);
            return;
        }
        if self.deleting.is_some() {
            if action == action_id(DELETE_YES) {
                if let Some(id) = self.deleting.take() {
                    self.remove(context, id);
                }
            } else if action == action_id(DELETE_NO) || action == ActionId::BACK {
                self.deleting = None;
            }
            self.show(context);
            return;
        }
        if self.library_action(context, action) {
            return;
        }
        if action == action_id(NEW) && self.book.is_none() && self.moving.is_none() {
            self.new_draft(context);
            return;
        } else if action == action_id(LIST_MORE) {
            self.menu = if self.menu == Menu::List {
                Menu::Closed
            } else {
                Menu::List
            };
        } else if action == action_id(TURN) {
            self.turn(context);
            return;
        } else if action == action_id(OTHER_WAY) {
            self.turn_other_way(context);
            return;
        } else if action == action_id(KEYBOARD) {
            self.menu = Menu::Closed;
            self.behind = View::Drafts;
            self.view = View::Keyboards;
            self.keyboards.open(context);
        } else if action == action_id(LIST_EARLIER) {
            self.list_page = self.list_page.saturating_sub(1);
        } else if action == action_id(LIST_LATER) {
            self.list_page = self
                .list_page
                .saturating_add(1)
                .min(self.last_list_page(context));
        } else {
            let Some((id, verb)) = self.row_action(action) else {
                return;
            };
            match verb {
                "open" => {
                    self.open(context, id, false);
                    return;
                }
                // A draft on the list has to be read to be copied.
                "copy" => {
                    self.open(context, id, true);
                    return;
                }
                "rename" => {
                    self.menu = Menu::Closed;
                    let shown = self
                        .shelf
                        .get(id)
                        .map(|entry| {
                            if self.book.is_some() {
                                entry.name.clone().unwrap_or_default()
                            } else {
                                entry.shown().to_owned()
                            }
                        })
                        .unwrap_or_default();
                    self.start_name(shown);
                    self.renaming = Some(Naming::Draft(id));
                }
                "menu" => {
                    self.menu = if self.menu == Menu::Row(id) {
                        Menu::Closed
                    } else {
                        Menu::Row(id)
                    };
                }
                _ => {
                    self.menu = Menu::Closed;
                    self.deleting = Some(id);
                }
            }
        }
        self.notice = None;
        self.show(context);
    }
}

impl KoboApp for Draft {
    fn home_display(&self) -> Option<kobo_sdk::HomeDisplay> {
        if matches!(self.view, View::Starting | View::Opening | View::Unreadable) {
            return None;
        }
        let entries = self.shelf.newest_first();
        let entry = self
            .writing
            .as_ref()
            .and_then(|w| self.shelf.get(w.id))
            .filter(|entry| entry.words > 0)
            .or_else(|| entries.iter().copied().find(|e| e.words > 0));
        let Some(entry) = entry else {
            return Some(kobo_sdk::HomeDisplay::new("Writing", "Start a draft", ""));
        };
        // The title often comes from the first sentence. Keep it private.
        let total = entries
            .iter()
            .map(|item| item.words)
            .fold(0, usize::saturating_add);
        let detail = if total > entry.words {
            format!("{} across all drafts", word_count(total))
        } else {
            String::new()
        };
        Some(
            kobo_sdk::HomeDisplay::new("Continue writing", word_count(entry.words), detail)
                .at(format!("draft-{}", entry.id)),
        )
    }

    fn on_open_place(&mut self, context: &mut Context, place: &str) {
        let Some(id) = place
            .strip_prefix("draft-")
            .and_then(|s| s.parse::<u32>().ok())
        else {
            return;
        };
        if self.view == View::Starting {
            self.linked_id = Some(id);
        } else if self.view == View::Drafts
            && self.menu == Menu::Closed
            && self.renaming.is_none()
            && self.deleting.is_none()
            && self.moving.is_none()
            && self.shelf.get(id).is_some()
        {
            self.book = self.books.containing(id);
            self.open(context, id, false);
        }
    }

    fn on_start(&mut self, context: &mut Context) {
        context.listen_for_keys(true);
        context.watch_orientation(true);
        context.store().load(SETTINGS_KEY);
        context.store().load(LIST_KEY);
        context.store().load(BOOKS_KEY);
        context.store().list();
        self.show(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        self.composer.clear();
        match self.view {
            View::Starting | View::Opening => {}
            View::Drafts => self.drafts_action(context, action),
            View::Page => self.page_action(context, action),
            View::Keyboards => {
                let measuring = context.measuring(self.orientation());
                let before = self.settings.layout;
                if self
                    .keyboards
                    .layout_action(&measuring, action, &mut self.settings.layout)
                {
                    if self.settings.layout != before {
                        self.stage_settings();
                        self.saver.flush(context);
                    }
                } else if action == ActionId::BACK {
                    self.view = self.behind;
                } else if !self.keyboards.act(context, action) {
                    return;
                }
                self.show(context);
            }
            View::Copy => {
                if action == ActionId::BACK {
                    self.view = self.behind;
                } else if action == action_id(COPY_CONFIRM) || action == action_id(COPY_RETRY) {
                    if let Some(copy) = self.copy.as_mut() {
                        copy.begin(context);
                    }
                } else {
                    return;
                }
                self.show(context);
            }
            View::Unreadable => {
                if action == ActionId::BACK && self.unreadable == DRAFT_UNREADABLE {
                    self.unreadable = "";
                    self.view = View::Drafts;
                    self.show(context);
                }
            }
        }
    }

    fn on_key(&mut self, context: &mut Context, press: KeyPress) {
        if self.view == View::Keyboards && !press.repeat {
            let action = match press.key {
                Key::Escape => ActionId::BACK,
                Key::PageDown | Key::Right => action_id(keyboards::LATER),
                Key::PageUp | Key::Left => action_id(keyboards::EARLIER),
                _ => return,
            };
            self.on_action(context, action);
            return;
        }
        if self.view == View::Drafts {
            if let Some(target) = self.renaming {
                self.title_key(context, target, press);
            } else if !press.repeat {
                self.library_key(context, press);
            }
            return;
        }
        if self.view != View::Page || self.deleting.is_some() || self.saver.failure().is_some() {
            return;
        }
        // A held key repeats thirty times a second and the panel draws a
        // few. Only the key that rubs out is let repeat, because holding it
        // is how a line is taken back; a held letter is an elbow.
        if press.repeat && press.key != Key::Backspace {
            return;
        }
        if self.menu == Menu::Closed
            && !press.repeat
            && library::new_book_key(press)
            && self
                .writing
                .as_ref()
                .is_some_and(|w| !w.listed && w.words.is_blank())
            && !self.books_damaged
        {
            self.hide_panel_keys(context);
            self.page_action(context, action_id(NEW_BOOK));
            return;
        }
        if let Some(text) = self.composer.input(self.settings.layout, press) {
            let keys = self.settings.keys;
            self.hide_panel_keys(context);
            if !text.is_empty() {
                self.type_text(context, &text);
            } else if keys {
                self.show(context);
            }
            return;
        }
        match press.key {
            Key::Enter if !press.modifiers.is_shortcut() => {
                let edit = self
                    .writing
                    .as_mut()
                    .map_or(Edit::Nothing, |writing| writing.words.new_paragraph());
                self.edited(context, edit, true);
            }
            Key::Backspace => self.erase(context, press.modifiers.is_shortcut()),
            // Words are only ever added at the end, so an arrow has no caret to
            // move and turns the page, which small keyboards have no other key
            // for. Held with another key it is a shortcut, and not this one.
            Key::Left | Key::Up | Key::PageUp if !press.modifiers.is_shortcut() => {
                self.turn_page(context, false);
            }
            Key::Right | Key::Down | Key::PageDown if !press.modifiers.is_shortcut() => {
                self.turn_page(context, true);
            }
            Key::Escape => {
                self.close_page(context);
                self.show(context);
            }
            _ => {}
        }
    }

    fn on_held(&mut self, context: &mut Context, orientation: Option<Orientation>) {
        let Some(held) = orientation else {
            return;
        };
        self.held = Some(held);
        // Before the store has answered there is nothing to turn yet, and
        // what was just noted is used when there is.
        if self.view == View::Starting {
            return;
        }
        let sideways = held == Orientation::Landscape;
        if sideways == self.settings.sideways {
            // Already that way up. The menu still loses its switch.
            self.show(context);
        } else {
            self.turn_to(context, sideways);
        }
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.checkpoint == Some(task) {
            self.checkpoint = None;
            if self.view == View::Page {
                self.save_point(context, false);
            }
            return;
        }
        if self.keyboards.on_task(context, task, &outcome) && self.view == View::Keyboards {
            self.show(context);
        }
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        if self.view == View::Page {
            self.turn_page(context, forward);
        } else if self.view == View::Keyboards {
            self.on_action(
                context,
                action_id(if forward {
                    keyboards::LATER
                } else {
                    keyboards::EARLIER
                }),
            );
        } else if self.view == View::Drafts
            && self.menu == Menu::Closed
            && self.renaming.is_none()
            && self.deleting.is_none()
        {
            self.drafts_action(
                context,
                action_id(if forward { LIST_LATER } else { LIST_EARLIER }),
            );
        }
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        if self.keyboards.answered(context, &request, result) && self.view == View::Keyboards {
            self.show(context);
        }
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        match key {
            SETTINGS_KEY => {
                self.settings = match &result {
                    StoreResult::Loaded { value, .. } => Settings::restore(value.as_deref()),
                    _ => Settings::default(),
                };
                self.settings_read = true;
                self.begin(context);
            }
            BOOKS_KEY => {
                if let StoreResult::Loaded { value, .. } = result {
                    match Books::restore(value.as_deref()) {
                        Ok(books) => self.books = books,
                        Err(_) => self.books_damaged = true,
                    }
                } else {
                    self.unreadable = STORE_UNREADABLE;
                }
                self.books_read = true;
                self.begin(context);
            }
            LIST_KEY => {
                if let StoreResult::Loaded { value, .. } = &result {
                    match Shelf::restore(value.as_deref()) {
                        Ok(restored) => self.shelf = restored,
                        // Written by a later release. Making the list again
                        // from the keys would save over something this
                        // release cannot read, so nothing is opened.
                        Err(record::Error::NewerVersion) => self.unreadable = LIST_TOO_NEW,
                        // Anything else is made again from the keys, which
                        // are what say which drafts exist.
                        Err(_) => {}
                    }
                } else {
                    self.unreadable = STORE_UNREADABLE;
                }
                self.list_read = true;
                self.begin(context);
            }
            _ => self.piece_loaded(context, key, result),
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if let Some(copy) = self.copy.as_mut() {
            if copy.on_save(context, key, &result) {
                if self.view == View::Copy {
                    self.show(context);
                }
                return;
            }
        }
        let failed_before = self.saver.failure().is_some();
        let outcome = match &result {
            StoreResult::Saved { .. } => Ok(()),
            StoreResult::Denied(error) => Err(error.to_string()),
            _ => Err("the store gave an answer that was not about a write".to_owned()),
        };
        if !self.saver.answered(key, outcome) {
            return;
        }
        // Whatever was staged while that write was out goes now.
        self.saver.flush(context);
        if failed_before != self.saver.failure().is_some()
            && matches!(self.view, View::Page | View::Drafts)
        {
            self.show(context);
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if let Some(copy) = self.copy.as_mut() {
            if copy.on_shelf(context, name, &result) && self.view == View::Copy {
                self.show(context);
            }
        }
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        match result {
            StoreResult::Keys(keys) if !self.keys_read => {
                self.keys = keys.into_iter().collect();
                self.keys_read = true;
                self.begin(context);
            }
            // Without a reliable list even a fresh-looking ID might overwrite a draft.
            StoreResult::Denied(_) if !self.keys_read => {
                self.unreadable = STORE_UNREADABLE;
                self.keys_read = true;
                self.begin(context);
            }
            _ => {}
        }
    }

    fn on_background(&mut self, context: &mut Context) {
        self.composer.clear();
        self.save_point(context, true);
    }

    fn on_suspend(&mut self, context: &mut Context) {
        self.composer.clear();
        self.save_point(context, true);
    }

    fn can_suspend(&self) -> bool {
        self.saver.settled()
    }

    fn on_exit(&mut self, context: &mut Context) {
        self.composer.clear();
        self.save_point(context, true);
    }
}

fn main() {
    let _ = kobo_sdk::run(APP, Draft::default());
}

#[cfg(test)]
mod tests;
