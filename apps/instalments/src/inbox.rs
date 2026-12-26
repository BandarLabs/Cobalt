//! Books sent from a computer with `kobo send FILE --to instalments`.

use crate::novels::Novel;
use crate::{own, App, Place};
use kobo_inbox::Sent;
use kobo_sdk::prelude::*;
use kobo_sdk::BannerLevel;
use std::collections::VecDeque;

/// The largest file taken, which is what the computer is told as well.
const MOST: usize = 4 * 1024 * 1024;

/// What is on its way from the files the computer left.
#[derive(Default)]
pub(crate) enum Coming {
    #[default]
    Nothing,
    List(ShelfDownload),
    File(Sent, ShelfDownload),
    /// Read, and its own copy is being written. The sent file stays until
    /// that is done.
    Kept(Sent),
}

#[derive(Default)]
pub(crate) struct Inbox {
    pub(crate) coming: Coming,
    waiting: VecDeque<Sent>,
    /// The books kept since the app was opened.
    arrived: Vec<u32>,
}

/// Something to say about a book that was sent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Note {
    pub(crate) level: BannerLevel,
    pub(crate) words: String,
}

impl App {
    /// Looks for files that arrived since last time. Done when the app is
    /// opened or comes back to the front, since that is when somebody who has
    /// just sent one is looking.
    pub(crate) fn look_for_sent(&mut self, context: &mut Context) {
        if !self.can_take() || !self.inbox.waiting.is_empty() {
            return;
        }
        let mut list = ShelfDownload::new(kobo_inbox::MANIFEST).at_most(kobo_inbox::MAX_MANIFEST);
        list.start(context);
        self.inbox.coming = Coming::List(list);
    }

    /// Takes a shelf answer if it is about a sent file, and says whether it
    /// was.
    pub(crate) fn sent_answer(
        &mut self,
        context: &mut Context,
        name: &str,
        result: &StoreResult,
    ) -> bool {
        match std::mem::take(&mut self.inbox.coming) {
            Coming::List(mut list) if name == kobo_inbox::MANIFEST => {
                match list.advance(context, result) {
                    ShelfProgress::Done => {
                        self.inbox.waiting = kobo_inbox::decode(&list.take())
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|sent| own::KINDS.contains(&sent.kind.as_str()))
                            .filter(|sent| self.saved.book(own::number(&sent.sha256)).is_none())
                            .collect();
                        self.next_sent(context);
                    }
                    // Nothing has ever been sent, which is how most readers
                    // are.
                    ShelfProgress::Failed(_) => {}
                    ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                        self.inbox.coming = Coming::List(list);
                    }
                }
                true
            }
            Coming::File(sent, mut file) if name == sent.file => {
                match file.advance(context, result) {
                    ShelfProgress::Done => self.take_sent(context, sent, &file.take()),
                    // The list still names files that were read and removed.
                    ShelfProgress::Failed(_) => self.next_sent(context),
                    ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                        self.inbox.coming = Coming::File(sent, file);
                    }
                }
                true
            }
            other => {
                self.inbox.coming = other;
                false
            }
        }
    }

    pub(crate) fn next_sent(&mut self, context: &mut Context) {
        if !self.can_take() {
            return;
        }
        if let Some(sent) = self.inbox.waiting.pop_front() {
            let mut file = ShelfDownload::new(sent.file.clone()).at_most(MOST);
            file.start(context);
            self.inbox.coming = Coming::File(sent, file);
            return;
        }
        // All of them are here. One is shown by itself, several as a list.
        match std::mem::take(&mut self.inbox.arrived)[..] {
            [] => return,
            [id] => {
                self.go_home();
                self.go(Place::Novel(id));
            }
            _ => {
                self.go_home();
                self.go(Place::Shelf(crate::shelves::Shelf::Here));
            }
        }
        self.show(context);
    }

    fn take_sent(&mut self, context: &mut Context, sent: Sent, bytes: &[u8]) {
        let id = own::number(&sent.sha256);
        match own::read(id, &sent.title, &sent.kind, bytes) {
            Ok((novel, whole)) => {
                self.getting = Some(novel);
                self.inbox.coming = Coming::Kept(sent);
                self.keep_whole(context, whole);
            }
            Err(words) => {
                self.note = Some(Note {
                    level: BannerLevel::Error,
                    words: format!("{} {words}", sent.title),
                });
                // Reading it again tomorrow would say the same thing again.
                context.shelf().remove(sent.file);
                self.next_sent(context);
                self.show(context);
            }
        }
    }

    /// The app has its own copy, so the file it was sent as can go.
    pub(crate) fn sent_kept(&mut self, context: &mut Context, id: u32) {
        if let Coming::Kept(sent) = std::mem::take(&mut self.inbox.coming) {
            context.shelf().remove(sent.file);
        }
        self.inbox.arrived.push(id);
        self.next_sent(context);
    }

    pub(crate) fn sent_not_kept(&mut self, context: &mut Context, advice: &str) {
        let title = self
            .getting
            .take()
            .map_or_else(String::new, |novel: Novel| novel.title);
        self.inbox.coming = Coming::Nothing;
        self.note = Some(Note {
            level: BannerLevel::Error,
            words: format!("{title} was not kept. {advice}"),
        });
        self.inbox.waiting.clear();
        self.next_sent(context);
    }
}
