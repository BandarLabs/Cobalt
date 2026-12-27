//! Game records kept on the reader: games sent from a computer and games
//! played here.
//!
//! A sent file is copied under a name of this app's own, the copy is read
//! back and compared, the list that names it is saved, and only then is the
//! sent file taken away. Whatever goes wrong before that leaves the sent file
//! where it was, to be tried again the next time the app opens.

use std::collections::VecDeque;
use std::fmt::Write as _;

use kobo_inbox::Sent;
use kobo_net::sha256::hex_digest;
use kobo_sdk::{Context, ShelfDownload, ShelfProgress, ShelfUpload, StoreError, StoreResult};

use crate::sgf::{self, Record, MAX_FILE};

pub const LIST: &str = "go-records-v1";
const HEADER: &str = "go-records-v1";
/// Enough for years of use, and a list that still fits one saved value.
const MOST_RECORDS: usize = 500;

/// One record in the list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Kept {
    pub file: String,
    pub title: String,
    pub detail: String,
}

/// What a step of the work means to the page being shown.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum News {
    Nothing,
    /// The list or the notice above it is different.
    Changed,
    /// A record asked for could not be read. The notice says why.
    NotOpened,
    /// A record asked for has been read.
    Opened(String, Vec<Record>),
    /// A game played here is now in the list.
    KeptOwn,
}

enum Job {
    Bring(Sent),
    Own(Kept, Vec<u8>),
}

enum Step {
    Waiting,
    Looking(ShelfDownload),
    Fetching(Sent, ShelfDownload),
    Writing(Copy, ShelfUpload),
    Checking(Copy, ShelfDownload),
    /// The list is being saved with this record in it.
    Listing(Copy),
}

/// A record on its way into the list.
struct Copy {
    kept: Kept,
    bytes: Vec<u8>,
    /// The file to take away once the copy is safe.
    sent: Option<String>,
}

pub struct Library {
    pub kept: Vec<Kept>,
    /// Something the owner should know, until the next thing happens.
    pub notice: Option<String>,
    listed: bool,
    step: Step,
    jobs: VecDeque<Job>,
    opening: Option<ShelfDownload>,
    added: usize,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            kept: Vec::new(),
            notice: None,
            listed: false,
            step: Step::Waiting,
            jobs: VecDeque::new(),
            opening: None,
            added: 0,
        }
    }
}

fn copy_name(bytes: &[u8]) -> String {
    format!("record-{}.sgf", &hex_digest(bytes)[..16])
}

/// A count of moves in words. A game given up at once has only one.
#[must_use]
pub fn moves(count: usize) -> String {
    match count {
        1 => "1 move".to_owned(),
        count => format!("{count} moves"),
    }
}

/// "2 games", or the date, event and result of one.
fn detail(records: &[Record]) -> String {
    let [record] = records else {
        return format!("{} games in one file", records.len());
    };
    let parts: Vec<String> = [record.date.clone(), record.event.clone(), record.outcome()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() {
        moves(record.length(0))
    } else {
        parts.join(", ")
    }
}

/// Makes a field safe for a list of lines.
fn field(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|letter| if letter.is_control() { ' ' } else { letter })
        .take(120)
        .collect();
    clean.trim().to_owned()
}

fn encode(kept: &[Kept]) -> Vec<u8> {
    let mut text = format!("{HEADER}\n");
    for record in kept {
        // Writing to a string cannot fail.
        let _ = writeln!(
            text,
            "{}\t{}\t{}",
            record.file,
            field(&record.title),
            field(&record.detail)
        );
    }
    text.into_bytes()
}

fn decode(bytes: &[u8]) -> Option<Vec<Kept>> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut lines = text.lines();
    if lines.next()? != HEADER {
        return None;
    }
    Some(
        lines
            .filter_map(|line| {
                let mut fields = line.split('\t');
                let file = fields.next()?;
                let ours = file
                    .strip_prefix("record-")
                    .and_then(|rest| rest.strip_suffix(".sgf"))
                    .is_some_and(|name| name.bytes().all(|byte| byte.is_ascii_alphanumeric()));
                ours.then(|| Kept {
                    file: file.to_owned(),
                    title: fields.next().unwrap_or("Game").to_owned(),
                    detail: fields.next().unwrap_or_default().to_owned(),
                })
            })
            .collect(),
    )
}

impl Library {
    /// The list as it was saved. What was sent is looked for only after it,
    /// so that a new record is added to the old ones and never replaces them.
    pub fn list_read(&mut self, context: &mut Context, result: &StoreResult) {
        match result {
            StoreResult::Loaded { value, .. } => {
                self.kept = value.as_deref().and_then(decode).unwrap_or_default();
                self.listed = true;
                self.look(context);
            }
            _ => {
                self.notice = Some(
                    "The list of records could not be read. Close Go and open it again.".to_owned(),
                );
            }
        }
    }

    /// Looks for files sent since the last time.
    pub fn look(&mut self, context: &mut Context) {
        if !self.listed || !matches!(self.step, Step::Waiting) {
            return;
        }
        let mut load = ShelfDownload::new(kobo_inbox::MANIFEST).at_most(kobo_inbox::MAX_MANIFEST);
        load.start(context);
        self.step = Step::Looking(load);
    }

    /// Keeps a game played here.
    pub fn keep(&mut self, context: &mut Context, title: &str, detail: &str, text: String) {
        let bytes = text.into_bytes();
        let kept = Kept {
            file: copy_name(&bytes),
            title: title.to_owned(),
            detail: detail.to_owned(),
        };
        self.jobs.push_front(Job::Own(kept, bytes));
        self.next(context);
    }

    /// Reads a record from the shelf to show it.
    pub fn open(&mut self, context: &mut Context, file: &str) {
        let mut load = ShelfDownload::new(file).at_most(MAX_FILE);
        load.start(context);
        self.opening = Some(load);
        self.notice = None;
    }

    pub fn remove(&mut self, context: &mut Context, file: &str) {
        self.kept.retain(|record| record.file != file);
        context.store().save(LIST, encode(&self.kept));
        context.shelf().remove(file);
    }

    fn next(&mut self, context: &mut Context) {
        if !matches!(self.step, Step::Waiting) {
            return;
        }
        while let Some(job) = self.jobs.pop_front() {
            match job {
                Job::Own(kept, bytes) => {
                    if self.kept.len() >= MOST_RECORDS {
                        self.notice = Some(full());
                        continue;
                    }
                    self.write(context, kept, bytes, None);
                    return;
                }
                Job::Bring(sent) => {
                    if self.kept.len() >= MOST_RECORDS {
                        self.notice = Some(full());
                        return;
                    }
                    let mut load = ShelfDownload::new(&sent.file).at_most(MAX_FILE);
                    load.start(context);
                    self.step = Step::Fetching(sent, load);
                    return;
                }
            }
        }
        if self.added > 0 {
            let added = match self.added {
                1 => "Added the game record you sent.".to_owned(),
                count => format!("Added {count} game records you sent."),
            };
            // One file may have been refused among several that were not.
            self.notice = Some(match self.notice.take() {
                Some(refused) => format!("{refused} {added}"),
                None => added,
            });
            self.added = 0;
        }
    }

    fn write(&mut self, context: &mut Context, kept: Kept, bytes: Vec<u8>, sent: Option<String>) {
        let mut upload = ShelfUpload::new(&kept.file, bytes.clone());
        upload.start(context);
        self.step = Step::Writing(Copy { kept, bytes, sent }, upload);
    }

    /// Takes one answer from the shelf.
    pub fn shelf(&mut self, context: &mut Context, name: &str, result: &StoreResult) -> News {
        if let Some(load) = &mut self.opening {
            if load.name() == name {
                match load.advance(context, result) {
                    ShelfProgress::Elsewhere => {}
                    ShelfProgress::Moving { .. } => return News::Nothing,
                    ShelfProgress::Failed(_) => {
                        self.opening = None;
                        self.notice =
                            Some("That record could not be read. Send the file again.".to_owned());
                        return News::NotOpened;
                    }
                    ShelfProgress::Done => {
                        let Some(load) = self.opening.take() else {
                            return News::Nothing;
                        };
                        return match sgf::read(&load.take()) {
                            Ok(records) => News::Opened(name.to_owned(), records),
                            Err(trouble) => {
                                self.notice = Some(format!(
                                    "That record could not be read. {}",
                                    trouble.words()
                                ));
                                News::NotOpened
                            }
                        };
                    }
                }
            }
        }
        // A refusal does not say what it refused, so an answer is only given
        // to the transfer it was asked for. The rest are answers to removals,
        // which need no reply.
        let expected = match &self.step {
            Step::Looking(load) | Step::Fetching(_, load) | Step::Checking(_, load) => load.name(),
            Step::Writing(copy, _) => copy.kept.file.as_str(),
            Step::Waiting | Step::Listing(_) => return News::Nothing,
        };
        if expected != name {
            return News::Nothing;
        }
        match std::mem::replace(&mut self.step, Step::Waiting) {
            Step::Waiting => News::Nothing,
            Step::Looking(load) => self.looked(context, load, result),
            Step::Fetching(sent, load) => self.fetched(context, sent, load, result),
            Step::Writing(copy, upload) => self.written(context, copy, upload, result),
            Step::Checking(copy, load) => self.checked(context, copy, load, result),
            Step::Listing(copy) => {
                self.step = Step::Listing(copy);
                News::Nothing
            }
        }
    }

    fn looked(
        &mut self,
        context: &mut Context,
        mut load: ShelfDownload,
        result: &StoreResult,
    ) -> News {
        match load.advance(context, result) {
            ShelfProgress::Done => {
                match kobo_inbox::decode(&load.take()) {
                    Ok(files) => {
                        let records = files.into_iter().filter(|sent| sent.kind == "sgf");
                        self.jobs.extend(records.map(Job::Bring));
                    }
                    Err(problem) => self.notice = Some(problem),
                }
                self.next(context);
                News::Changed
            }
            ShelfProgress::Failed(problem) => {
                // Nothing has ever been sent: the usual case.
                if problem != StoreError::Missing {
                    self.notice = Some(
                        "The list of sent files could not be read. Send them again.".to_owned(),
                    );
                }
                self.next(context);
                News::Changed
            }
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                self.step = Step::Looking(load);
                News::Nothing
            }
        }
    }

    fn fetched(
        &mut self,
        context: &mut Context,
        sent: Sent,
        mut load: ShelfDownload,
        result: &StoreResult,
    ) -> News {
        match load.advance(context, result) {
            ShelfProgress::Done => {
                let bytes = load.take();
                if hex_digest(&bytes) != sent.sha256 {
                    self.notice = Some(format!(
                        "{} arrived damaged. Send it again.",
                        field(&sent.title)
                    ));
                    self.next(context);
                    return News::Changed;
                }
                match sgf::read(&bytes) {
                    Ok(records) => {
                        let kept = Kept {
                            file: copy_name(&bytes),
                            title: match records.as_slice() {
                                [record]
                                    if !record.black.is_empty() || !record.white.is_empty() =>
                                {
                                    record.title()
                                }
                                _ => sent.title.clone(),
                            },
                            detail: detail(&records),
                        };
                        if self.kept.iter().any(|record| record.file == kept.file) {
                            // The same record sent twice is kept once.
                            context.shelf().remove(&sent.file);
                            self.next(context);
                        } else {
                            self.write(context, kept, bytes, Some(sent.file));
                        }
                        News::Nothing
                    }
                    Err(trouble) => {
                        // It will not read any better tomorrow, and left in
                        // place it would be reported at every opening.
                        self.notice = Some(format!(
                            "{} was not added. {}",
                            field(&sent.title),
                            trouble.words()
                        ));
                        context.shelf().remove(&sent.file);
                        self.next(context);
                        News::Changed
                    }
                }
            }
            // The list of sent files outlives the files it names.
            ShelfProgress::Failed(StoreError::Missing) => {
                self.next(context);
                News::Changed
            }
            ShelfProgress::Failed(_) => {
                self.notice = Some(format!(
                    "{} could not be read. Close Go and open it again.",
                    field(&sent.title)
                ));
                self.next(context);
                News::Changed
            }
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                self.step = Step::Fetching(sent, load);
                News::Nothing
            }
        }
    }

    fn written(
        &mut self,
        context: &mut Context,
        copy: Copy,
        mut upload: ShelfUpload,
        result: &StoreResult,
    ) -> News {
        match upload.advance(context, result) {
            ShelfProgress::Done => {
                let mut load = ShelfDownload::new(&copy.kept.file).at_most(MAX_FILE);
                load.start(context);
                self.step = Step::Checking(copy, load);
                News::Nothing
            }
            ShelfProgress::Failed(_) => self.lost(context, &copy),
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                self.step = Step::Writing(copy, upload);
                News::Nothing
            }
        }
    }

    fn checked(
        &mut self,
        context: &mut Context,
        copy: Copy,
        mut load: ShelfDownload,
        result: &StoreResult,
    ) -> News {
        match load.advance(context, result) {
            ShelfProgress::Done if load.bytes() == copy.bytes => {
                self.kept.retain(|record| record.file != copy.kept.file);
                self.kept.insert(0, copy.kept.clone());
                context.store().save(LIST, encode(&self.kept));
                self.step = Step::Listing(copy);
                News::Nothing
            }
            ShelfProgress::Done | ShelfProgress::Failed(_) => {
                context.shelf().remove(&copy.kept.file);
                self.lost(context, &copy)
            }
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                self.step = Step::Checking(copy, load);
                News::Nothing
            }
        }
    }

    fn lost(&mut self, context: &mut Context, copy: &Copy) -> News {
        self.notice = Some(format!(
            "{} could not be kept. The reader may be full. Remove a record and open Go again.",
            field(&copy.kept.title)
        ));
        self.next(context);
        News::Changed
    }

    /// The answer to saving the list.
    pub fn list_saved(&mut self, context: &mut Context, result: &StoreResult) -> News {
        let saved = matches!(result, StoreResult::Saved { .. });
        match std::mem::replace(&mut self.step, Step::Waiting) {
            Step::Listing(copy) if saved => {
                let own = copy.sent.is_none();
                if let Some(sent) = copy.sent {
                    context.shelf().remove(sent);
                    self.added += 1;
                }
                self.next(context);
                if own {
                    News::KeptOwn
                } else {
                    News::Changed
                }
            }
            Step::Listing(copy) => {
                self.kept.retain(|record| record.file != copy.kept.file);
                context.shelf().remove(&copy.kept.file);
                self.lost(context, &copy)
            }
            other => {
                self.step = other;
                if saved {
                    return News::Nothing;
                }
                self.notice = Some(
                    "The list of records could not be saved. The reader may be full.".to_owned(),
                );
                News::Changed
            }
        }
    }
}

fn full() -> String {
    format!("There is room for {MOST_RECORDS} records. Remove one to add another.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_reads_back_and_leaves_out_lines_that_are_not_records() {
        let kept = vec![Kept {
            file: "record-0123456789abcdef.sgf".to_owned(),
            title: "A and B".to_owned(),
            detail: "White won".to_owned(),
        }];
        assert_eq!(decode(&encode(&kept)), Some(kept));
        let text = b"go-records-v1\n../escape\tBad\nrecord-1.sgf\n\nrecord-2.sgf\tOnly a title\n";
        let read = decode(text).expect("a list");
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].title, "Game");
        assert_eq!(read[1].title, "Only a title");
        assert_eq!(decode(b"another file"), None);
        assert_eq!(decode(b"\xff"), None);
    }

    #[test]
    fn a_title_with_a_tab_or_a_new_line_cannot_break_the_list() {
        let kept = vec![Kept {
            file: "record-1.sgf".to_owned(),
            title: "One\tTwo\nThree".to_owned(),
            detail: String::new(),
        }];
        let read = decode(&encode(&kept)).expect("a list");
        assert_eq!(read[0].title, "One Two Three");
    }

    #[test]
    fn a_record_with_nothing_said_about_it_is_described_by_its_length() {
        let records = sgf::read(b"(;SZ[9];B[aa];W[bb])").expect("a record");
        assert_eq!(detail(&records), "2 moves");
        let records = sgf::read(b"(;SZ[9];B[aa])").expect("a record");
        assert_eq!(detail(&records), "1 move");
        let records = sgf::read(b"(;SZ[9]DT[1846]RE[B+2];B[aa])").expect("a record");
        assert_eq!(detail(&records), "1846, Black won by 2 points");
    }
}
