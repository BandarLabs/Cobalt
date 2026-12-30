//! A text field the application types into itself.
//!
//! The runtime draws a field of its own for an application that only wants the
//! text back, and it never shows that application a key. This browser wants the
//! other half of that trade: its address field and its form fields keep the
//! keyboard on the panel beside the page, so the page stays visible under it
//! and a key can be refused the moment the value is full. That means holding
//! the keyboard here and reading every key as it is tapped, which is what
//! [`Keyboard`] is for -- and holding the caret as well, because a field the
//! owner can only append to is a field they have to retype to fix a typo in the
//! middle.
//!
//! The `Keyboard` still owns the modifiers and the key names, so a key resolves
//! to the same character here as on any other screen of the reader. What it no
//! longer owns is the text: this field keeps the characters and the caret
//! together, because the two are one piece of state.

use kobo_sdk::keyboard::Typing;
use kobo_sdk::ActionId;
use kobo_ui::keyboard::{Keyboard, Pressed};
use kobo_ui::FieldKind;

/// A field drawn with its own keyboard, which sees every key.
#[derive(Clone, Default)]
pub(crate) struct InlineField {
    open: bool,
    keys: Keyboard,
    text: String,
    /// Where the next character goes, counted in characters rather than bytes,
    /// so a caret never lands inside a character.
    caret: usize,
    /// The keyboard can select the entire field. Moving the caret collapses
    /// that selection, and the next edit replaces it.
    selected: bool,
}

// It may hold a password.
impl std::fmt::Debug for InlineField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InlineField")
            .field("open", &self.open)
            .field("length", &self.text.len())
            .finish_non_exhaustive()
    }
}

impl InlineField {
    pub(crate) fn new(kind: FieldKind) -> Self {
        Self {
            open: false,
            keys: Keyboard::for_kind(kind),
            text: String::new(),
            caret: 0,
            selected: false,
        }
    }

    pub(crate) const fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) const fn caret(&self) -> usize {
        self.caret
    }

    pub(crate) const fn keyboard(&self) -> &Keyboard {
        &self.keys
    }

    /// Opens the field with `text` in it and the caret after the last
    /// character, which is where somebody editing what they typed last left
    /// it.
    pub(crate) fn open_with(&mut self, text: impl Into<String>) {
        self.clear();
        self.text = text.into();
        self.caret = self.text.chars().count();
        self.keys = Keyboard::for_kind(self.keys.kind());
        self.open = true;
    }

    pub(crate) fn close(&mut self) {
        self.clear();
        self.keys = Keyboard::for_kind(self.keys.kind());
        self.open = false;
    }

    /// Writes over the text before it is let go of.
    pub(crate) fn wipe(&mut self) {
        self.close();
    }

    /// Discard the value without closing the keyboard or changing modifiers.
    pub(crate) fn clear(&mut self) {
        kobo_page::control::wipe(&mut self.text);
        self.caret = 0;
        self.clear_selection();
    }

    pub(crate) fn select_all(&mut self) {
        self.caret = self.text.chars().count();
        self.selected = self.caret > 0;
    }

    pub(crate) fn selection(&self) -> Option<std::ops::Range<usize>> {
        self.selected.then_some(0..self.caret)
    }

    pub(crate) fn clear_selection(&mut self) {
        self.selected = false;
    }

    pub(crate) fn put_caret(&mut self, at: usize) {
        self.clear_selection();
        self.caret = at.min(self.text.chars().count());
    }

    /// Types `text` where the caret is, for a key that stands for more than one
    /// character such as the address bar's `.com`.
    pub(crate) fn insert(&mut self, text: &str) {
        if self.selected {
            self.clear();
        }
        let at = self.byte_offset();
        self.text.insert_str(at, text);
        self.caret += text.chars().count();
    }

    /// Applies a key tapped on the keyboard this field draws.
    ///
    /// Returns `None` for an action the field does not claim, so the caller can
    /// pass every action here first and handle its own afterwards.
    pub(crate) fn press(&mut self, action: ActionId) -> Option<Typing> {
        self.press_text(action, true)
    }

    /// The same, keeping the whitespace that is part of the value. A form's
    /// text is data, not a query, and trimming it would change what the site
    /// is sent.
    pub(crate) fn press_verbatim(&mut self, action: ActionId) -> Option<Typing> {
        self.press_text(action, false)
    }

    fn press_text(&mut self, action: ActionId, trim: bool) -> Option<Typing> {
        if !self.open {
            return None;
        }
        if action == kobo_sdk::action_id(CANCEL) {
            self.close();
            return Some(Typing::Cancelled);
        }
        if let Some(typing) = self.move_caret(action) {
            return Some(typing);
        }
        match self.keys.press(action)? {
            Pressed::Shifted => Some(Typing::Changed),
            Pressed::Edited => {
                // The field owns the text. Drain each key before the keyboard's
                // separate buffer fills up and starts repeating its last key.
                let typed = self.keys.text().chars().last();
                self.keys.clear();
                if let Some(character) = typed {
                    self.insert(character.encode_utf8(&mut [0; 4]));
                }
                Some(Typing::Changed)
            }
            Pressed::Submitted => {
                let text = if trim {
                    self.text.trim().to_owned()
                } else {
                    self.text.clone()
                };
                self.close();
                // An empty query is nothing to search for, so it cancels. An
                // empty form value is a value: the reader clearing a field and
                // saving it is how a site is told to forget what was there, and
                // cancelling would keep the old text.
                Some(if trim && text.is_empty() {
                    Typing::Cancelled
                } else {
                    Typing::Submitted(text)
                })
            }
        }
    }

    /// Moves the caret, or removes the character before it.
    fn move_caret(&mut self, action: ActionId) -> Option<Typing> {
        let length = self.text.chars().count();
        let name = |name: &str| action == kobo_sdk::action_id(name);
        if name("kb.select-all") {
            self.select_all();
        } else if name(BACKSPACE) || name("kb.delete") {
            if self.selected {
                self.clear();
            } else if name(BACKSPACE) && self.caret != 0 {
                self.caret -= 1;
                self.text.remove(self.byte_offset());
            } else if name("kb.delete") && self.caret < length {
                self.text.remove(self.byte_offset());
            }
        } else if name(LEFT) || name(HOME) {
            let at = if self.selected || name(HOME) {
                0
            } else {
                self.caret.saturating_sub(1)
            };
            self.put_caret(at);
        } else if name(RIGHT) || name(END) {
            let at = if self.selected || name(END) {
                length
            } else {
                self.caret + 1
            };
            self.put_caret(at);
        } else {
            return None;
        }
        Some(Typing::Changed)
    }

    pub(super) fn byte_offset(&self) -> usize {
        self.text
            .char_indices()
            .nth(self.caret)
            .map_or(self.text.len(), |(index, _)| index)
    }
}

/// The key names this field moves the caret with. They are the same names the
/// keyboard's own row of cursor keys carries, so a screen that draws them needs
/// no second set.
const LEFT: &str = "kb.left";
const RIGHT: &str = "kb.right";
const HOME: &str = "kb.home";
const END: &str = "kb.end";
const BACKSPACE: &str = "kb.backspace";
const CANCEL: &str = "kb.cancel";

#[test]
fn editing_past_the_keyboard_buffer_keeps_the_next_key() {
    let mut field = InlineField::default();
    field.open_with("");
    for _ in 0..kobo_ui::keyboard::MAX_TEXT {
        field.press(kobo_sdk::action_id("kb.r0c0"));
        field.press(kobo_sdk::action_id(BACKSPACE));
    }
    field.press(kobo_sdk::action_id("kb.r0c1"));
    let mut fresh = InlineField::default();
    fresh.open_with("");
    fresh.press(kobo_sdk::action_id("kb.r0c1"));
    assert!(!fresh.text().is_empty());
    assert_eq!(field.text(), fresh.text());
}

#[test]
fn ordinary_fields_keep_their_whitespace_and_only_replace_explicit_selections() {
    let mut field = InlineField::default();
    field.open_with(" α ");
    assert_eq!(field.selection(), None);
    field.press_verbatim(kobo_sdk::action_id("kb.r0c0"));
    assert_eq!(field.text(), " α q");
    field.select_all();
    assert_eq!(field.selection(), Some(0..4));
    field.press_verbatim(kobo_sdk::action_id("kb.shift"));
    assert_eq!(field.selection(), Some(0..4));
    field.insert(" β ");
    assert_eq!(field.text(), " β ");
    assert_eq!(field.caret(), 3);
    assert_eq!(field.selection(), None);
    field.select_all();
    field.put_caret(2);
    field.press_verbatim(kobo_sdk::action_id(BACKSPACE));
    assert_eq!(field.text(), "  ");
    assert!(matches!(
        field.press_verbatim(kobo_sdk::action_id("kb.enter")),
        Some(Typing::Submitted(text)) if text == "  "
    ));
}
