//! The drafts on the reader, and getting their words onto storage.
//!
//! A draft is kept under several keys, one for each piece of it, so that a
//! word typed at the end of a long draft rewrites its last piece and nothing
//! else. The list of drafts is a record of its own: what each is called, how
//! long it is and when it was last written in. That list is a convenience
//! for drawing, never the truth about what exists. The keys are, so a list
//! that was lost or could not be read is made again from them and no draft
//! goes missing with it.

use kobo_sdk::{Context, MAX_STORE_VALUE};
use kobo_state::draft::{Draft as Record, Status};
use kobo_state::record;
use std::collections::{BTreeMap, BTreeSet};

pub use kobo_state::writing::{piece_key, piece_of, pieces_of, Shelf, LIST_KEY, MAX_PIECES};

/// Everything waiting to reach storage, and what happened to what was sent.
///
/// One write is out at a time for any key. What is typed meanwhile replaces
/// what is waiting, so a burst of typing costs the store one write and then
/// one more, not one per character. Nothing is ever dropped on a failure:
/// the latest words stay here until a write of them is acknowledged.
#[derive(Debug, Default)]
pub struct Saver {
    invalid: BTreeSet<String>,
    // When erasing across a boundary the shorter index must land first.
    retired: BTreeSet<String>,
    records: BTreeMap<String, (Record, Option<u64>)>,
}

impl Saver {
    pub fn put_index(&mut self, key: &str, bytes: Result<Vec<u8>, record::Error>) {
        match bytes {
            Ok(value) => self.put(key, value),
            Err(_) => {
                self.invalid.insert(key.to_owned());
            }
        }
    }

    /// Sets what `key` should hold. Nothing is written until [`Self::flush`].
    pub fn put(&mut self, key: &str, bytes: Vec<u8>) {
        self.retired.remove(key);
        let record = self.records.entry(key.to_owned()).or_insert_with(|| {
            (
                Record::restored(Vec::new(), MAX_STORE_VALUE).expect("an empty record fits"),
                None,
            )
        });
        if record.0.replace(bytes).is_err() {
            self.invalid.insert(key.to_owned());
        } else {
            self.invalid.remove(key);
        }
    }

    /// Notes that `key` already holds `bytes` in the store, so that typing
    /// the same words again writes nothing.
    ///
    /// Words the store refused are newer than anything it holds, so they
    /// are not replaced by what it read back: a draft closed after a failed
    /// write and opened again would otherwise come back without them, and
    /// the next save would make the loss permanent.
    pub fn loaded(&mut self, key: &str, bytes: Vec<u8>) {
        if self.unsaved(key).is_some() {
            return;
        }
        if let Ok(record) = Record::restored(bytes, MAX_STORE_VALUE) {
            self.records.insert(key.to_owned(), (record, None));
        }
    }

    /// What `key` should hold, when that has not yet reached the store.
    ///
    /// A draft opened again while its last words are still waiting, or were
    /// refused, is opened on these rather than on the store's older copy.
    #[must_use]
    pub fn unsaved(&self, key: &str) -> Option<&[u8]> {
        self.records
            .get(key)
            .filter(|(record, _)| record.status() != Status::Saved)
            .map(|(record, _)| record.bytes())
    }

    /// Sends every record that has changed and is not already on its way.
    pub fn flush(&mut self, context: &mut Context) {
        // An index may lag a text write (the stored pieces let us catch
        // up on open), but it must never promise a piece we failed to save.
        let pending =
            self.records.iter().any(|(key, (record, _))| {
                piece_of(key).is_some() && record.status() != Status::Saved
            }) || self.invalid.iter().any(|key| piece_of(key).is_some());
        for (key, (record, sent)) in &mut self.records {
            if key == LIST_KEY && pending {
                continue;
            }
            if let Some(write) = record.begin() {
                *sent = Some(write.revision);
                context.store().save(key.as_str(), write.bytes);
            }
        }
        if !pending && !self.invalid.contains(LIST_KEY) && self.unsaved(LIST_KEY).is_none() {
            for key in std::mem::take(&mut self.retired) {
                context.store().forget(key);
            }
        }
    }

    /// An interruption before removal leaves the previous, longer draft
    /// readable. Typing into the same piece again cancels its removal.
    pub fn retire(&mut self, key: String) {
        self.records.remove(&key);
        self.invalid.remove(&key);
        self.retired.insert(key);
    }

    /// Takes the store's answer to a write of `key`. Returns whether the
    /// key was one of these.
    pub fn answered(&mut self, key: &str, result: Result<(), String>) -> bool {
        let Some((record, sent)) = self.records.get_mut(key) else {
            return false;
        };
        if let Some(revision) = sent.take() {
            record.finish(revision, result);
        }
        true
    }

    /// Stops keeping `key`, and removes it from the store.
    pub fn forget(&mut self, key: &str, context: &mut Context) {
        self.invalid.remove(key);
        self.records.remove(key);
        self.retired.remove(key);
        context.store().forget(key);
    }

    /// Whether every word is on storage.
    #[must_use]
    pub fn settled(&self) -> bool {
        self.invalid.is_empty()
            && self.retired.is_empty()
            && self
                .records
                .values()
                .all(|(record, _)| record.status() == Status::Saved)
    }

    /// Why the last write failed, if one did and has not been tried again.
    #[must_use]
    pub fn failure(&self) -> Option<&str> {
        if !self.invalid.is_empty() {
            return Some("Draft could not prepare this save.");
        }
        self.records
            .values()
            .find_map(|(record, _)| match record.status() {
                Status::Failed(reason) => Some(reason),
                _ => None,
            })
    }

    /// Tries every failed write again.
    pub fn retry(&mut self, context: &mut Context) {
        for (record, _) in self.records.values_mut() {
            record.retry();
        }
        self.flush(context);
    }

    /// Lets go of every record that is safely stored, except `keep`.
    ///
    /// Called when a draft is closed, so the pieces of every draft opened in
    /// a session are not all held in memory to the end of it.
    pub fn release_settled(&mut self, keep: &[&str]) {
        self.records.retain(|key, (record, _)| {
            keep.contains(&key.as_str()) || record.status() != Status::Saved
        });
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
    fn the_list_of_drafts_survives_being_saved_and_read_back() {
        let mut shelf = Shelf::default();
        let first = shelf.add(1_000);
        let second = shelf.add(2_000);
        assert!(shelf.describe(first, "The harbour".into(), 412, 3_000));
        assert!(!shelf.describe(first, "The harbour".into(), 412, 9_000));
        let restored = Shelf::restore(Some(&shelf.encode().unwrap())).expect("a list just written");
        assert_eq!(restored, shelf);
        let order = restored
            .newest_first()
            .iter()
            .map(|entry| entry.id)
            .collect::<Vec<_>>();
        assert_eq!(order, [first, second]);
        assert_eq!(restored.get(first).map(|entry| entry.updated), Some(3_000));
        assert_eq!(Shelf::restore(None), Ok(Shelf::default()));
    }

    #[test]
    fn a_damaged_or_newer_list_is_refused_rather_than_read_as_empty() {
        assert!(Shelf::restore(Some(b"")).is_err());
        assert!(Shelf::restore(Some(b"{\"drafts\":[]}")).is_err());
        let mut shelf = Shelf::default();
        shelf.add(1);
        let newer = String::from_utf8(shelf.encode().unwrap())
            .expect("json")
            .replace("\"version\":1", "\"version\":2");
        assert_eq!(
            Shelf::restore(Some(newer.as_bytes())),
            Err(record::Error::NewerVersion)
        );
    }

    #[test]
    fn a_number_is_never_given_to_a_second_draft() {
        let mut shelf = Shelf::default();
        let first = shelf.add(1);
        shelf.remove(first);
        assert_ne!(shelf.add(2), first);
        let restored = Shelf::restore(Some(&shelf.encode().unwrap())).expect("a list just written");
        let mut restored = restored;
        assert!(restored.add(3) > first + 1);
    }

    #[test]
    fn a_draft_whose_pieces_are_stored_is_listed_even_when_the_list_lost_it() {
        let keys = [
            "drafts".to_owned(),
            "prefs".to_owned(),
            piece_key(4, 0),
            piece_key(4, 1),
            piece_key(9, 0),
            "d9.x".to_owned(),
            "d.0".to_owned(),
            "d07.-1".to_owned(),
        ];
        let mut shelf = Shelf::default();
        assert!(shelf.reconcile(&keys));
        let ids = shelf
            .newest_first()
            .iter()
            .map(|entry| entry.id)
            .collect::<Vec<_>>();
        assert_eq!(ids, [9, 4]);
        assert!(!shelf.reconcile(&keys));
        assert_eq!(shelf.add(1), 10);
        assert_eq!(pieces_of(4, &keys), 2);
        assert_eq!(pieces_of(9, &keys), 1);
        assert_eq!(pieces_of(5, &keys), 0);
        // A piece missing from the middle does not shorten the draft.
        let holed = [piece_key(7, 0), piece_key(7, 2)];
        assert_eq!(pieces_of(7, &holed), 3);
        assert_eq!(piece_of("d12.3"), Some((12, 3)));
        assert_eq!(piece_of("drafts"), None);
    }

    #[test]
    fn typing_while_a_write_is_out_costs_one_more_write_and_not_one_a_key() {
        let mut saver = Saver::default();
        let mut context = Context::default();
        saver.put("d1.0", b"a".to_vec());
        saver.flush(&mut context);
        assert_eq!(saves(&mut context), [("d1.0".to_owned(), b"a".to_vec())]);
        for text in ["ab", "abc", "abcd"] {
            saver.put("d1.0", text.as_bytes().to_vec());
            saver.flush(&mut context);
        }
        assert!(saves(&mut context).is_empty());
        assert!(!saver.settled());
        assert!(saver.answered("d1.0", Ok(())));
        assert!(!saver.settled());
        saver.flush(&mut context);
        assert_eq!(saves(&mut context), [("d1.0".to_owned(), b"abcd".to_vec())]);
        saver.answered("d1.0", Ok(()));
        assert!(saver.settled());
        assert!(!saver.answered("other", Ok(())));
    }

    #[test]
    fn a_failed_write_keeps_the_words_and_goes_again_when_asked() {
        let mut saver = Saver::default();
        let mut context = Context::default();
        saver.put("d1.0", b"kept".to_vec());
        saver.flush(&mut context);
        saves(&mut context);
        saver.answered("d1.0", Err("the store could not be written".into()));
        assert_eq!(saver.failure(), Some("the store could not be written"));
        saver.put("d1.0", b"kept and more".to_vec());
        saver.flush(&mut context);
        assert!(saves(&mut context).is_empty());
        saver.retry(&mut context);
        assert_eq!(
            saves(&mut context),
            [("d1.0".to_owned(), b"kept and more".to_vec())]
        );
        assert_eq!(saver.failure(), None);
    }

    #[test]
    fn words_already_in_the_store_are_not_written_again() {
        let mut saver = Saver::default();
        let mut context = Context::default();
        saver.loaded("d1.0", b"as it was".to_vec());
        saver.put("d1.0", b"as it was".to_vec());
        saver.flush(&mut context);
        assert!(saves(&mut context).is_empty());
        assert!(saver.settled());
        saver.release_settled(&["drafts"]);
        assert!(!saver.answered("d1.0", Ok(())));
    }
}
