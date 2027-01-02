//! Books sent from the computer with `kobo send FILE --to parallel`.
//!
//! Each file is read once to see that it holds two languages, and written to
//! the shelf as a copy that is read back and checked. The file that was sent
//! is deleted only after the list of books that names the copy has been
//! saved, so a reader that loses power half way still has one or the other.

use crate::book::{Book, MAX_BOOK};
use crate::saved::Own;
use kobo_inbox::Sent;
use kobo_sdk::imports::{Format, Import};
use kobo_sdk::prelude::*;

#[derive(Debug, Default)]
pub struct Desk {
    list: Option<ShelfDownload>,
    waiting: Vec<Sent>,
    fetching: Option<(Sent, ShelfDownload)>,
    import: Option<(Own, String, Import)>,
    /// Sent files whose copies are safe, once the list has been saved.
    done: Vec<String>,
    /// Why the last file was not added.
    pub refused: Option<String>,
}

/// What an answer from the shelf came to.
#[derive(Debug, Eq, PartialEq)]
pub enum Outcome {
    /// It was for something else.
    Elsewhere,
    /// It moved a file along, or there was nothing to add.
    Nothing,
    /// This book is on the shelf and has to be added to the list.
    Added(Own),
    /// The file could not be added, and [`Desk::refused`] says why.
    Refused,
}

impl Desk {
    /// Asks what has been sent. Whenever the app opens or comes back.
    pub fn look(&mut self, context: &mut Context) {
        if self.list.is_some() || self.fetching.is_some() || self.import.is_some() {
            return;
        }
        let mut list = ShelfDownload::new(kobo_inbox::MANIFEST).at_most(kobo_inbox::MAX_MANIFEST);
        list.start(context);
        self.list = Some(list);
    }

    /// Whether a file is being added now.
    pub fn is_busy(&self) -> bool {
        self.fetching.is_some() || self.import.is_some()
    }

    pub fn on_shelf(
        &mut self,
        context: &mut Context,
        name: &str,
        result: &StoreResult,
        owned: &[Own],
    ) -> Outcome {
        if name == kobo_inbox::MANIFEST {
            return self.listed(context, result, owned);
        }
        if self
            .fetching
            .as_ref()
            .is_some_and(|(sent, _)| sent.file == name)
        {
            return self.fetched(context, result);
        }
        if let Some((_, _, import)) = &mut self.import {
            if import.on_shelf(context, name, result) {
                return self.imported(context);
            }
        }
        if self.done.iter().any(|file| file == name) {
            self.done.retain(|file| file != name);
            return Outcome::Nothing;
        }
        Outcome::Elsewhere
    }

    pub fn on_save(&mut self, context: &mut Context, key: &str, result: &StoreResult) -> Outcome {
        if let Some((_, _, import)) = &mut self.import {
            if import.on_save(key, result) {
                return self.imported(context);
            }
        }
        Outcome::Elsewhere
    }

    fn listed(&mut self, context: &mut Context, result: &StoreResult, owned: &[Own]) -> Outcome {
        let Some(list) = &mut self.list else {
            return Outcome::Nothing;
        };
        match list.advance(context, result) {
            ShelfProgress::Done => {
                let bytes = self
                    .list
                    .take()
                    .map(ShelfDownload::take)
                    .unwrap_or_default();
                // A damaged list hides nothing that is already here, and the
                // next file sent writes a whole one.
                self.waiting = kobo_inbox::decode(&bytes).unwrap_or_default();
                self.waiting
                    .retain(|sent| !owned.iter().any(|own| own.source == sent.sha256));
                self.next(context);
            }
            ShelfProgress::Failed(_) => self.list = None,
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {}
        }
        Outcome::Nothing
    }

    fn next(&mut self, context: &mut Context) {
        if self.is_busy() || self.waiting.is_empty() {
            return;
        }
        let sent = self.waiting.remove(0);
        let mut download = ShelfDownload::new(&sent.file).at_most(MAX_BOOK);
        download.start(context);
        self.fetching = Some((sent, download));
    }

    fn fetched(&mut self, context: &mut Context, result: &StoreResult) -> Outcome {
        let Some((_, download)) = &mut self.fetching else {
            return Outcome::Nothing;
        };
        match download.advance(context, result) {
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => return Outcome::Nothing,
            ShelfProgress::Failed(StoreError::Missing) => {
                // Already added and deleted. The list keeps the entry until
                // the computer writes it again.
                self.fetching = None;
                self.next(context);
                return Outcome::Nothing;
            }
            ShelfProgress::Failed(_) => {
                let name = self
                    .fetching
                    .take()
                    .map_or_else(String::new, |(sent, _)| sent.title);
                return self.refuse(
                    context,
                    format!("{name} could not be read from the shelf. Send it again."),
                );
            }
            ShelfProgress::Done => {}
        }
        let Some((sent, download)) = self.fetching.take() else {
            return Outcome::Nothing;
        };
        match prepare(&sent, &download.take()) {
            Ok((own, import)) => {
                self.import = Some((own, sent.file, import));
                if let Some((_, _, import)) = &mut self.import {
                    import.begin(context);
                }
                Outcome::Nothing
            }
            Err(reason) => {
                // Nothing here can read it, however often it is tried, and
                // the original is still on the computer.
                context.shelf().remove(&sent.file);
                self.done.push(sent.file);
                self.refuse(context, format!("{} was not added. {reason}", sent.title))
            }
        }
    }

    fn refuse(&mut self, context: &mut Context, reason: String) -> Outcome {
        self.refused = Some(reason);
        self.next(context);
        Outcome::Refused
    }

    fn imported(&mut self, context: &mut Context) -> Outcome {
        let Some((own, _, import)) = &self.import else {
            return Outcome::Nothing;
        };
        if let Some(failure) = import.failure() {
            let reason = format!("{} was not added. {failure}", own.title);
            self.import = None;
            return self.refuse(context, reason);
        }
        if !import.is_available() {
            return Outcome::Nothing;
        }
        let Some((own, file, _)) = self.import.take() else {
            return Outcome::Nothing;
        };
        self.done.push(file);
        Outcome::Added(own)
    }

    /// The list of books is safely saved, so what was sent can go.
    pub fn tidy(&mut self, context: &mut Context) {
        for file in &self.done {
            context.shelf().remove(file);
        }
        self.next(context);
    }
}

/// Reads a sent file and makes the copy that is kept.
fn prepare(sent: &Sent, bytes: &[u8]) -> Result<(Own, Import), String> {
    let text = decoded(bytes);
    let book = Book::parse(text.clone())?;
    let title = clipped(&if book.head.title().is_empty() {
        sent.title.clone()
    } else {
        book.head.title()
    });
    let about = [book.head.people(), book.head.languages()]
        .into_iter()
        .filter(|fact| !fact.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let import = Import::new(&title, Format::Text, text.into_bytes())?;
    let own = Own {
        id: import.receipt().digest.clone(),
        source: sent.sha256.clone(),
        title,
        about,
    };
    Ok((own, import))
}

/// A title no longer than the shelf keeps, cut between characters.
fn clipped(title: &str) -> String {
    title
        .chars()
        .filter(|character| !character.is_control())
        .take(60)
        .collect()
}

/// The words of a file. Spreadsheets save text with tabs in it as UTF-16,
/// which starts with a mark of its own; anything else is UTF-8 or the older
/// form where each byte is one letter.
pub fn decoded(bytes: &[u8]) -> String {
    let wide = |pair: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|unit| pair([unit[0], unit[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
        _ => String::from_utf8(bytes.to_vec())
            .unwrap_or_else(|error| error.as_bytes().iter().copied().map(char::from).collect()),
    }
}
