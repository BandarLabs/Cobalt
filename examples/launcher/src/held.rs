//! What holding a finger on an app brings up, as a phone does: open it, read
//! about it, or take it off the reader.
//!
//! It goes by the app's name and never by its place. The list can change
//! while the menu is up, and what is removed has to be what the menu named.

use crate::{action_id, ActionId, Context, Glyph, Launcher, ScreenBuilder, View, ENTRIES, STORE};

const OPEN: &str = "held-open";
const ABOUT: &str = "held-about";
const REMOVE: &str = "held-remove";
const CONFIRM: &str = "held-confirm";
const KEEP: &str = "held-keep";

/// The menu, and the removal that may come of it.
#[derive(Debug, Default)]
pub struct Held {
    /// Which app it is about, by name.
    name: Option<String>,
    /// Whether it has got as far as asking about a removal.
    asking: bool,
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
        if self.held.asking {
            return screen.confirm(
                format!("Remove {}?", entry.title),
                "Your data stays on this reader in case you install it again.",
                (CONFIRM, "Remove"),
                (KEEP, "Keep"),
            );
        }
        let mut items = vec![(OPEN, "Open", entry.glyph)];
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
            self.held = Held {
                name: Some(name),
                asking: false,
            };
            self.show(context);
            return true;
        }
        let Some(index) = self.held_index() else {
            return false;
        };
        if action == action_id(REMOVE) {
            self.held.asking = true;
            self.show(context);
            return true;
        }
        let name = self.entry_name(index).to_owned();
        self.held = Held::default();
        if action == action_id(OPEN) {
            self.view = View::Starting(index);
            self.show(context);
            context.launch(name);
        } else if action == action_id(ABOUT) {
            self.about(context, &name);
        } else if action == action_id(CONFIRM) {
            context.applications().uninstall(name);
        }
        // Anything else puts the menu away, as a tap beside it does.
        self.show(context);
        true
    }

    /// The app's own page in the Store.
    pub(crate) fn about(&mut self, context: &mut Context, name: &str) {
        self.view = View::Starting(STORE);
        self.show(context);
        context.launch_at(ENTRIES[STORE].name, &format!("app-{name}"));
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
