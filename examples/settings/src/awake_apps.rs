//! The applications the owner let keep the reader awake, and the way to take
//! that back.
//!
//! The runtime asks once and writes a yes down in Settings' own saved state,
//! see [`kobo_policy::awake`]. An answer that stands for good has to be
//! somewhere it can be found again, so it is listed beside the sleep choices
//! it makes an exception to. Turning a switch off writes the list without
//! that application, and the runtime asks again the next time it wants to.
use super::{
    action_id, page_controls, ActionId, BannerLevel, Context, Glyph, RowLead, Screen,
    ScreenBuilder, StoreResult, MORE, PREVIOUS,
};
use kobo_policy::awake::{decode, encode, Agreed, KEY};
use std::ops::Range;

pub const OPEN: &str = "awake-apps-open";
const TITLE: &str = "Apps that stay awake";
/// The longest list of names the row on Battery & sleep spells out.
const NAMED: usize = 28;

/// One application on the page. One that was just switched off stays where it
/// is until the page is opened again, so a slip of the finger is put right
/// by the same switch.
#[derive(Clone, Debug)]
struct Entry {
    app: Agreed,
    on: bool,
}

#[derive(Default)]
pub struct AwakeApps {
    entries: Vec<Entry>,
    /// The entry whose save has not been answered. Further taps wait for it,
    /// so a refusal can only ever undo one of them.
    saving: Option<usize>,
    refused: bool,
    page: usize,
}

fn name_of(index: usize) -> String {
    format!("awake-app-{index}")
}

impl AwakeApps {
    pub fn load(context: &mut Context) {
        context.store().load(KEY);
    }

    pub fn open(&mut self, context: &mut Context) {
        self.page = 0;
        self.refused = false;
        Self::load(context);
    }

    /// Whether the answer was the runtime's list, and if so takes it. Not
    /// while a switch is being saved: the answer to a question asked before
    /// the tap would undo it on the page.
    pub fn on_load(&mut self, key: &str, result: &StoreResult) -> bool {
        if key != KEY {
            return false;
        }
        if self.saving.is_some() {
            return true;
        }
        let kept = match result {
            StoreResult::Loaded {
                value: Some(value), ..
            } => decode(value),
            _ => Vec::new(),
        };
        self.entries = kept
            .into_iter()
            .map(|app| Entry { app, on: true })
            .collect();
        true
    }

    pub fn saved(&mut self, result: &StoreResult) {
        let Some(index) = self.saving.take() else {
            return;
        };
        self.refused = !matches!(result, StoreResult::Saved { .. });
        if self.refused {
            if let Some(entry) = self.entries.get_mut(index) {
                entry.on = !entry.on;
            }
        }
    }

    /// The way in from the sleep choices, once there is something to list.
    pub fn row(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let names: Vec<&str> = self
            .entries
            .iter()
            .filter(|entry| entry.on)
            .map(|entry| entry.app.name.as_str())
            .collect();
        if names.is_empty() {
            return screen;
        }
        // Held to one line. Names that wrapped pushed the row off the foot
        // of a panel held sideways in large type.
        let line = names.join(", ");
        let summary = if names.len() > 2 || line.chars().count() > NAMED {
            match names.len() {
                1 => "1 app".to_owned(),
                count => format!("{count} apps"),
            }
        } else {
            line
        };
        screen.rows([(OPEN, TITLE, summary, RowLead::Icon(Glyph::Grid))])
    }

    fn listing(&self, range: Range<usize>) -> ScreenBuilder {
        let mut screen = ScreenBuilder::new("settings-awake-apps")
            .top_bar(TITLE)
            .owns_back(true);
        if self.refused {
            screen = screen.banner(BannerLevel::Error, "Could not be saved");
        }
        for index in range {
            let entry = &self.entries[index];
            screen = screen.toggle(
                name_of(index),
                &entry.app.name,
                if entry.on {
                    "Auto-sleep is off while it is in use"
                } else {
                    "Asks before it turns auto-sleep off"
                },
                entry.on,
            );
        }
        screen
    }

    /// As many switches to a page as this panel holds at its text size.
    fn pages(&self, context: &Context) -> Vec<Range<usize>> {
        let metrics = context.metrics();
        let fits = |range| {
            !page_controls(self.listing(range), 0, 2)
                .build()
                .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
                .has_errors()
        };
        let mut pages = Vec::new();
        let mut start = 0;
        while start < self.entries.len() {
            let mut end = start + 1;
            let mut next = end + 1;
            while next <= self.entries.len() && fits(start..next) {
                end = next;
                next += 1;
            }
            pages.push(start..end);
            start = end;
        }
        pages
    }

    pub fn screen(&self, context: &Context) -> Screen {
        let pages = self.pages(context);
        let page = self.page.min(pages.len().saturating_sub(1));
        let Some(range) = pages.get(page) else {
            return self
                .listing(0..0)
                .text("No app keeps the reader awake.")
                .build();
        };
        let screen = self.listing(range.clone());
        if pages.len() > 1 {
            page_controls(screen, page, pages.len()).build()
        } else {
            screen.build()
        }
    }

    /// Whether the tap was this page's to answer.
    pub fn on_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id(MORE) || action == action_id(PREVIOUS) {
            let last = self.pages(context).len().saturating_sub(1);
            self.page = if action == action_id(MORE) {
                (self.page + 1).min(last)
            } else {
                self.page.saturating_sub(1)
            };
            return true;
        }
        let tapped = (0..self.entries.len()).find(|index| action == action_id(&name_of(*index)));
        let Some(index) = tapped else {
            return false;
        };
        if self.saving.is_none() {
            self.entries[index].on = !self.entries[index].on;
            self.saving = Some(index);
            self.refused = false;
            let kept: Vec<Agreed> = self
                .entries
                .iter()
                .filter(|entry| entry.on)
                .map(|entry| entry.app.clone())
                .collect();
            context.store().save(KEY, encode(&kept));
        }
        true
    }
}
