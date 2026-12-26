//! Lists of feeds sent from a computer with `kobo send FILE --to morningpaper`.

use crate::{Note, Paperboy, CHOICES};
use kobo_inbox::Sent;
use kobo_sdk::{BannerLevel, Context, ShelfDownload, ShelfProgress, StoreResult};
use std::collections::VecDeque;

/// What is being read from the files the computer left.
#[derive(Default)]
pub struct Inbox {
    list: Option<ShelfDownload>,
    waiting: VecDeque<Sent>,
    file: Option<(Sent, ShelfDownload)>,
    /// Files whose feeds are in the choices being saved now. They are removed
    /// once the save has been confirmed and not before, so a reader that is
    /// switched off in between still has the list.
    read: Vec<String>,
}

impl Paperboy {
    /// Looks for files that arrived since last time. Done whenever the app is
    /// opened or comes back to the front, since that is when somebody who has
    /// just sent one is looking.
    pub fn look_for_sent(&mut self, context: &mut Context) {
        if self.inbox.list.is_some() || self.inbox.file.is_some() || !self.inbox.waiting.is_empty()
        {
            return;
        }
        let mut list = ShelfDownload::new(kobo_inbox::MANIFEST).at_most(kobo_inbox::MAX_MANIFEST);
        list.start(context);
        self.inbox.list = Some(list);
    }

    /// Takes a shelf answer if it is about a sent file. Returns whether it was.
    pub fn sent_shelf(&mut self, context: &mut Context, name: &str, result: &StoreResult) -> bool {
        if name == kobo_inbox::MANIFEST {
            if let Some(list) = &mut self.inbox.list {
                match list.advance(context, result) {
                    ShelfProgress::Done => {
                        let bytes = self
                            .inbox
                            .list
                            .take()
                            .map(ShelfDownload::take)
                            .unwrap_or_default();
                        self.inbox.waiting = kobo_inbox::decode(&bytes)
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|sent| sent.kind == "opml")
                            .collect();
                        self.next_sent(context);
                    }
                    // Nothing has ever been sent, which is how most readers
                    // are.
                    ShelfProgress::Failed(_) => self.inbox.list = None,
                    ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {}
                }
            }
            return true;
        }
        let Some((sent, file)) = &mut self.inbox.file else {
            return false;
        };
        if sent.file != name {
            return false;
        }
        match file.advance(context, result) {
            ShelfProgress::Done => {
                if let Some((sent, file)) = self.inbox.file.take() {
                    self.add_sent(context, &sent, &file.take());
                }
                self.next_sent(context);
            }
            // The list still names files that were read and removed.
            ShelfProgress::Failed(_) => {
                self.inbox.file = None;
                self.next_sent(context);
            }
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {}
        }
        true
    }

    fn next_sent(&mut self, context: &mut Context) {
        // The choices have to be known before feeds are added to them, or the
        // ones already made would be written over.
        if !self.loaded.choices || self.inbox.file.is_some() {
            return;
        }
        if let Some(sent) = self.inbox.waiting.pop_front() {
            let mut file = ShelfDownload::new(sent.file.clone()).at_most(kobo_opml::LIMIT);
            file.start(context);
            self.inbox.file = Some((sent, file));
        }
    }

    /// Goes on with files that were waiting for the choices to be read.
    pub fn resume_sent(&mut self, context: &mut Context) {
        self.next_sent(context);
    }

    fn add_sent(&mut self, context: &mut Context, sent: &Sent, bytes: &[u8]) {
        match kobo_opml::parse(bytes) {
            Ok(import) => {
                let added = self.choices.add(&import.feeds);
                self.note = Some(Note {
                    level: if added > 0 {
                        BannerLevel::Success
                    } else {
                        BannerLevel::Info
                    },
                    words: match added {
                        0 => format!("Every feed in {} is already on your list.", sent.title),
                        1 => format!("1 feed added from {}.", sent.title),
                        _ => format!("{added} feeds added from {}.", sent.title),
                    },
                });
                self.inbox.read.push(sent.file.clone());
                context.store().save(CHOICES, self.choices.encode());
                self.show_added(context);
            }
            Err(words) => {
                self.note = Some(Note {
                    level: BannerLevel::Error,
                    words: format!("{}: {words}", sent.title),
                });
                // Reading it again tomorrow would say the same thing again.
                context.shelf().remove(sent.file.clone());
                self.show_added(context);
            }
        }
    }

    /// The choices are safely written, so the files they came from can go.
    pub fn choices_saved(&mut self, context: &mut Context) {
        for file in std::mem::take(&mut self.inbox.read) {
            context.shelf().remove(file);
        }
    }
}
