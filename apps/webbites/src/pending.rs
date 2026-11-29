//! Changes made on the Kobo, kept until `WebBites` has acknowledged them.
//!
//! Reading happens where the Wi-Fi is not, so every change starts as a local
//! fact and becomes a server fact later. The queue therefore has to survive a
//! restart, which means it is written down and counted as written only once
//! the store says so.
//!
//! Every change here is an assignment: read, unread, on the Read later shelf,
//! off it. That is what makes a lost reply harmless: a change whose answer
//! never arrived is simply sent again, and asks for the same end state.
use crate::api::Mark;
use kobo_sdk::{Context, StoreResult};
use std::collections::VecDeque;
use std::fmt::Write;

pub const KEY: &str = "pending-v1";
const LIMIT: usize = 64 * 1024;
const MAX_CHANGES: usize = 300;
const FORMAT: &str = "webbites-changes-v1\n";

/// One article and the state it should end in.
pub type Change = (String, Mark);

const fn name(mark: Mark) -> &'static str {
    match mark {
        Mark::Read => "read",
        Mark::Unread => "unread",
        Mark::Later => "later",
        Mark::NotLater => "not-later",
    }
}

fn from_name(text: &str) -> Option<Mark> {
    [Mark::Read, Mark::Unread, Mark::Later, Mark::NotLater]
        .into_iter()
        .find(|mark| name(*mark) == text)
}

/// The change that undoes this one while it is still only local.
const fn opposite(mark: Mark) -> Mark {
    match mark {
        Mark::Read => Mark::Unread,
        Mark::Unread => Mark::Read,
        Mark::Later => Mark::NotLater,
        Mark::NotLater => Mark::Later,
    }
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
    queue: VecDeque<Change>,
    saved: Vec<u8>,
    writing: Option<Vec<u8>>,
    /// What became of the change at the head of the queue. Only one is ever
    /// sent at a time, so the order the reader made them in is the order
    /// `WebBites` receives them in.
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

    /// Whether anything is waiting, in flight or not.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Whether the queue has been read back, which is when it may be added to.
    #[must_use]
    pub const fn ready(&self) -> bool {
        self.loaded
    }

    /// Records a change the reader made.
    ///
    /// A change that undoes one still waiting removes it instead of queueing
    /// its opposite. The change being sent right now is never collapsed,
    /// because its reply is still owed and the queue has to interpret it.
    pub fn push(&mut self, context: &mut Context, id: &str, mark: Mark) -> bool {
        if !self.loaded || self.queue.len() >= MAX_CHANGES {
            self.failed = !self.loaded || self.failed;
            return false;
        }
        let settled = usize::from(self.head != Head::Waiting);
        let undone = (id.to_owned(), opposite(mark));
        if let Some(index) = self
            .queue
            .iter()
            .enumerate()
            .skip(settled)
            .rev()
            .find(|(_, queued)| **queued == undone)
            .map(|(index, _)| index)
        {
            self.queue.remove(index);
            self.flush(context);
            return true;
        }
        if self
            .queue
            .iter()
            .skip(settled)
            .any(|(queued, state)| queued == id && *state == mark)
        {
            return true;
        }
        self.queue.push_back((id.to_owned(), mark));
        self.flush(context);
        true
    }

    /// The change to send next, if one may be sent at all.
    #[must_use]
    pub fn next_change(&self) -> Option<Change> {
        if self.head == Head::Sending {
            return None;
        }
        self.queue.front().cloned()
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

    /// The change at the head was refused for good (the article is gone, or
    /// the reader may no longer see it): drop it so the rest can go out.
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

fn encode(queue: &VecDeque<Change>) -> Vec<u8> {
    let mut out = String::from(FORMAT);
    for (id, mark) in queue {
        let _ = writeln!(out, "{id}\t{}", name(*mark));
    }
    out.into_bytes()
}

fn decode(bytes: &[u8]) -> Option<VecDeque<Change>> {
    if bytes.len() > LIMIT {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    if text.trim().is_empty() {
        return Some(VecDeque::new());
    }
    let mut queue = VecDeque::new();
    for line in text.strip_prefix(FORMAT)?.lines() {
        let (id, mark) = line.split_once('\t')?;
        if !crate::model::valid_id(id) {
            return None;
        }
        queue.push_back((id.to_owned(), from_name(mark)?));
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

    const A: &str = "ItemItem01";
    const B: &str = "ItemItem02";

    #[test]
    fn a_queue_is_read_back_and_junk_is_a_failure_not_an_empty_queue() {
        let pending = loaded(Some(
            format!("{FORMAT}{A}\tread\n{B}\tnot-later\n").into_bytes(),
        ));
        assert_eq!(pending.len(), 2);
        assert!(loaded(Some(b"not a queue".to_vec())).failed);
        assert!(loaded(Some(format!("{FORMAT}../x\tread\n").into_bytes())).failed);
        assert!(loaded(Some(format!("{FORMAT}{A}\tfly\n").into_bytes())).failed);
        assert!(loaded(None).ready());
    }

    #[test]
    fn undoing_a_waiting_change_removes_it_rather_than_queueing_its_opposite() {
        let mut context = Context::default();
        let mut pending = loaded(None);
        assert!(pending.push(&mut context, A, Mark::Later));
        assert!(pending.push(&mut context, A, Mark::NotLater));
        assert_eq!(pending.len(), 0);
        assert!(pending.push(&mut context, A, Mark::Read));
        assert!(pending.push(&mut context, A, Mark::Read));
        assert_eq!(pending.len(), 1, "the same change was queued twice");
    }

    #[test]
    fn a_change_being_sent_is_never_collapsed_by_a_later_one() {
        let mut context = Context::default();
        let mut pending = loaded(None);
        pending.push(&mut context, A, Mark::Read);
        assert_eq!(pending.next_change(), Some((A.into(), Mark::Read)));
        pending.begin();
        assert_eq!(pending.next_change(), None, "two changes were sent at once");
        pending.push(&mut context, A, Mark::Unread);
        assert_eq!(pending.len(), 2);
        pending.applied(&mut context);
        assert_eq!(pending.next_change(), Some((A.into(), Mark::Unread)));
    }

    #[test]
    fn a_lost_reply_leaves_the_change_at_the_head_to_be_sent_again() {
        let mut context = Context::default();
        let mut pending = loaded(None);
        pending.push(&mut context, A, Mark::Read);
        pending.push(&mut context, B, Mark::Later);
        pending.begin();
        pending.unresolved();
        assert_eq!(pending.next_change(), Some((A.into(), Mark::Read)));
        pending.applied(&mut context);
        assert_eq!(pending.next_change(), Some((B.into(), Mark::Later)));
    }

    #[test]
    fn a_change_that_may_have_been_applied_is_not_collapsed_either() {
        let mut context = Context::default();
        let mut pending = loaded(None);
        pending.push(&mut context, A, Mark::Later);
        pending.begin();
        pending.unresolved();
        pending.push(&mut context, A, Mark::NotLater);
        assert_eq!(pending.len(), 2, "the lost reply may have been a success");
        assert_eq!(pending.next_change(), Some((A.into(), Mark::Later)));
    }

    #[test]
    fn nothing_is_queued_before_the_queue_is_read_back() {
        let mut context = Context::default();
        let mut pending = Pending::default();
        assert!(!pending.push(&mut context, A, Mark::Read));
        assert!(pending.failed);
    }

    #[test]
    fn the_queue_is_written_once_and_again_only_after_it_is_acknowledged() {
        let mut context = Context::default();
        let mut pending = loaded(None);
        pending.push(&mut context, A, Mark::Read);
        let first = pending.writing.clone().unwrap();
        pending.push(&mut context, B, Mark::Read);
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
