//! Texts sent from the computer with `kobo send FILE --to knownwords`.
//!
//! Each file is read, turned into the form texts are kept in, and written to
//! the shelf as a copy that is read back and checked. The file that was sent
//! is deleted only after the list of texts that names the copy has been
//! saved, so a reader that loses power half way still has one or the other.

use crate::saved::Own;
use crate::{language, texts};
use kobo_gloss::Faces;
use kobo_inbox::Sent;
use kobo_sdk::imports::{Format, Import};
use kobo_sdk::prelude::*;

/// The largest file taken, the same figure the app's description gives the
/// computer.
const MAX_FILE: usize = 8 * 1024 * 1024;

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
    /// This text is on the shelf and has to be added to the list.
    Added(Own),
    /// The file could not be added, and [`Desk::refused`] says why.
    Refused,
}

impl Desk {
    /// Asks what has been sent. Whenever the app opens or comes back.
    pub fn look(&mut self, context: &mut Context) {
        if self.list.is_some() || self.is_busy() {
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
        kept: &[Own],
        faces: Option<&Faces>,
    ) -> Outcome {
        if name == kobo_inbox::MANIFEST {
            return self.listed(context, result, kept);
        }
        if self
            .fetching
            .as_ref()
            .is_some_and(|(sent, _)| sent.file == name)
        {
            return self.fetched(context, result, faces);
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

    fn listed(&mut self, context: &mut Context, result: &StoreResult, kept: &[Own]) -> Outcome {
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
                    .retain(|sent| !kept.iter().any(|own| own.source == sent.sha256));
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

    fn fetched(
        &mut self,
        context: &mut Context,
        result: &StoreResult,
        faces: Option<&Faces>,
    ) -> Outcome {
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
                    .map_or_else(String::new, |(sent, _)| name(&sent));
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
        match prepare(&sent, &download.take(), faces) {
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
                self.done.push(sent.file.clone());
                self.refuse(context, format!("{} was not added. {reason}", name(&sent)))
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

    /// The list of texts is safely saved, so what was sent can go.
    pub fn tidy(&mut self, context: &mut Context) {
        for file in &self.done {
            context.shelf().remove(file);
        }
        self.next(context);
    }
}

/// What a sent file is called here, when nothing in it says.
fn name(sent: &Sent) -> String {
    let title = texts::clipped(&sent.title, 80);
    if title.is_empty() {
        "A file with no name".to_owned()
    } else {
        title
    }
}

/// Reads a sent file and makes the copy that is kept.
fn prepare(sent: &Sent, bytes: &[u8], faces: Option<&Faces>) -> Result<(Own, Import), String> {
    let file = format!("text.{}", sent.kind);
    let document = if sent.kind == "epub" || std::str::from_utf8(bytes).is_ok() {
        kobo_doc::read(&file, bytes)
    } else {
        kobo_doc::read(&file, latin(bytes).as_bytes())
    }
    .map_err(|fault| format!("It could not be opened as a book: {fault}."))?;
    let text = texts::from_document(&document);
    if text.len() > texts::MAX_TEXT {
        return Err("It is longer than 4 MB of text. Send it in parts.".to_owned());
    }
    if let Some(reason) = faces.and_then(|faces| texts::fault(&text, faces)) {
        return Err(reason);
    }
    let title = document
        .title
        .as_deref()
        .map(|title| texts::clipped(title, 80))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| name(sent));
    let language = document
        .language
        .as_deref()
        .and_then(language::known)
        .unwrap_or_else(|| language::guess(&text));
    let import = Import::new(&title, Format::Text, text.into_bytes())?;
    let own = Own {
        id: import.receipt().digest.clone(),
        source: sent.sha256.clone(),
        language: language.to_owned(),
        title,
        author: texts::clipped(document.author.as_deref().unwrap_or(""), 60),
    };
    Ok((own, import))
}

/// Older text files are in Latin-1 or its Windows form, where each byte is
/// one character. Only the quotation marks, the dashes and the French
/// ligature differ.
fn latin(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| match byte {
            0x84 => '„',
            0x85 => '…',
            0x8c => 'Œ',
            0x91 => '‘',
            0x92 => '’',
            0x93 => '“',
            0x94 => '”',
            0x96 => '–',
            0x97 => '—',
            0x9c => 'œ',
            _ => char::from(*byte),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(title: &str, kind: &str) -> Sent {
        Sent {
            file: format!("sent-0123456789abcdef.{kind}"),
            title: title.to_owned(),
            kind: kind.to_owned(),
            bytes: 10,
            sha256: "0".repeat(64),
        }
    }

    #[test]
    fn a_text_file_is_kept_with_its_name_and_the_language_it_is_in() {
        let faces = crate::print().expect("the faces");
        let sample = texts::SAMPLES[2].text;
        let (own, import) =
            prepare(&sent("grimm", "txt"), sample.as_bytes(), Some(&faces)).expect("a text");
        assert_eq!(own.title, "grimm");
        assert_eq!(own.language, "de");
        assert_eq!(own.id, import.receipt().digest);
        assert!(import.receipt().bytes > 15_000);
    }

    #[test]
    fn an_older_file_keeps_its_accents() {
        assert_eq!(latin(b"\x93\xc9t\xe9\x94 \x97 c\x9cur"), "“Été” — cœur");
        let bytes: Vec<u8> = "le père et la mère de la fille étaient dans une forêt"
            .chars()
            .map(|letter| u8::try_from(u32::from(letter)).expect("a Latin letter"))
            .collect();
        let (own, _) = prepare(&sent("conte", "txt"), &bytes, None).expect("a text");
        assert_eq!(own.language, "fr");
    }

    #[test]
    fn a_file_that_cannot_be_read_says_why() {
        let faces = crate::print().expect("the faces");
        let refused =
            |kind: &str, bytes: &[u8]| match prepare(&sent("x", kind), bytes, Some(&faces)) {
                Ok((own, _)) => panic!("{} was added", own.title),
                Err(reason) => reason,
            };
        assert!(refused("txt", b"").contains("no words"));
        assert!(refused("txt", "むかしむかし".as_bytes()).contains("letters"));
        assert_eq!(name(&sent("羅生門", "txt")), "A file with no name");
        assert_eq!(name(&sent("Heidi 第一部", "txt")), "Heidi");
        assert!(refused("epub", b"PK\x03\x04 not a book").contains("could not be opened"));
    }
}
