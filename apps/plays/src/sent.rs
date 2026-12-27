//! Plays sent from the computer with `kobo send FILE --to plays`.
//!
//! Each file is read, turned into the app's own form, and written to the
//! shelf as a copy that is read back and checked. The file that was sent is
//! deleted only after the list of plays that names the copy has been saved,
//! so a reader that loses power half way still has one or the other.

use crate::foreign;
use crate::saved::Own;
use crate::script::Script;
use kobo_doc::Block;
use kobo_inbox::Sent;
use kobo_sdk::imports::{Format, Import};
use kobo_sdk::prelude::*;

/// The largest file taken, the same figure the app's description gives the
/// computer.
const MAX_FILE: usize = 4 * 1024 * 1024;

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
    /// This play is on the shelf and has to be added to the list.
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
        let mut download = ShelfDownload::new(&sent.file).at_most(MAX_FILE);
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

    /// The list of plays is safely saved, so what was sent can go.
    pub fn tidy(&mut self, context: &mut Context) {
        for file in &self.done {
            context.shelf().remove(file);
        }
        self.next(context);
    }
}

/// Reads a sent file and makes the copy that is kept.
fn prepare(sent: &Sent, bytes: &[u8]) -> Result<(Own, Import), String> {
    let text = if sent.kind == "epub" {
        plain(&sent.file, bytes)?
    } else {
        String::from_utf8(bytes.to_vec()).unwrap_or_else(|error| latin(error.as_bytes()))
    };
    let kept = foreign::adopt(&sent.title, &text)?;
    let script = Script::parse(kept.clone())?;
    let title = if script.title.is_empty() {
        sent.title.clone()
    } else {
        script.title.clone()
    };
    let title = clipped(&title);
    let import = Import::new(&title, Format::Text, kept.into_bytes())?;
    let own = Own {
        id: import.receipt().digest.clone(),
        source: sent.sha256.clone(),
        title,
        author: clipped(&script.author),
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

/// Older plain-text scripts are in Latin-1 or its Windows form, where each
/// byte is one character. Only the quotation marks and dashes differ.
fn latin(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| match byte {
            0x85 => '…',
            0x91 => '‘',
            0x92 => '’',
            0x93 => '“',
            0x94 => '”',
            0x96 => '–',
            0x97 => '—',
            _ => char::from(*byte),
        })
        .collect()
}

/// The words of a book, a paragraph to a line with a blank line after it.
fn plain(name: &str, bytes: &[u8]) -> Result<String, String> {
    let document = kobo_doc::read(name, bytes)
        .map_err(|fault| format!("It could not be opened as an EPUB: {fault}."))?;
    let mut text = String::new();
    for block in &document.blocks {
        match block {
            Block::Heading { text: words, .. }
            | Block::Paragraph(words)
            | Block::Quote(words)
            | Block::Preformatted(words)
            | Block::Item { text: words, .. }
            | Block::Caption(words) => text.push_str(words),
            // Some editions set a play as a table, the speaker in one column
            // and the speech in the next.
            Block::Row { cells, .. } => text.push_str(&cells.join(" ")),
            _ => continue,
        }
        text.push_str("\n\n");
    }
    Ok(text)
}
