//! What holding a finger on an app brings up, as a phone does: open it, read
//! about it, or take it off the reader.
//!
//! It goes by the app's name and never by its place. The list can change
//! while the menu is up, and what is removed has to be what the menu named.

use crate::{action_id, ActionId, Context, Glyph, Launcher, ScreenBuilder, View, ENTRIES, STORE};

const OPEN: &str = "held-open";
const MOVE: &str = "held-move";
const ABOUT: &str = "held-about";
const REMOVE: &str = "held-remove";

/// The app whose menu is open.
#[derive(Debug, Default)]
pub struct Held {
    /// Which app it is about, by name.
    name: Option<String>,
}

impl Held {
    pub fn is_up(&self) -> bool {
        self.name.is_some()
    }
}

/// The action holding an app's icon raises.
pub fn holding(name: &str) -> String {
    format!("hold-{name}")
}

impl Launcher {
    fn held_index(&self) -> Option<usize> {
        let name = self.held.name.as_deref()?;
        (0..self.entry_count()).find(|&index| self.entry_name(index) == name)
    }

    /// The screen with the menu over it, if an app is held.
    pub(crate) fn under_held(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let Some(index) = self.held_index() else {
            return screen;
        };
        let entry = self.entry(index);
        let mut items = vec![(OPEN, "Open", entry.glyph)];
        if self.can_move(&entry.name) {
            items.push((MOVE, "Move on Home", Glyph::Grid));
        }
        if entry.name != ENTRIES[STORE].name {
            items.push((ABOUT, "App info", Glyph::Download));
        }
        if ENTRIES.get(index).is_none() {
            items.push((REMOVE, "Remove", Glyph::Trash));
        }
        screen.modal(entry.title, |dialog| {
            dialog.rows(
                items
                    .into_iter()
                    .map(|(name, label, glyph)| (name, label, "", glyph)),
            )
        })
    }

    /// Everything a hold and its menu do. Returns whether `action` was one of
    /// their own.
    pub(crate) fn held_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if !matches!(self.view, View::Home) {
            return false;
        }
        if let Some(name) = self.app_held(context, action) {
            self.held = Held { name: Some(name) };
            self.show(context);
            return true;
        }
        let Some(index) = self.held_index() else {
            return false;
        };
        let removable = ENTRIES.get(index).is_none();
        let name = self.entry_name(index).to_owned();
        self.held = Held::default();
        if action == action_id(OPEN) {
            self.view = View::Starting(index);
            self.show(context);
            context.launch(name);
        } else if action == action_id(MOVE) && self.can_move(&name) {
            self.move_held(name);
        } else if action == action_id(ABOUT) {
            self.about(context, &name);
        } else if removable && action == action_id(REMOVE) {
            // Only the Store can uninstall. Let it ask, over the named app.
            self.store_page(context, &format!("remove-{name}"));
        }
        // Anything else puts the menu away, as a tap beside it does.
        self.show(context);
        true
    }

    /// The app's own page in the Store.
    pub(crate) fn about(&mut self, context: &mut Context, name: &str) {
        self.store_page(context, &format!("app-{name}"));
    }

    fn store_page(&mut self, context: &mut Context, place: &str) {
        self.view = View::Starting(STORE);
        self.show(context);
        context.launch_at(ENTRIES[STORE].name, place);
    }

    /// The app a finger is held on, on the drawn page or on the grid.
    fn app_held(&self, context: &Context, action: ActionId) -> Option<String> {
        if let Some((x, y)) = action.picture_hold() {
            let drawn = self.drawn.as_ref().filter(|_| self.draws_home(context))?;
            // What is over another comes after it, and has the finger.
            let link = drawn.links.iter().rev().find(|link| {
                link.action != ActionId::PICTURE_HOLD
                    && (link.x..link.x + link.width).contains(&x)
                    && (link.y..link.y + link.height).contains(&y)
            })?;
            return (0..self.entry_count())
                .map(|index| self.entry_name(index))
                .find(|name| link.action == action_id(&crate::opening(name)))
                .map(str::to_owned);
        }
        (0..self.entry_count())
            .map(|index| self.entry_name(index))
            .find(|name| action == action_id(&holding(name)))
            .map(str::to_owned)
    }
}
