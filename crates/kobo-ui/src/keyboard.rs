//! The keys of the on-screen keyboard, in the one place they are written down.
//!
//! From protocol 16 the runtime draws the keyboard for an application that
//! asks for text, so a key added here reaches every such application with the
//! next platform release. The few screens that still draw their own keys, a
//! terminal that sends each one the moment it is tapped and a game keypad,
//! read their rows from here too. Paperterm once kept a copy of the symbol
//! rows and was missing `_` and `#` from the day they were added to the
//! original, which is the whole case for there being exactly one.
//!
//! ## Why the keys are addressed by position
//!
//! A key's identity is where it is, not what it types. `Shift` and the symbol
//! layer change every label on the panel but no cell moves, so a tap resolves
//! to a position and this module decides what that position means right now.
//! Naming keys after their characters instead would need a different action id
//! per layer, which is four times the identifiers and one more thing to get
//! out of step with what is drawn. It is also what lets `kobo drive type` find
//! a key whether the runtime or an application drew it.
//!
//! ## Why there is no cursor
//!
//! Text is only ever appended to or deleted from the end. Moving a caret needs
//! a caret to be visible, which needs a repaint per tap on a panel that takes
//! tens of milliseconds a repaint, and the payoff is editing in the middle of
//! a search query.

use crate::{language::Language, ActionId, Cell, CellTone, FieldKind, Glyph};

/// The longest string the keyboard will accumulate, in characters.
///
/// A bound exists because the text is redrawn on the panel on every keystroke,
/// and an unbounded string would eventually take longer to lay out than to
/// type. It is generous enough for a search query, a chat message or an
/// access token.
pub const MAX_TEXT: usize = 512;

/// The default layout, also used where no preference has been saved.
const LETTERS: [&str; 3] = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];

/// The second layer. Chosen for what these applications actually need: digits,
/// the punctuation of a sentence, and the handful of symbols that appear in
/// search queries and addresses.
///
/// The hash is on it because applications on this device ask people to type
/// one. The list of things to do groups itself by whatever tags the owner
/// wrote into an item, and for as long as this layer had no `#` on it, that
/// was a feature only reachable by somebody who had typed their list
/// somewhere else and imported it.
///
/// The underscore is on it because access tokens contain one. Every Lichess
/// token starts `lip_`, and a token the keyboard cannot type is a token that
/// can only be installed from a computer. It sits at the end of its row so
/// no other key moves.
const SYMBOLS: [&str; 3] = ["1234567890", "-/:;()&@\"_", ".,?!'+=#"];

/// What the symbol layer shows while shift is held.
///
/// The symbol layer has no room left, and a Wi-Fi password, a web address or
/// a shell command can need any printable character, so the rest are under
/// shift, where a physical keyboard keeps them. The top row is what shift
/// makes of each digit on an American keyboard, so shift then 5 is a percent
/// sign, as anyone who has typed one on a computer would guess. The second
/// row is the brackets and marks no digit carries. The bottom row is the same
/// as unshifted, so the punctuation either side of a symbol stays put.
const SHIFTED_SYMBOLS: [&str; 3] = ["!@#$%^&*()", "[]{}<>\\|~`", ".,?!'+=#"];

pub const SHIFT: &str = "kb.shift";
pub const LAYER: &str = "kb.layer";
pub const ACCENTS: &str = "kb.accents";
pub const SPACE: &str = "kb.space";
pub const BACKSPACE: &str = "kb.backspace";
pub const ENTER: &str = "kb.enter";
/// The way out of a field, drawn under the keys.
pub const CANCEL: &str = "kb.cancel";
/// The three keys an address keyboard has where the others have a space bar.
pub const AT: &str = "kb.at";
pub const SLASH: &str = "kb.slash";
pub const DOT: &str = "kb.dot";

/// The action name of the character key at `row` and `column`.
#[must_use]
pub fn key_name(row: usize, column: usize) -> String {
    format!("kb.r{row}c{column}")
}

/// What a tap on the keyboard meant.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pressed {
    /// The text changed. The caller should repaint.
    Edited,
    /// A modifier changed. The labels changed, so the caller should repaint,
    /// but the text did not.
    Shifted,
    /// The reader asked to accept what they typed.
    Submitted,
}

/// Which set of characters the keys are currently showing.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Layer {
    #[default]
    Letters,
    Symbols,
}

/// One key as it is drawn right now: the action it sends and what it says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Key {
    pub name: String,
    pub label: String,
    pub glyph: Option<Glyph>,
    /// Drawn inverted, for a shift that is held.
    pub selected: bool,
    /// What a word game has learned about this key's letter.
    pub tone: CellTone,
}

impl Key {
    fn new(name: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            glyph: None,
            selected: false,
            tone: CellTone::Plain,
        }
    }

    /// The grid cell this key is drawn as.
    #[must_use]
    pub fn cell(&self) -> Cell {
        let cell = Cell::new(ActionId::from_name(&self.name), self.label.clone())
            .with_selected(self.selected)
            .with_tone(self.tone);
        match self.glyph {
            Some(glyph) => cell.with_glyph(glyph),
            None => cell,
        }
    }
}

/// An on-screen keyboard and the text typed on it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Keyboard {
    text: String,
    shift: bool,
    layer: Layer,
    kind: FieldKind,
    layout: Layout,
    accents: bool,
    /// Letters only, for a word game. See [`Keyboard::for_words`].
    words: bool,
    /// The tone of each letter's key, `a` first. Only a word keyboard draws
    /// them.
    tones: [CellTone; 26],
}

// The host supplies the preferred language when starting a standalone app.
// Runtime fields override this with the current choice for their session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Layout(Language);

impl Default for Layout {
    fn default() -> Self {
        Self(
            std::env::var(crate::language::VARIABLE)
                .ok()
                .and_then(|tag| Language::find(&tag))
                .unwrap_or_default(),
        )
    }
}

impl Layout {
    fn letters(self, words: bool) -> [&'static str; 3] {
        match self.0.tag() {
            "fr" => ["azertyuiop", "qsdfghjklm", "wxcvbn"],
            "de" | "cs" => ["qwertzuiop", "asdfghjkl", "yxcvbnm"],
            _ if words => LETTERS,
            "es" => ["qwertyuiop", "asdfghjklñ", "zxcvbnm"],
            "pt-BR" | "pt-PT" | "ca" => ["qwertyuiop", "asdfghjklç", "zxcvbnm"],
            "da" => ["qwertyuiop", "asdfghjklæ", "zxcvbnm"],
            "nb" => ["qwertyuiop", "asdfghjklø", "zxcvbnm"],
            "fi" | "sv" => ["qwertyuiop", "asdfghjklö", "zxcvbnm"],
            "tr" => ["qwertyuıop", "asdfghjkli", "zxcvbnm"],
            _ => LETTERS,
        }
    }

    // Dedicated page keeps the symbol rows and their action IDs unchanged.
    fn extras(self) -> Option<[&'static str; 3]> {
        Some(match self.0.tag() {
            "ca" => ["àèéíï", "òóúüç", "·’¿¡"],
            "cs" => ["ěščřžýáíé", "úůďťňó", "„“–"],
            "da" | "nb" => ["æøåäö", "áéíóú", "üëèô"],
            "de" => ["äöüß", "éèêë", "áàâç"],
            "es" => ["áéíóú", "ñü¿¡", "«»ç"],
            "fi" | "sv" => ["åäöæø", "áéíóú", "üšž"],
            "fr" => ["àâæçéèêë", "îïôœùûüÿ", "«»’"],
            "it" => ["àèéìòù", "áíóúî", "«»’"],
            "nl" => ["áéíóú", "äëïöü", "àèêç"],
            "pl" => ["ąęó", "ćłń", "śźż"],
            "pt-BR" => ["áàâãéê", "íóôõúü", "çªº"],
            "pt-PT" => ["áàâãéê", "íóôõúç", "«»ªº"],
            "ro" => ["ăâî", "șț", "„”–"],
            "tr" => ["çğıöşü", "âîû", "i’–"],
            _ => return None,
        })
    }
}

impl Keyboard {
    /// Keep the visible keys and their tap mapping on the same layout.
    pub fn set_language(&mut self, language: Language) {
        self.layout = Layout(language);
        self.accents = false;
    }

    #[must_use]
    pub fn accent_key(&self) -> Option<(&'static str, &'static str)> {
        if self.words || self.layer != Layer::Letters {
            return None;
        }
        let [first, ..] = self.layout.extras()?;
        let (end, _) = first.char_indices().nth(2)?;
        Some((ACCENTS, if self.accents { "abc" } else { &first[..end] }))
    }

    /// Applications with custom key rows use this same mapping for Shift.
    #[must_use]
    pub fn key_character(&self, c: char) -> char {
        if !self.shift {
            return c;
        }
        match c {
            'i' if self.layout.0.tag() == "tr" => 'İ',
            'ß' => 'ẞ',
            _ => c.to_uppercase().next().unwrap_or(c),
        }
    }

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts on the digits rather than the letters.
    ///
    /// For a field whose answer is a number, such as an account's numeric user
    /// ID. Opening those on the letters made the reader find and tap `?123`
    /// before the first keystroke that could mean anything, and a reader who
    /// did not know the key was there saw no way to type a digit at all.
    #[must_use]
    pub fn numeric() -> Self {
        Self::for_kind(FieldKind::Number)
    }

    /// The keyboard a field of this kind opens on.
    ///
    /// A number opens on the digits. An address opens on the letters with
    /// `@`, `/` and `.` where the space bar would be, because an address never
    /// has a space in it and those three are in nearly every one. A secret
    /// opens on the letters like ordinary text: most tokens are mostly
    /// letters, and nothing about a password says which characters it uses.
    #[must_use]
    pub fn for_kind(kind: FieldKind) -> Self {
        Self {
            layer: if kind == FieldKind::Number {
                Layer::Symbols
            } else {
                Layer::Letters
            },
            kind,
            ..Self::default()
        }
    }

    /// The keys of a word game: the alphabet, a key to submit and a key to
    /// rub out, and nothing else.
    ///
    /// A guess is a run of letters, so Shift, the symbol page and the space
    /// bar are three keys that can only type something the game refuses, and
    /// a row of them is a whole row of the panel the board could have. The
    /// submit key and the rub-out key go either end of the bottom row of
    /// letters, where the shift and the rub-out are on the ordinary keyboard,
    /// so the keyboard is three rows tall instead of four.
    ///
    /// Letters type in lower case whatever is drawn on the key: a word game
    /// sets its keys in capitals, as its tiles are, and compares words in one
    /// case.
    #[must_use]
    pub fn for_words() -> Self {
        Self {
            words: true,
            ..Self::default()
        }
    }

    /// Whether this is a word game's keyboard.
    #[must_use]
    pub fn is_for_words(&self) -> bool {
        self.words
    }

    /// Marks the key for `letter` with what the game has learned about it.
    /// Anything other than a letter from `a` to `z`, in either case, is
    /// ignored.
    pub fn set_tone(&mut self, letter: char, tone: CellTone) {
        if let Some(slot) = Self::letter_index(letter).and_then(|index| self.tones.get_mut(index)) {
            *slot = tone;
        }
    }

    /// The tone the key for `letter` is drawn in.
    #[must_use]
    pub fn tone(&self, letter: char) -> CellTone {
        Self::letter_index(letter)
            .and_then(|index| self.tones.get(index).copied())
            .unwrap_or_default()
    }

    /// Returns every key to plain, for a new puzzle.
    pub fn clear_tones(&mut self) {
        self.tones = Default::default();
    }

    fn letter_index(letter: char) -> Option<usize> {
        letter
            .is_ascii_alphabetic()
            .then(|| usize::from(letter.to_ascii_lowercase() as u8 - b'a'))
    }

    /// Starts with text already typed, truncated to [`MAX_TEXT`].
    #[must_use]
    pub fn with_text(text: impl Into<String>) -> Self {
        Self::new().typed(text)
    }

    /// The same keyboard with `text` appended, truncated to [`MAX_TEXT`].
    #[must_use]
    pub fn typed(mut self, text: impl Into<String>) -> Self {
        for character in text.into().chars() {
            self.push(character);
        }
        self
    }

    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// How many characters have been typed, which is what a reader comparing
    /// a token against the length a service printed wants to know.
    #[must_use]
    pub fn count(&self) -> usize {
        self.text.chars().count()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    #[must_use]
    pub fn layer(&self) -> Layer {
        self.layer
    }

    #[must_use]
    pub fn kind(&self) -> FieldKind {
        self.kind
    }

    #[must_use]
    pub fn is_shifted(&self) -> bool {
        self.shift
    }

    pub fn clear(&mut self) {
        self.text.clear();
    }

    /// Takes the text, leaving the keyboard empty and ready for the next entry.
    pub fn take(&mut self) -> String {
        std::mem::take(&mut self.text)
    }

    /// Applies `action` if it belongs to the keyboard.
    ///
    /// Returns `None` for anything else, so a caller can pass every action it
    /// receives here first and handle its own afterwards without having to
    /// know which identifiers the keyboard claimed.
    pub fn press(&mut self, action: ActionId) -> Option<Pressed> {
        // A word keyboard has no shift, symbols or space bar on it, so an
        // action naming one is not this keyboard's to answer.
        if self.words
            && [SHIFT, LAYER, SPACE]
                .iter()
                .any(|name| action == ActionId::from_name(name))
        {
            return None;
        }
        if action == ActionId::from_name(SHIFT) {
            self.shift = !self.shift;
            return Some(Pressed::Shifted);
        }
        if action == ActionId::from_name(ACCENTS) && self.accent_key().is_some() {
            self.accents = !self.accents;
            self.shift = false;
            return Some(Pressed::Shifted);
        }
        if action == ActionId::from_name(LAYER) {
            self.accents = false;
            self.layer = match self.layer {
                Layer::Letters => Layer::Symbols,
                Layer::Symbols => Layer::Letters,
            };
            // A shift is for the next key on the layer it was pressed on.
            // Carried across, a shift pressed for a capital and abandoned for
            // a digit would open the symbols on their shifted page.
            self.shift = false;
            return Some(Pressed::Shifted);
        }
        if action == ActionId::from_name(BACKSPACE) {
            // By character, not by byte. Truncating a multi-byte character
            // would leave the string invalid, and this is the one operation a
            // reader repeats without looking.
            self.text.pop();
            return Some(Pressed::Edited);
        }
        if action == ActionId::from_name(ENTER) {
            return Some(Pressed::Submitted);
        }
        let character = self.character_at(action)?;
        self.push(character);
        // A shift applies to exactly one letter, as on every phone. Leaving it
        // latched would mean reading the panel to find out what the next key
        // will do.
        if character != ' ' {
            self.accents = false;
            self.shift = false;
        }
        Some(Pressed::Edited)
    }

    /// Types `character` as a connected keyboard does: straight into the
    /// text, whatever layer the keys on the panel are showing.
    ///
    /// The shift on the panel is left as it is. It belongs to the next key
    /// tapped there, and a capital typed on a real keyboard arrived already
    /// capital.
    pub fn type_character(&mut self, character: char) -> Pressed {
        self.push(character);
        Pressed::Edited
    }

    /// Removes the last character, as the backspace of a connected keyboard
    /// does and as [`BACKSPACE`] does on the panel.
    pub fn erase(&mut self) -> Pressed {
        self.text.pop();
        Pressed::Edited
    }

    /// The character this key would type right now, without typing it.
    ///
    /// A terminal needs this: a keystroke there is sent to a program the
    /// instant it happens rather than accumulated into a field, so the layout
    /// and the modifier state are wanted but the text buffer is not.
    #[must_use]
    pub fn resolves(&self, action: ActionId) -> Option<char> {
        self.character_at(action)
    }

    fn character_at(&self, action: ActionId) -> Option<char> {
        if self.kind == FieldKind::Address {
            for (name, character) in [(AT, '@'), (SLASH, '/'), (DOT, '.')] {
                if action == ActionId::from_name(name) {
                    return Some(character);
                }
            }
        } else if !self.words && action == ActionId::from_name(SPACE) {
            return Some(' ');
        }
        for (row, characters) in self.rows().iter().enumerate() {
            for (column, character) in characters.chars().enumerate() {
                if action == ActionId::from_name(&key_name(row, column)) {
                    return Some(self.key_character(character));
                }
            }
        }
        None
    }

    /// The characters the three rows of keys show right now, top row first.
    ///
    /// Public for an application that arranges its own keys around these, as
    /// Paperterm does. A copy of the rows kept anywhere else falls behind the
    /// moment a character is added here, and a key that is decoded but never
    /// drawn is a character nobody can type.
    #[must_use]
    pub fn rows(&self) -> [&'static str; 3] {
        match (self.layer, self.shift) {
            (Layer::Letters, _) if self.accents => self.layout.extras().unwrap_or(LETTERS),
            (Layer::Letters, _) => self.layout.letters(self.words),
            (Layer::Symbols, false) => SYMBOLS,
            (Layer::Symbols, true) => SHIFTED_SYMBOLS,
        }
    }

    /// Every key as it is drawn right now, as four rows top first: three of
    /// characters, then the row that changes layer and submits.
    ///
    /// Shift and backspace sit at either end of the bottom character row,
    /// where the reader's thumbs already are and where they are on every
    /// phone. The rows are drawn as separate grids rather than one, because
    /// the alphabet's rows are ten, nine and nine keys wide and a single grid
    /// would either leave a ragged edge or need padding cells that look like
    /// keys but do nothing.
    ///
    /// A word keyboard has three rows, with submit and rub-out either end of
    /// the last, its letters in capitals and in the tones the game set; the
    /// fourth row is empty.
    #[must_use]
    pub fn keys(&self, submit: &str) -> [Vec<Key>; 4] {
        if self.words {
            return self.word_keys(submit);
        }
        let rows = self.rows();
        let mut drawn: [Vec<Key>; 4] = Default::default();
        for (index, characters) in rows.iter().enumerate() {
            let keys = &mut drawn[index];
            if index == 2 {
                keys.push(Key {
                    glyph: Some(Glyph::Shift),
                    selected: self.shift,
                    ..Key::new(SHIFT, if self.shift { "Shift on" } else { "Shift" })
                });
            }
            for (column, character) in characters.chars().enumerate() {
                let label = self.key_character(character);
                keys.push(Key::new(key_name(index, column), label.to_string()));
            }
            if index == 2 {
                keys.push(Key {
                    glyph: Some(Glyph::Backspace),
                    ..Key::new(BACKSPACE, "Delete character")
                });
            }
        }
        let layer = match self.layer {
            Layer::Letters => "?123",
            Layer::Symbols => "abc",
        };
        drawn[3].push(Key::new(LAYER, layer));
        if let Some((name, label)) = self.accent_key() {
            drawn[3].push(Key::new(name, label));
        }
        if self.kind == FieldKind::Address {
            for (name, label) in [(AT, "@"), (SLASH, "/"), (DOT, ".")] {
                drawn[3].push(Key::new(name, label));
            }
        } else {
            drawn[3].push(Key::new(SPACE, "space"));
        }
        drawn[3].push(Key::new(ENTER, submit));
        drawn
    }

    fn word_keys(&self, submit: &str) -> [Vec<Key>; 4] {
        let mut drawn: [Vec<Key>; 4] = Default::default();
        for (index, characters) in self.rows().iter().enumerate() {
            let keys = &mut drawn[index];
            if index == 2 {
                keys.push(Key::new(ENTER, submit));
            }
            for (column, character) in characters.chars().enumerate() {
                keys.push(Key {
                    tone: self.tone(character),
                    ..Key::new(
                        key_name(index, column),
                        character.to_ascii_uppercase().to_string(),
                    )
                });
            }
            if index == 2 {
                keys.push(Key {
                    glyph: Some(Glyph::Backspace),
                    ..Key::new(BACKSPACE, "Delete character")
                });
            }
        }
        drawn
    }

    fn push(&mut self, character: char) {
        // Counted in characters rather than bytes so the limit means the same
        // thing whatever alphabet the reader is using.
        if self.count() < MAX_TEXT {
            self.text.push(character);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Keyboard, Layer, Pressed, MAX_TEXT};
    use crate::{ActionId, CellTone, FieldKind};

    /// The pages a reader can reach from a fresh keyboard, as the taps that
    /// reach them.
    const PAGES: [&[&str]; 4] = [&[], &["kb.shift"], &["kb.layer"], &["kb.layer", "kb.shift"]];

    fn tap(keyboard: &mut Keyboard, name: &str) -> Option<Pressed> {
        keyboard.press(ActionId::from_name(name))
    }

    #[test]
    fn every_localized_key_types_what_it_shows() {
        for language in crate::language::Language::all() {
            for kind in [FieldKind::Text, FieldKind::Address, FieldKind::Secret] {
                for page in ["", super::LAYER, super::ACCENTS] {
                    if page == super::ACCENTS && language == crate::language::Language::default() {
                        continue;
                    }
                    for shifted in [false, true] {
                        let mut keyboard = Keyboard::for_kind(kind);
                        keyboard.set_language(language);
                        if !page.is_empty() {
                            assert_eq!(tap(&mut keyboard, page), Some(Pressed::Shifted));
                        }
                        if shifted {
                            tap(&mut keyboard, super::SHIFT);
                        }
                        for row in keyboard.keys("OK") {
                            assert!(!row.is_empty() && row.len() <= 10);
                            for key in row {
                                if !key.name.starts_with("kb.r") {
                                    continue;
                                }
                                let mut input = keyboard.clone();
                                assert_eq!(tap(&mut input, &key.name), Some(Pressed::Edited));
                                assert_eq!(input.text(), key.label, "{}", language.tag());
                                assert!(!input.is_shifted());
                            }
                        }
                    }
                }
            }
            let mut game = Keyboard::for_words();
            game.set_language(language);
            let mut alphabet: Vec<_> = game.rows().concat().chars().collect();
            alphabet.sort_unstable();
            assert_eq!(
                alphabet.into_iter().collect::<String>(),
                "abcdefghijklmnopqrstuvwxyz"
            );
            assert!(game.accent_key().is_none());
        }
    }

    #[test]
    fn layouts_follow_the_field_and_keep_turkish_case_distinct() {
        let mut keyboard = Keyboard::new();
        for (tag, key, expected) in [
            ("fr", "kb.r0c0", "a"),
            ("de", "kb.r0c5", "z"),
            ("cs", "kb.r2c0", "y"),
            ("es", "kb.r1c9", "ñ"),
            ("pt-BR", "kb.r1c9", "ç"),
            ("pt-PT", "kb.r1c9", "ç"),
            ("fi", "kb.r1c9", "ö"),
            ("da", "kb.r1c9", "æ"),
            ("nb", "kb.r1c9", "ø"),
        ] {
            keyboard.set_language(crate::language::Language::find(tag).unwrap());
            tap(&mut keyboard, key);
            assert_eq!(keyboard.take(), expected);
        }
        keyboard.set_language(crate::language::Language::find("tr").unwrap());
        for key in ["kb.r0c7", "kb.r1c9"] {
            tap(&mut keyboard, super::SHIFT);
            tap(&mut keyboard, key);
        }
        assert_eq!(keyboard.take(), "Iİ");
        keyboard.set_language(crate::language::Language::find("pl").unwrap());
        tap(&mut keyboard, super::ACCENTS);
        tap(&mut keyboard, "kb.r1c1");
        tap(&mut keyboard, "kb.r0c0");
        assert_eq!(keyboard.text(), "łq");
    }

    #[test]
    fn a_connected_keyboard_types_past_the_layer_and_leaves_the_shift_alone() {
        let mut keyboard = Keyboard::new();
        tap(&mut keyboard, "kb.shift");
        assert_eq!(keyboard.type_character('%'), Pressed::Edited);
        assert_eq!(keyboard.type_character('é'), Pressed::Edited);
        assert_eq!(keyboard.text(), "%é");
        assert!(keyboard.is_shifted());
        assert_eq!(keyboard.layer(), Layer::Letters);
        assert_eq!(keyboard.erase(), Pressed::Edited);
        assert_eq!(keyboard.text(), "%");
        for _ in 0..MAX_TEXT + 8 {
            keyboard.type_character('x');
        }
        assert_eq!(keyboard.count(), MAX_TEXT);
    }

    #[test]
    fn every_printable_character_can_be_typed_on_the_keyboard() {
        // A control that asks for a character the keyboard cannot produce is
        // a control nobody can use. They went missing one at a time: the hash
        // a todo tag starts with, the underscore in every Lichess token, then
        // the percent sign a reader went looking for. A Wi-Fi password may be
        // any printable character and so may a line typed into a shell, so
        // this checks all of them rather than whichever was missed last.
        for kind in [
            FieldKind::Text,
            FieldKind::Secret,
            FieldKind::Number,
            FieldKind::Address,
        ] {
            let mut typed = String::new();
            for page in PAGES {
                let mut keyboard = Keyboard::for_kind(kind);
                for name in page {
                    tap(&mut keyboard, name);
                }
                for row in keyboard.keys("Done") {
                    for key in row {
                        let mut pressed = keyboard.clone();
                        if pressed.press(ActionId::from_name(&key.name)) == Some(Pressed::Edited) {
                            typed.push_str(pressed.text());
                        }
                    }
                }
            }
            for wanted in '!'..='~' {
                assert!(
                    typed.contains(wanted),
                    "a {kind:?} keyboard cannot type {wanted:?}"
                );
            }
        }
    }

    #[test]
    fn a_word_keyboard_is_three_rows_of_capitals_with_submit_and_rub_out_on_the_last() {
        let keyboard = Keyboard::for_words();
        let rows = keyboard.keys("Guess");
        let labels = |row: &Vec<super::Key>| {
            row.iter()
                .map(|key| key.label.clone())
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(labels(&rows[0]), "Q W E R T Y U I O P");
        assert_eq!(labels(&rows[1]), "A S D F G H J K L");
        assert_eq!(labels(&rows[2]), "Guess Z X C V B N M Delete character");
        assert!(rows[3].is_empty(), "a word keyboard drew a fourth row");
        assert_eq!(rows[2].len(), rows[1].len(), "the last row is ragged");
    }

    #[test]
    fn a_word_keyboard_types_lower_case_letters_and_nothing_else() {
        let mut keyboard = Keyboard::for_words();
        for name in ["kb.r2c0", "kb.r1c0", "kb.r0c4"] {
            assert_eq!(tap(&mut keyboard, name), Some(Pressed::Edited));
        }
        assert_eq!(keyboard.text(), "zat");
        for name in ["kb.shift", "kb.layer", "kb.space"] {
            assert_eq!(tap(&mut keyboard, name), None, "{name} reached a word game");
        }
        assert_eq!(keyboard.text(), "zat");
        assert_eq!(tap(&mut keyboard, "kb.backspace"), Some(Pressed::Edited));
        assert_eq!(tap(&mut keyboard, "kb.enter"), Some(Pressed::Submitted));
        assert_eq!(keyboard.text(), "za");
    }

    #[test]
    fn a_letter_keeps_its_tone_on_its_key_until_the_tones_are_cleared() {
        let mut keyboard = Keyboard::for_words();
        keyboard.set_tone('R', CellTone::Solid);
        keyboard.set_tone('v', CellTone::Shaded);
        keyboard.set_tone('?', CellTone::Faded);
        let tone_of = |keyboard: &Keyboard, label: &str| {
            keyboard
                .keys("Guess")
                .iter()
                .flatten()
                .find(|key| key.label == label)
                .map(|key| key.cell().tone)
        };
        assert_eq!(tone_of(&keyboard, "R"), Some(CellTone::Solid));
        assert_eq!(tone_of(&keyboard, "V"), Some(CellTone::Shaded));
        assert_eq!(tone_of(&keyboard, "Q"), Some(CellTone::Plain));
        assert_eq!(tone_of(&keyboard, "Guess"), Some(CellTone::Plain));
        keyboard.clear_tones();
        assert_eq!(tone_of(&keyboard, "R"), Some(CellTone::Plain));
    }

    #[test]
    fn each_kind_opens_on_the_page_its_answer_starts_on() {
        assert_eq!(Keyboard::for_kind(FieldKind::Text).layer(), Layer::Letters);
        assert_eq!(
            Keyboard::for_kind(FieldKind::Secret).layer(),
            Layer::Letters
        );
        assert_eq!(
            Keyboard::for_kind(FieldKind::Number).layer(),
            Layer::Symbols
        );
        assert_eq!(Keyboard::numeric().layer(), Layer::Symbols);
        let address = Keyboard::for_kind(FieldKind::Address);
        assert_eq!(address.layer(), Layer::Letters);
        let bottom: Vec<_> = address.keys("Go")[3]
            .iter()
            .map(|key| key.label.clone())
            .collect();
        assert_eq!(bottom, ["?123", "@", "/", ".", "Go"]);
        let text: Vec<_> = Keyboard::new().keys("Add")[3]
            .iter()
            .map(|key| key.label.clone())
            .collect();
        assert_eq!(text, ["?123", "space", "Add"]);
    }

    #[test]
    fn an_address_types_its_marks_from_the_letters_and_has_no_space_to_tap() {
        // An address with a space in it is not an address, and the three
        // marks every address has were a layer away.
        let mut keyboard = Keyboard::for_kind(FieldKind::Address);
        for name in ["kb.r0c0", "kb.at", "kb.r0c1", "kb.dot", "kb.slash"] {
            tap(&mut keyboard, name);
        }
        assert_eq!(keyboard.text(), "q@w./");
        assert_eq!(tap(&mut keyboard, "kb.space"), None);
        assert_eq!(tap(&mut Keyboard::new(), "kb.at"), None);
    }

    #[test]
    fn shift_on_the_symbol_layer_types_what_shift_on_a_number_key_always_has() {
        // Shift and 5 is a percent sign on every physical keyboard, and it
        // releases after one symbol exactly as it does after one capital.
        let mut keyboard = Keyboard::new();
        tap(&mut keyboard, "kb.layer");
        tap(&mut keyboard, "kb.shift");
        tap(&mut keyboard, "kb.r0c4");
        tap(&mut keyboard, "kb.r0c4");
        assert_eq!(keyboard.text(), "%5");
    }

    #[test]
    fn changing_layer_releases_a_shift_meant_for_the_other_one() {
        let mut keyboard = Keyboard::new();
        tap(&mut keyboard, "kb.shift");
        tap(&mut keyboard, "kb.layer");
        assert!(!keyboard.is_shifted());
        tap(&mut keyboard, "kb.r0c0");
        assert_eq!(keyboard.text(), "1");
    }

    #[test]
    fn typing_a_word_produces_that_word() {
        let mut keyboard = Keyboard::new();
        for name in ["kb.r0c0", "kb.r1c0", "kb.r0c2"] {
            tap(&mut keyboard, name);
        }
        assert_eq!(keyboard.text(), "qae");
    }

    #[test]
    fn shift_applies_to_one_letter_and_then_releases() {
        // A latched shift would mean reading the panel before every key to
        // find out what it will do, which is exactly the cost this device
        // cannot afford.
        let mut keyboard = Keyboard::new();
        assert_eq!(tap(&mut keyboard, "kb.shift"), Some(Pressed::Shifted));
        tap(&mut keyboard, "kb.r0c0");
        tap(&mut keyboard, "kb.r0c1");
        assert_eq!(keyboard.text(), "Qw");
        assert!(!keyboard.is_shifted());
    }

    #[test]
    fn the_same_key_types_a_different_character_on_the_symbol_layer() {
        // The whole reason keys are addressed by position: the cell does not
        // move, so the action id must not change either.
        let mut keyboard = Keyboard::new();
        tap(&mut keyboard, "kb.r0c0");
        tap(&mut keyboard, "kb.layer");
        assert_eq!(keyboard.layer(), Layer::Symbols);
        tap(&mut keyboard, "kb.r0c0");
        assert_eq!(keyboard.text(), "q1");
    }

    #[test]
    fn backspace_removes_a_whole_character_rather_than_a_byte() {
        let mut keyboard = Keyboard::with_text("café");
        tap(&mut keyboard, "kb.backspace");
        assert_eq!(keyboard.text(), "caf");
        let mut empty = Keyboard::new();
        assert_eq!(tap(&mut empty, "kb.backspace"), Some(Pressed::Edited));
        assert!(empty.is_empty());
    }

    #[test]
    fn enter_submits_without_changing_the_text() {
        let mut keyboard = Keyboard::with_text("dickens");
        assert_eq!(tap(&mut keyboard, "kb.enter"), Some(Pressed::Submitted));
        assert_eq!(keyboard.text(), "dickens");
    }

    #[test]
    fn an_action_the_keyboard_does_not_own_is_handed_back() {
        // Callers pass every action here first, so claiming one that belongs
        // to them would silently break their own buttons.
        let mut keyboard = Keyboard::new();
        assert_eq!(tap(&mut keyboard, "search"), None);
        assert_eq!(keyboard.press(ActionId::BACK), None);
    }

    #[test]
    fn text_stops_growing_at_the_limit() {
        let mut keyboard = Keyboard::with_text("x".repeat(MAX_TEXT + 50));
        assert_eq!(keyboard.count(), MAX_TEXT);
        tap(&mut keyboard, "kb.r0c0");
        assert_eq!(keyboard.count(), MAX_TEXT);
        assert_eq!(keyboard.take().chars().count(), MAX_TEXT);
        assert!(keyboard.is_empty());
    }
}
