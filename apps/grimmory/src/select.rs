//! Ticking several books in the library and downloading them one after
//! another, and keeping one shelf's books on the Kobo. The reader fetches
//! one book at a time, so the rest wait here.

use crate::{
    api,
    model::{Entry, Format},
    offline::Goal,
    App, Tab, View,
};
use kobo_sdk::{action_id, ActionId, BannerLevel, Context, ScreenBuilder, TaskOutcome};

/// Books sent to download together.
#[derive(Debug, Default)]
pub struct Batch {
    /// Every book asked for, to count what was saved at the end.
    asked: Vec<u64>,
    /// The books not started yet, the next first.
    waiting: Vec<Entry>,
    /// The kept shelf, when the batch was its new books.
    shelf: Option<u64>,
}

impl Batch {
    /// Which book is under way, counting from one, and how many there are.
    #[must_use]
    pub fn place(&self) -> (usize, usize) {
        let total = self.asked.len();
        (total - self.waiting.len(), total)
    }
}

impl App {
    /// Whether the library is in select mode, where a tap ticks a book.
    pub(crate) fn selecting_books(&self) -> bool {
        self.selecting && self.tab == Tab::Library && self.current() == View::Home
    }

    /// A tap in the library while ticking books. `true` when it was taken.
    pub(crate) fn select_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id("select") {
            self.selecting = true;
            self.chosen.clear();
            self.notice = None;
            return true;
        }
        if !self.selecting_books() {
            return false;
        }
        if action == ActionId::BACK || action == action_id("select-done") {
            self.leave_select();
        } else if action == action_id("select-clear") {
            self.chosen.clear();
        } else if action == action_id("select-page") {
            let page = self.page_books.borrow().clone();
            for id in page {
                if !self.offline.has(id) && !self.chosen.contains(&id) {
                    self.chosen.push(id);
                }
            }
        } else if action == action_id("select-download") {
            self.download_chosen(context);
        } else {
            let page = self.page_books.borrow().clone();
            let Some(id) = page
                .into_iter()
                .find(|id| action == action_id(&format!("book-{id}")))
            else {
                // Page turns and tabs go on as usual.
                return false;
            };
            // A book already on this Kobo has nothing to download.
            if !self.offline.has(id) {
                match self.chosen.iter().position(|&chosen| chosen == id) {
                    Some(at) => {
                        self.chosen.remove(at);
                    }
                    None => self.chosen.push(id),
                }
            }
        }
        true
    }

    pub(crate) fn leave_select(&mut self) {
        self.selecting = false;
        self.chosen.clear();
    }

    fn download_chosen(&mut self, context: &mut Context) {
        if self.chosen.is_empty() {
            self.notice = Some((BannerLevel::Info, "Tick the books to download.".into()));
            return;
        }
        let entries: Vec<Entry> = self
            .chosen
            .iter()
            .filter_map(|&id| self.find_entry(id))
            .collect();
        self.leave_select();
        self.queue(context, entries, None);
    }

    /// Adds books to the batch, starting it if none is under way.
    fn queue(&mut self, context: &mut Context, entries: Vec<Entry>, kept: Option<u64>) {
        let batch = self.batch.get_or_insert_with(|| Batch {
            shelf: kept,
            ..Batch::default()
        });
        for entry in entries {
            if !batch.asked.contains(&entry.id) {
                batch.asked.push(entry.id);
                batch.waiting.push(entry);
            }
        }
        self.pump_batch(context);
    }

    /// Starts the next book of the batch once the reader is free, and says
    /// how it went once none are left.
    pub(crate) fn pump_batch(&mut self, context: &mut Context) {
        if self.batch.is_none() || self.offline.busy() || self.offline.is_open() {
            return;
        }
        let server = self.server().to_owned();
        let Some(batch) = &mut self.batch else {
            return;
        };
        while !batch.waiting.is_empty() {
            let entry = batch.waiting.remove(0);
            // A book that cannot start (too large, not a book this reader
            // opens, no room) is passed over and counted at the end.
            if !self.offline.has(entry.id)
                && self
                    .offline
                    .begin(context, &server, &entry, Goal::Keep)
                    .is_none()
            {
                self.notice = None;
                return;
            }
        }
        let total = batch.asked.len();
        let saved = batch
            .asked
            .iter()
            .filter(|&&id| self.offline.has(id))
            .count();
        let from = batch.shelf.map(|id| self.shelf_name(id));
        self.batch = None;
        self.notice = Some(summary(saved, total, false, from.as_deref()));
    }

    /// What a shelf is called, for the sentence about its books.
    fn shelf_name(&self, id: u64) -> String {
        self.shelves
            .iter()
            .find(|shelf| shelf.id == id)
            .map_or_else(
                || "your shelf".into(),
                |shelf| format!("the {} shelf", shelf.name),
            )
    }

    /// Starts or stops keeping the open shelf's books on this Kobo.
    pub(crate) fn toggle_kept_shelf(&mut self, context: &mut Context) {
        let id = self.shelf.id;
        if self.settings.kept_shelf == Some(id) {
            self.settings.kept_shelf = None;
            self.notice = Some((
                BannerLevel::Info,
                "New books on this shelf are no longer downloaded. Those already on this Kobo stay."
                    .into(),
            ));
        } else {
            self.settings.kept_shelf = Some(id);
            self.notice = Some((
                BannerLevel::Info,
                "Books on this shelf are downloaded whenever Grimmory opens.".into(),
            ));
            let entries = self.shelf.entries.clone();
            self.keep_shelf_books(context, id, &entries);
        }
        context
            .store()
            .save(crate::settings::KEY, self.settings.encode());
    }

    /// The kept shelf's books as the server listed them.
    pub(crate) fn kept_shelf_arrived(
        &mut self,
        context: &mut Context,
        id: u64,
        outcome: &TaskOutcome,
    ) {
        // Nothing is said when the shelf cannot be read: the owner did not
        // ask for it just now, and it is asked again at the next opening.
        if self.settings.kept_shelf != Some(id) {
            return;
        }
        if let TaskOutcome::Completed(bytes) = outcome {
            if let Ok(entries) = api::parse_books(bytes) {
                self.keep_shelf_books(context, id, &entries);
            }
        }
    }

    /// Downloads the books of a kept shelf that this Kobo does not have and
    /// can hold.
    fn keep_shelf_books(&mut self, context: &mut Context, id: u64, entries: &[Entry]) {
        let wanted: Vec<Entry> = entries
            .iter()
            .filter(|entry| keepable(entry) && !self.offline.has(entry.id))
            .cloned()
            .collect();
        if !wanted.is_empty() {
            self.queue(context, wanted, Some(id));
        }
    }

    /// Stops the batch and the book of it under way.
    pub(crate) fn stop_batch(&mut self, context: &mut Context) {
        let Some(batch) = self.batch.take() else {
            return;
        };
        if batch.asked.iter().any(|&id| self.offline.working_on(id)) {
            self.offline.cancel(context);
        }
        let saved = batch
            .asked
            .iter()
            .filter(|&&id| self.offline.has(id))
            .count();
        self.notice = Some(summary(saved, batch.asked.len(), true, None));
    }

    /// The bar at the foot of the library in select mode, or nothing.
    pub(crate) fn select_foot(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if !self.selecting_books() {
            return screen;
        }
        let count = u32::try_from(self.chosen.len()).unwrap_or(u32::MAX);
        let clear = if self.chosen.is_empty() {
            ("select-page", "Select page")
        } else {
            ("select-clear", "Clear")
        };
        screen.selection_bar(
            count,
            [
                ("select-download", "Download"),
                clear,
                ("select-done", "Done"),
            ],
        )
    }
}

/// Whether a book is one this reader downloads: one it opens, and small
/// enough to keep. A kept shelf passes over the rest without trying, so
/// they are not tried again at every opening.
fn keepable(entry: &Entry) -> bool {
    entry.format.readable()
        && (entry.format == Format::Comic
            || entry.size_kb.saturating_mul(1024) <= crate::books::MAX_BYTES as u64)
}

/// What a finished or stopped batch says, naming the shelf it was from.
fn summary(saved: usize, total: usize, stopped: bool, from: Option<&str>) -> (BannerLevel, String) {
    let books = |n: usize| {
        let books = if n == 1 { "book" } else { "books" };
        from.map_or_else(|| books.to_owned(), |from| format!("{books} from {from}"))
    };
    if stopped {
        (
            BannerLevel::Info,
            format!(
                "Downloads stopped. {saved} of {total} {} saved.",
                books(total)
            ),
        )
    } else if saved == total {
        (
            BannerLevel::Success,
            format!("{total} {} saved for reading without Wi-Fi.", books(total)),
        )
    } else {
        (
            BannerLevel::Attention,
            format!(
                "{saved} of {total} {} saved. Open the others to see why they could not be downloaded.",
                books(total)
            ),
        )
    }
}
