//! Changes made on the Kobo, kept until the server has acknowledged them.
//!
//! Reading happens where the Wi-Fi is not, so every change starts as a local
//! fact and becomes a server fact later. The queue therefore has to survive a
//! restart, which means it is written down and counted as written only once
//! the store says so.
//!
//! Every change here is an assignment: this far in, this status, no place at
//! all. That is what makes a lost reply harmless: a change whose answer never
//! arrived is simply sent again, and asks for the same end state.
use crate::api::Change;
use crate::model::Status;
use kobo_sdk::{Context, StoreResult};
use std::collections::VecDeque;
use std::fmt::Write;

pub const KEY: &str = "pending-v1";
const LIMIT: usize = 64 * 1024;
const MAX_CHANGES: usize = 300;
const FORMAT: &str = "grimmory-changes-v1\n";

/// One book and the state it should end in.
pub type Queued = (u64, Change);

/// Whether two changes are about the same thing, so the later one replaces the
/// earlier while both are still only local.
const fn same_kind(a: Change, b: Change) -> bool {
    matches!(
        (a, b),
        (Change::Progress { .. }, Change::Progress { .. })
            | (Change::Status(_), Change::Status(_))
            | (Change::Reset, Change::Reset)
    )
}

/// Where the change at the head of the queue is.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Head {
    #[default]
    Waiting,
    /// In flight, its answer owed.
    Sending,
    /// Went out and no answer came back, so it may have been applied. It is
    /// treated as settled until an answer says otherwise.
    Unsure,
}

#[derive(Default)]
pub struct Pending {
    queue: VecDeque<Queued>,
    saved: Vec<u8>,
    writing: Option<Vec<u8>>,
    /// What became of the change at the head of the queue. Only one is ever
    /// sent at a time, so the order the reader made them in is the order the
    /// server receives them in.
    head: Head,
    loaded: bool,
    /// The queue itself could not be written.
    pub failed: bool,
}

impl Pending {
    pub fn load(&mut self, result: &StoreResult) {
        let StoreResult::Loaded { value, .. } = result else {
            self.failed = true;
            return;
        };
        let bytes = value.clone().unwrap_or_default();
        let Some(queue) = decode(&bytes) else {
            self.failed = true;
            return;
        };
        self.queue = queue;
        self.saved = bytes;
        self.loaded = true;
        self.failed = false;
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    /// Whether the queue has been read back, which is when it may be added to.
    #[cfg(test)]
    #[must_use]
    pub const fn ready(&self) -> bool {
        self.loaded
    }

    /// Records a change the reader made.
    ///
    /// A change replaces one of the same kind still waiting for the same book
    /// (the last place reached is the only place worth sending), and starting
    /// again forgets the places and statuses queued before it. The change
    /// being sent right now is never touched, because its reply is still owed
    /// and the queue has to interpret it.
    pub fn push(&mut self, context: &mut Context, book: u64, change: Change) -> bool {
        if !self.loaded || self.queue.len() >= MAX_CHANGES {
            self.failed = !self.loaded || self.failed;
            return false;
        }
        let settled = usize::from(self.head != Head::Waiting);
        let mut index = 0;
        self.queue.retain(|(queued, held)| {
            let keep = index < settled
                || *queued != book
                || !(same_kind(*held, change) || matches!(change, Change::Reset));
            index += 1;
            keep
        });
        self.queue.push_back((book, change));
        self.flush(context);
        true
    }

    /// The change to send next, if one may be sent at all.
    #[must_use]
    pub fn next_change(&self) -> Option<Queued> {
        if self.head == Head::Sending {
            return None;
        }
        self.queue.front().copied()
    }

    pub fn begin(&mut self) {
        self.head = Head::Sending;
    }

    /// The server confirmed the change at the head.
    pub fn applied(&mut self, context: &mut Context) {
        self.head = Head::Waiting;
        self.queue.pop_front();
        self.flush(context);
    }

    /// The change at the head was refused for good (the book is gone, or the
    /// reader may no longer see it): drop it so the rest can go out.
    pub fn dropped(&mut self, context: &mut Context) {
        self.applied(context);
    }

    /// The reply never arrived, so the change stays at the head of the queue.
    pub fn unresolved(&mut self) {
        self.head = Head::Unsure;
    }

    /// Forgets everything, as signing out does.
    pub fn clear(&mut self, context: &mut Context) {
        self.queue.clear();
        self.head = Head::Waiting;
        self.failed = false;
        if self.loaded {
            self.flush(context);
        }
    }

    pub fn retry(&mut self, context: &mut Context) {
        if !self.loaded {
            context.store().load(KEY);
            return;
        }
        self.failed = false;
        self.flush(context);
    }

    /// The place most recently queued for a book, if one is waiting.
    #[must_use]
    pub fn progress_of(&self, book: u64) -> Option<u16> {
        self.queue
            .iter()
            .rev()
            .find_map(|(queued, change)| match change {
                Change::Progress { tenths, .. } if *queued == book => Some(*tenths),
                _ => None,
            })
    }

    /// The status most recently queued for a book, if one is waiting.
    #[must_use]
    pub fn status_of(&self, book: u64) -> Option<Status> {
        self.queue
            .iter()
            .rev()
            .find_map(|(queued, change)| match change {
                Change::Status(status) if *queued == book => Some(*status),
                _ => None,
            })
    }

    fn flush(&mut self, context: &mut Context) {
        let bytes = encode(&self.queue);
        if bytes.len() > LIMIT {
            self.failed = true;
            return;
        }
        if self.writing.is_none() && bytes != self.saved {
            context.store().save(KEY, bytes.clone());
            self.writing = Some(bytes);
        }
    }

    pub fn stored(&mut self, context: &mut Context, result: &StoreResult) {
        let Some(bytes) = self.writing.take() else {
            return;
        };
        if matches!(result, StoreResult::Saved { key } if key == KEY) {
            self.saved = bytes;
            self.failed = false;
            self.flush(context);
        } else {
            self.failed = true;
        }
    }
}

fn encode(queue: &VecDeque<Queued>) -> Vec<u8> {
    let mut out = String::from(FORMAT);
    for (book, change) in queue {
        let _ = match change {
            Change::Progress { file, tenths } => writeln!(out, "p\t{book}\t{file}\t{tenths}"),
            Change::Status(status) => writeln!(out, "s\t{book}\t{}", status.wire()),
            Change::Reset => writeln!(out, "r\t{book}"),
        };
    }
    out.into_bytes()
}

fn id(text: &str) -> Option<u64> {
    text.parse()
        .ok()
        .filter(|n| *n > 0 && *n < 1_000_000_000_000)
}

fn decode(bytes: &[u8]) -> Option<VecDeque<Queued>> {
    if bytes.len() > LIMIT {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    if text.trim().is_empty() {
        return Some(VecDeque::new());
    }
    let mut queue = VecDeque::new();
    for line in text.strip_prefix(FORMAT)?.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        queue.push_back(match fields.as_slice() {
            ["p", book, file, tenths] => (
                id(book)?,
                Change::Progress {
                    file: id(file)?,
                    tenths: tenths.parse().ok().filter(|t| *t <= 1000)?,
                },
            ),
            ["s", book, status] => (
                id(book)?,
                Change::Status(match *status {
                    "UNREAD" => Status::Unread,
                    "READING" => Status::Reading,
                    "READ" => Status::Read,
                    _ => return None,
                }),
            ),
            ["r", book] => (id(book)?, Change::Reset),
            _ => return None,
        });
    }
    (queue.len() <= MAX_CHANGES).then_some(queue)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(value: Option<Vec<u8>>) -> Pending {
        let mut pending = Pending::default();
        pending.load(&StoreResult::Loaded {
            key: KEY.into(),
            value,
        });
        pending
    }

    const fn at(tenths: u16) -> Change {
        Change::Progress { file: 5, tenths }
    }

    #[test]
    fn a_queue_is_read_back_and_junk_is_a_failure_not_an_empty_queue() {
        let pending = loaded(Some(
            format!("{FORMAT}p\t1\t5\t125\ns\t2\tREAD\nr\t3\n").into_bytes(),
        ));
        assert_eq!(pending.len(), 3);
        assert_eq!(pending.progress_of(1), Some(125));
        assert_eq!(pending.status_of(2), Some(Status::Read));
        for junk in [
            "not a queue".to_owned(),
            format!("{FORMAT}p\t1\t5\t5000\n"),
            format!("{FORMAT}p\t0\t5\t1\n"),
            format!("{FORMAT}s\t1\tFLY\n"),
            format!("{FORMAT}x\t1\n"),
            format!("{FORMAT}p\tone\t5\t1\n"),
        ] {
            assert!(loaded(Some(junk.into_bytes())).failed);
        }
        assert!(loaded(None).ready());
    }

    #[test]
    fn the_last_place_reached_is_the_only_one_waiting() {
        let mut context = Context::default();
        let mut pending = loaded(None);
        pending.push(&mut context, 1, at(100));
        pending.push(&mut context, 2, at(300));
        pending.push(&mut context, 1, at(250));
        assert_eq!(pending.len(), 2);
        assert_eq!(pending.progress_of(1), Some(250));
        assert_eq!(pending.progress_of(2), Some(300));
        pending.push(&mut context, 1, Change::Status(Status::Reading));
        pending.push(&mut context, 1, Change::Status(Status::Read));
        assert_eq!(pending.len(), 3);
        assert_eq!(pending.status_of(1), Some(Status::Read));
    }

    #[test]
    fn starting_again_forgets_what_was_waiting_for_that_book_only() {
        let mut context = Context::default();
        let mut pending = loaded(None);
        pending.push(&mut context, 1, at(100));
        pending.push(&mut context, 1, Change::Status(Status::Read));
        pending.push(&mut context, 2, at(300));
        pending.push(&mut context, 1, Change::Reset);
        assert_eq!(pending.len(), 2);
        assert_eq!(pending.progress_of(1), None);
        assert_eq!(pending.status_of(1), None);
        assert_eq!(pending.progress_of(2), Some(300));
        assert_eq!(pending.next_change(), Some((2, at(300))));
    }

    #[test]
    fn a_change_being_sent_is_never_replaced_by_a_later_one() {
        let mut context = Context::default();
        let mut pending = loaded(None);
        pending.push(&mut context, 1, at(100));
        assert_eq!(pending.next_change(), Some((1, at(100))));
        pending.begin();
        assert_eq!(pending.next_change(), None, "two changes were sent at once");
        pending.push(&mut context, 1, at(200));
        assert_eq!(pending.len(), 2);
        pending.applied(&mut context);
        assert_eq!(pending.next_change(), Some((1, at(200))));
    }

    #[test]
    fn a_lost_reply_leaves_the_change_at_the_head_to_be_sent_again() {
        let mut context = Context::default();
        let mut pending = loaded(None);
        pending.push(&mut context, 1, at(100));
        pending.push(&mut context, 2, at(300));
        pending.begin();
        pending.unresolved();
        assert_eq!(pending.next_change(), Some((1, at(100))));
        // A newer place for the same book is queued behind it, not over it.
        pending.push(&mut context, 1, at(150));
        assert_eq!(pending.len(), 3);
        pending.applied(&mut context);
        assert_eq!(pending.next_change(), Some((2, at(300))));
    }

    #[test]
    fn nothing_is_queued_before_the_queue_is_read_back() {
        let mut context = Context::default();
        let mut pending = Pending::default();
        assert!(!pending.push(&mut context, 1, at(1)));
        assert!(pending.failed);
    }

    #[test]
    fn the_queue_is_written_once_and_again_only_after_it_is_acknowledged() {
        let mut context = Context::default();
        let mut pending = loaded(None);
        pending.push(&mut context, 1, at(10));
        let first = pending.writing.clone().unwrap();
        pending.push(&mut context, 2, at(20));
        assert_eq!(
            pending.writing.as_ref(),
            Some(&first),
            "a second write started before the first was acknowledged"
        );
        pending.stored(&mut context, &StoreResult::Saved { key: KEY.into() });
        assert_eq!(decode(pending.writing.as_ref().unwrap()).unwrap().len(), 2);
        pending.stored(
            &mut context,
            &StoreResult::Denied(kobo_sdk::StoreError::NoRoom),
        );
        assert!(pending.failed);
    }
}
