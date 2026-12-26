//! Getting what was written into the store, and never losing it on the way.

use kobo_sdk::Context;
use kobo_state::draft::{Draft, Status};
use kobo_state::record::MAX_RECORD_BYTES;
use std::collections::BTreeMap;

/// How many writes are out at once. Bringing in five years of entries is
/// sixty of them, and sent together they would be sixty records in the pipe
/// with a reader waiting to see its page.
const AT_ONCE: usize = 6;

#[derive(Debug)]
struct Line {
    record: Draft,
    sent: Option<u64>,
}

/// The records waiting to be written.
///
/// One write at a time is out for a record, and typing meanwhile replaces
/// what waits, so a sentence costs a few writes and not one for each letter.
/// Nothing is dropped when a write fails: it is kept here until one is
/// acknowledged.
#[derive(Debug, Default)]
pub struct Saver {
    lines: BTreeMap<String, Line>,
}

impl Saver {
    /// Sets what `key` should hold, and sends it if there is room.
    pub fn put(&mut self, key: &str, bytes: Vec<u8>, context: &mut Context) {
        let line = self.lines.entry(key.to_owned()).or_insert_with(|| Line {
            record: Draft::restored(Vec::new(), MAX_RECORD_BYTES).expect("an empty record fits"),
            sent: None,
        });
        // Every record here was encoded under the same limit, so there is no
        // size it can be refused for.
        let _changed = line.record.replace(bytes);
        self.send(context);
    }

    /// Takes `key` out of the store.
    pub fn forget(&mut self, key: &str, context: &mut Context) {
        self.lines.remove(key);
        context.store().forget(key);
    }

    fn send(&mut self, context: &mut Context) {
        let mut out = self
            .lines
            .values()
            .filter(|line| line.sent.is_some())
            .count();
        for (key, line) in &mut self.lines {
            if out >= AT_ONCE {
                return;
            }
            if let Some(write) = line.record.begin() {
                line.sent = Some(write.revision);
                context.store().save(key.as_str(), write.bytes);
                out += 1;
            }
        }
    }

    /// Takes the store's answer to a write. Returns whether it was one of
    /// these.
    pub fn answered(
        &mut self,
        key: &str,
        outcome: Result<(), String>,
        context: &mut Context,
    ) -> bool {
        let Some(line) = self.lines.get_mut(key) else {
            return false;
        };
        if let Some(revision) = line.sent.take() {
            line.record.finish(revision, outcome);
        }
        if line.record.status() == Status::Saved {
            self.lines.remove(key);
        }
        self.send(context);
        true
    }

    /// Whether everything is in the store.
    #[must_use]
    pub fn settled(&self) -> bool {
        self.lines.is_empty()
    }

    #[must_use]
    pub fn failed(&self) -> bool {
        self.lines
            .values()
            .any(|line| matches!(line.record.status(), Status::Failed(_)))
    }

    /// Tries every failed write again.
    pub fn retry(&mut self, context: &mut Context) {
        for line in self.lines.values_mut() {
            line.record.retry();
        }
        self.send(context);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::{Command, StoreRequest};

    fn saves(context: &mut Context) -> Vec<(String, Vec<u8>)> {
        context
            .take_commands()
            .into_iter()
            .filter_map(|command| match command {
                Command::Store(StoreRequest::Save { key, value }) => Some((key, value)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn typing_while_a_write_is_out_costs_one_more_write() {
        let mut saver = Saver::default();
        let mut context = Context::default();
        saver.put("m2026-12", b"a".to_vec(), &mut context);
        assert_eq!(saves(&mut context).len(), 1);
        for text in ["ab", "abc", "abcd"] {
            saver.put("m2026-12", text.as_bytes().to_vec(), &mut context);
        }
        assert!(saves(&mut context).is_empty());
        assert!(saver.answered("m2026-12", Ok(()), &mut context));
        assert_eq!(
            saves(&mut context),
            [("m2026-12".to_owned(), b"abcd".to_vec())]
        );
        assert!(!saver.settled());
        saver.answered("m2026-12", Ok(()), &mut context);
        assert!(saver.settled());
        assert!(!saver.answered("m2026-12", Ok(()), &mut context));
    }

    #[test]
    fn a_failed_write_is_kept_and_goes_again_when_asked() {
        let mut saver = Saver::default();
        let mut context = Context::default();
        saver.put("m2026-12", b"kept".to_vec(), &mut context);
        saves(&mut context);
        saver.answered("m2026-12", Err("full".into()), &mut context);
        assert!(saver.failed());
        assert!(!saver.settled());
        assert!(saves(&mut context).is_empty());
        saver.retry(&mut context);
        assert_eq!(
            saves(&mut context),
            [("m2026-12".to_owned(), b"kept".to_vec())]
        );
        assert!(!saver.failed());
    }

    #[test]
    fn many_records_go_a_few_at_a_time() {
        let mut saver = Saver::default();
        let mut context = Context::default();
        for index in 0..20 {
            saver.put(&format!("k{index:02}"), vec![1], &mut context);
        }
        let mut waiting = saves(&mut context);
        assert_eq!(waiting.len(), AT_ONCE);
        let mut written = 0;
        while let Some((key, _)) = waiting.pop() {
            saver.answered(&key, Ok(()), &mut context);
            written += 1;
            waiting.extend(saves(&mut context));
            assert!(waiting.len() <= AT_ONCE);
        }
        assert_eq!(written, 20);
        assert!(saver.settled());
    }
}
