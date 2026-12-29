//! Connected keyboards edit the same active field as the on-screen keys.

use super::{Browser, LibraryState, View};
use kobo_sdk::{action_id, ActionId, Context, Key, KeyPress, KoboApp};

impl Browser {
    pub(super) fn browser_key(&mut self, context: &mut Context, press: KeyPress) {
        // A dialog covering a field must not let input through to that field.
        if self.listening.is_open()
            || self.downloads.visible
            || self.page_says.is_some()
            || self.asks_to_clear
            || self.companion.help
            || self.library_state == LibraryState::ConfirmClear
            || self.live.is_some()
        {
            return;
        }
        if press.repeat
            && !matches!(
                press.key,
                Key::Backspace | Key::Delete | Key::Left | Key::Right
            )
        {
            return;
        }

        let shortcut = (press.modifiers.control || press.modifiers.command)
            && !press.modifiers.alt
            && !press.modifiers.shift;
        if shortcut
            && matches!(press.key, Key::Character('l' | 'L'))
            && self.filling.is_none()
            && !self.form_entry.is_open()
            && matches!(
                self.view,
                View::Start
                    | View::Page
                    | View::Loading(_)
                    | View::Failed(..)
                    | View::Unsupported(..)
            )
        {
            let focus = if self.address.is_open() {
                "kb.select-all"
            } else {
                "edit-address"
            };
            self.on_action(context, action_id(focus));
            return;
        }

        if !self.address.is_open()
            && !self.form_entry.is_open()
            && !self
                .filling
                .as_ref()
                .is_some_and(|f| f.keyboard().is_some())
        {
            return;
        }

        if let Some(character) = press.typed() {
            if character.is_control() {
                return;
            }
            let mut buffer = [0; 4];
            let text = character.encode_utf8(&mut buffer);
            if self.filling.is_some() {
                self.filling_text(context, text);
            } else if self.form_entry.is_open() {
                self.handle_form_entry(context, ActionId(0), Some(text));
            } else {
                if let Some(page) = &mut self.scripted {
                    page.hears_a_key();
                }
                self.address.insert(text);
                self.show(context);
            }
            return;
        }

        let action = match press.key {
            Key::Character('a' | 'A') if shortcut => "kb.select-all",
            _ if press.modifiers.is_shortcut() => return,
            Key::Home => "kb.home",
            Key::End => "kb.end",
            Key::Left => "kb.left",
            Key::Right => "kb.right",
            Key::Backspace => "kb.backspace",
            Key::Delete => "kb.delete",
            Key::Enter => "kb.enter",
            Key::Escape => "kb.cancel",
            _ => return,
        };
        self.on_action(context, action_id(action));
    }
}
