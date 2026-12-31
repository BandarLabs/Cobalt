//! What holding a finger on a book or an article brings up: what it is, and
//! what can be done with it.
//!
//! One dialog for both. The three dots on an article's row open the same one,
//! so the actions have a control that can be seen as well as the hold, which
//! nothing on the panel mentions.
//!
//! Everything here goes by library id and never by place: a listing that
//! arrives while the dialog is up, from a Sync, moves everything along, and
//! what is deleted has to be what the dialog named.

use crate::{
    action_id, articles, clock_now, ActionId, BannerLevel, Books, Context, DeviceResult, Document,
    Glyph, Kept, Kind, ScreenBuilder, Shelf, View, RECENT,
};

pub const OPEN: &str = "held-open";
pub const MARK_READ: &str = "article-read";
pub const MARK_UNREAD: &str = "article-unread";
pub const ARCHIVE: &str = "article-archive";
pub const RESTORE: &str = "article-restore";
pub const DELETE: &str = "held-delete";
pub const CONFIRM: &str = "confirm-delete";
pub const KEEP: &str = "keep-held";

/// The dialog, and the delete that may come of it.
#[derive(Debug, Default)]
pub struct State {
    /// What the dialog is about, by library id.
    pub open: Option<String>,
    /// Whether it has got as far as asking about a delete, which cannot be
    /// undone.
    pub asking: bool,
    /// What a delete did not go through for, said once on the shelf.
    pub failed: Option<String>,
}

/// The action holding the document at `index` raises.
pub fn action(index: usize) -> String {
    format!("held-{index}")
}

/// Why a listed book cannot be deleted from Books, or `None` when it can.
///
/// Books deletes what the owner copied onto the card or a computer delivered
/// there. The rest has an owner of its own that would put the file back or
/// lose count of it, so the dialog says where to go instead of offering a
/// delete that would be refused.
fn kept_by(document: &Document) -> Option<&'static str> {
    if document.kind == Kind::Kepub || !document.on_card {
        return Some("Kobo Store books are managed in the Kobo reader.");
    }
    match document.id.split_once('/').map(|(root, _)| root) {
        Some("0" | "2") => None,
        Some("3") => Some("Shared from your computer. To delete it, remove it there."),
        Some("1") => Some("Saved by another Cobalt app. To delete it, open that app."),
        _ => Some("This book is managed in the Kobo reader."),
    }
}

/// A file size in the unit that leaves a number worth reading.
fn size(bytes: u32) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KB", bytes.div_ceil(1024))
    } else {
        crate::megabytes(bytes)
    }
}

impl Books {
    fn held_document(&self) -> Option<&Document> {
        let id = self.held.open.as_deref()?;
        self.documents.iter().find(|document| document.id == id)
    }

    /// The screen with the dialog over it, if something is held.
    pub(crate) fn under_held(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let Some(document) = self.held_document() else {
            return screen;
        };
        let article = articles::is_article(&document.id);
        if self.held.asking {
            let (question, delete, keep) = if article {
                ("Delete this article?", "Delete article", "Keep article")
            } else {
                ("Delete this book?", "Delete book", "Keep book")
            };
            return screen.confirm(
                question,
                format!("{} is removed from this reader.", document.title),
                (CONFIRM, delete),
                (KEEP, keep),
            );
        }
        let facts = self.held_facts(document);
        let mut items = vec![(OPEN, "Open", Glyph::Book)];
        if article {
            let kept = self.kept(&document.id);
            items.push(if kept.read {
                (MARK_UNREAD, "Mark unread", Glyph::News)
            } else {
                (MARK_READ, "Mark read", Glyph::Check)
            });
            items.push(if kept.archived {
                (RESTORE, "Move back to Articles", Glyph::Folder)
            } else {
                (ARCHIVE, "Archive", Glyph::Folder)
            });
        }
        let elsewhere = kept_by(document);
        if elsewhere.is_none() {
            items.push((DELETE, "Delete", Glyph::Trash));
        }
        screen.modal(document.title.clone(), |dialog| {
            let dialog = dialog.facts(facts);
            let dialog = match elsewhere {
                Some(reason) => dialog.secondary(reason),
                None => dialog,
            };
            dialog.rows(
                items
                    .into_iter()
                    .map(|(name, label, glyph)| (name, label, "", glyph)),
            )
        })
    }

    /// What is known about a book or an article, and nothing that is not: a
    /// line reading "Author: unknown" tells the owner only that Books looked.
    fn held_facts(&self, document: &Document) -> Vec<(&'static str, String)> {
        let mut facts = Vec::new();
        let place = self
            .recent
            .iter()
            .find(|recent| recent.id == document.id && recent.opened())
            .map(|recent| match (recent.page, recent.pages) {
                (0, _) => "In progress".to_owned(),
                (page, pages) if page >= pages => "Finished".to_owned(),
                (page, pages) => format!("Page {page} of {pages}"),
            });
        if articles::is_article(&document.id) {
            let kept = self.kept(&document.id);
            if let Some(site) = kept.site.as_deref() {
                facts.push(("From", crate::drawable(site)));
            }
            if let Some(when) = kept
                .saved
                .zip(clock_now())
                .and_then(|(saved, now)| kobo_sdk::when::spoken(saved, now))
            {
                facts.push(("Saved", when));
            }
            let read = if kept.read { "Read" } else { "Unread" };
            facts.push(("Reading", place.unwrap_or_else(|| read.to_owned())));
        } else {
            if let Some(author) = &document.author {
                facts.push(("Author", author.clone()));
            }
            facts.push((
                "Reading",
                if document.on_card {
                    place.unwrap_or_else(|| "Not started".to_owned())
                } else {
                    "Not downloaded".to_owned()
                },
            ));
            facts.push(("Format", document.kind.name().to_owned()));
        }
        if document.bytes > 0 {
            facts.push(("Size", size(document.bytes)));
        }
        facts
    }

    /// Says, once, that a delete did not go through.
    pub(crate) fn delete_notice(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let Some(id) = self.held.failed.as_deref() else {
            return screen;
        };
        screen.banner(
            BannerLevel::Error,
            if articles::is_article(id) {
                "That article could not be deleted. Try again."
            } else {
                "That book could not be deleted. Try again."
            },
        )
    }

    /// A hold, the dots on an article's row, or an answer to the dialog.
    /// Returns whether the action was one of them.
    pub(crate) fn held_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        let failed = self.held.failed.take().is_some();
        if !matches!(self.view, View::Home | View::Shelf(_)) {
            return false;
        }
        if self.held_document().is_none() {
            self.held = State::default();
            // Over a page of the magazine the failure is said in a dialog,
            // so leaving that is all Back means.
            let left = action == action_id(KEEP) || action == ActionId::BACK;
            if failed && left && matches!(self.view, View::Shelf(pile) if self.shows_magazine(pile))
            {
                self.show(context);
                return true;
            }
            return self.take_hold(context, action);
        }
        let Some(id) = self.held.open.clone() else {
            return false;
        };
        if self.held.asking {
            if action == action_id(CONFIRM) {
                context.device().remove_document(id);
            }
            // Anything else, Back among it, keeps what was asked about.
            self.held = State::default();
            self.show(context);
            return true;
        }
        if action == action_id(DELETE) {
            self.held.asking = true;
            self.show(context);
            return true;
        }
        self.held.open = None;
        let index = self.documents.iter().position(|document| document.id == id);
        if action == action_id(OPEN) {
            if let Some(index) = index {
                self.open_document(context, index);
            }
            return true;
        }
        let change: Option<fn(&mut Kept)> = match action {
            action if action == action_id(MARK_READ) => Some(|kept| kept.read = true),
            action if action == action_id(MARK_UNREAD) => Some(|kept| kept.read = false),
            action if action == action_id(ARCHIVE) => Some(|kept| kept.archived = true),
            action if action == action_id(RESTORE) => Some(|kept| kept.archived = false),
            _ => None,
        };
        if let Some((change, index)) = change.zip(index) {
            self.mark(context, index, change);
        }
        self.show(context);
        true
    }

    fn take_hold(&mut self, context: &mut Context, held: ActionId) -> bool {
        let row = match self.view {
            View::Shelf(pile @ (Shelf::Articles | Shelf::Archive)) => {
                let members = self.members(pile);
                (0..members.len())
                    .find(|row| held == action_id(&format!("article-menu-{row}")))
                    .map(|row| members[row])
            }
            _ => None,
        };
        let index = row
            .or_else(|| (0..self.documents.len()).find(|&index| held == action_id(&action(index))));
        let index = index.or_else(|| {
            let id = self
                .held_on_page(context, held)
                .or_else(|| self.held_on_drawn(context, held))?;
            self.documents.iter().position(|document| document.id == id)
        });
        let Some(index) = index else {
            return false;
        };
        self.library.menu = None;
        self.held.open = Some(self.documents[index].id.clone());
        self.show(context);
        true
    }

    /// The runtime's answer to a delete. The book leaves the shelf only once
    /// the file is gone, so a refusal never hides one that is still there.
    ///
    /// The place it was left at is kept with every other, so a book deleted
    /// for room and copied back later opens where it was.
    pub(crate) fn removed(&mut self, context: &mut Context, id: &str, result: &DeviceResult) {
        if matches!(result, DeviceResult::Done) {
            self.documents.retain(|document| document.id != id);
            self.recent.retain(|recent| recent.id != id);
            self.covers.remove(id);
            self.lettered.remove(id);
            if let Some(kept) = self.articles.kept.remove(id) {
                if kept.read {
                    self.days.article_gone(kept.words.unwrap_or(0));
                    self.keep_days(context, true);
                }
                self.save_articles(context);
            }
            context.store().save(RECENT, self.recent_record());
        } else {
            self.held.failed = Some(id.to_owned());
        }
        if matches!(self.view, View::Home | View::Shelf(_)) {
            self.show(context);
        }
    }
}
