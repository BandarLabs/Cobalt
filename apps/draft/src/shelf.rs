//! The drafts on the reader, and getting their words onto storage.
//!
//! A draft is kept under several keys, one for each piece of it, so that a
//! word typed at the end of a long draft rewrites its last piece and nothing
//! else. The list of drafts is a record of its own: what each is called, how
//! long it is and when it was last written in. That list is a convenience
//! for drawing, never the truth about what exists. The keys are, so a list
//! that was lost or could not be read is made again from them and no draft
//! goes missing with it.

use kobo_json::{ObjectBuilder, Value};
use kobo_sdk::{Context, MAX_STORE_VALUE};
use kobo_state::draft::{Draft as Record, Status};
use kobo_state::record::{self, Schema};
use std::collections::BTreeMap;

/// The key the list of drafts is kept under.
pub const LIST_KEY: &str = "drafts";

/// The most keys this application spends on the pieces of drafts.
///
/// The store holds a fixed number of keys for an application, and the list,
/// the settings and a copy being offered to a computer need theirs. At this
/// many pieces the reader holds several million characters of writing.
pub const MAX_PIECES: usize = 200;

/// One draft, as the list of drafts shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub id: u32,
    /// What the draft's first line calls it.
    pub title: String,
    /// The name the writer gave it, which it goes by instead of its first
    /// line.
    pub name: Option<String>,
    pub words: usize,
    /// When it was last written in, in milliseconds since 1970. Zero when
    /// that is not known.
    pub updated: u64,
}

impl Entry {
    /// What the draft is called on the list, on its page and on a copy.
    #[must_use]
    pub fn shown(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.title)
    }
}

/// The drafts on the reader.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Shelf {
    entries: Vec<Entry>,
    /// The number the next new draft takes. Never reused, so the pieces of
    /// a deleted draft can never be read as part of a later one.
    next: u32,
}

fn schema() -> Schema {
    Schema::new("draft.list", 1, MAX_STORE_VALUE).expect("fixed list schema")
}

impl Shelf {
    /// Reads the saved list.
    ///
    /// # Errors
    ///
    /// When the record is damaged or was written by a newer release. The
    /// caller makes the list again from the keys rather than starting empty.
    pub fn restore(bytes: Option<&[u8]>) -> Result<Self, record::Error> {
        let Some(restored) =
            schema().restore(bytes, |_, _| Err(record::Error::MigrationUnavailable))?
        else {
            return Ok(Self::default());
        };
        let number = |value: &Value, key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .and_then(|text| text.parse::<u64>().ok())
        };
        let payload = &restored.payload;
        let mut shelf = Self {
            entries: Vec::new(),
            next: number(payload, "next")
                .and_then(|next| u32::try_from(next).ok())
                .ok_or(record::Error::Corrupt)?,
        };
        for entry in payload
            .get("drafts")
            .and_then(Value::as_array)
            .ok_or(record::Error::Corrupt)?
        {
            let id = number(entry, "id")
                .and_then(|id| u32::try_from(id).ok())
                .ok_or(record::Error::Corrupt)?;
            if shelf.entries.iter().any(|known| known.id == id) {
                return Err(record::Error::Corrupt);
            }
            shelf.entries.push(Entry {
                id,
                title: entry
                    .get("title")
                    .and_then(Value::as_str)
                    .ok_or(record::Error::Corrupt)?
                    .to_owned(),
                // Absent from a list saved before drafts could be renamed,
                // which a release from then reads past.
                name: entry.get("name").and_then(Value::as_str).map(str::to_owned),
                words: number(entry, "words")
                    .and_then(|words| usize::try_from(words).ok())
                    .ok_or(record::Error::Corrupt)?,
                updated: number(entry, "updated").ok_or(record::Error::Corrupt)?,
            });
            shelf.next = shelf.next.max(id.saturating_add(1));
        }
        Ok(shelf)
    }

    /// The list as it is saved.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let drafts = self
            .entries
            .iter()
            .map(|entry| {
                let mut record = ObjectBuilder::new()
                    .set("id", entry.id.to_string())
                    .set("title", entry.title.as_str())
                    .set("words", entry.words.to_string())
                    .set("updated", entry.updated.to_string());
                if let Some(name) = &entry.name {
                    record = record.set("name", name.as_str());
                }
                record.build()
            })
            .collect::<Vec<_>>();
        schema()
            .encode(
                &ObjectBuilder::new()
                    .set("next", self.next.to_string())
                    .set("drafts", Value::Array(drafts))
                    .build(),
            )
            .unwrap_or_default()
    }

    /// Every draft, the one written in most recently first.
    #[must_use]
    pub fn newest_first(&self) -> Vec<&Entry> {
        let mut entries = self.entries.iter().collect::<Vec<_>>();
        entries.sort_by(|a, b| b.updated.cmp(&a.updated).then(b.id.cmp(&a.id)));
        entries
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub fn get(&self, id: u32) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// Makes room in the list for a new, empty draft and returns its number.
    pub fn add(&mut self, now: u64) -> u32 {
        let id = self.next;
        self.next = self.next.saturating_add(1);
        self.entries.push(Entry {
            id,
            title: crate::manuscript::title_of(""),
            name: None,
            words: 0,
            updated: now,
        });
        id
    }

    /// Records what a draft is now called and how long it is. Returns
    /// whether anything the list shows changed.
    pub fn describe(&mut self, id: u32, title: String, words: usize, now: u64) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            return false;
        };
        let changed = entry.title != title || entry.words != words;
        if changed {
            entry.title = title;
            entry.words = words;
            entry.updated = now;
        }
        changed
    }

    /// Gives a draft a name of the writer's, or takes it away so the draft
    /// goes by its first line again. Returns whether the name changed.
    pub fn rename(&mut self, id: u32, name: Option<String>) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            return false;
        };
        let changed = entry.name != name;
        entry.name = name;
        changed
    }

    pub fn remove(&mut self, id: u32) {
        self.entries.retain(|entry| entry.id != id);
    }

    /// Brings the list into line with the keys actually in the store.
    ///
    /// A draft whose pieces are there and whose entry is not is listed
    /// again, unnamed until it is opened. An entry with no pieces is left
    /// alone: it is a draft with nothing written in it yet. Returns whether
    /// the list changed.
    pub fn reconcile(&mut self, keys: &[String]) -> bool {
        let mut changed = false;
        for id in keys
            .iter()
            .filter_map(|key| piece_of(key))
            .map(|(id, _)| id)
        {
            self.next = self.next.max(id.saturating_add(1));
            if self.get(id).is_none() {
                self.entries.push(Entry {
                    id,
                    title: crate::manuscript::title_of(""),
                    name: None,
                    words: 0,
                    updated: 0,
                });
                changed = true;
            }
        }
        changed
    }
}

/// The key one piece of one draft is kept under.
#[must_use]
pub fn piece_key(id: u32, piece: usize) -> String {
    format!("d{id}.{piece}")
}

/// The draft and the piece a key holds, if it holds one.
#[must_use]
pub fn piece_of(key: &str) -> Option<(u32, usize)> {
    let (id, piece) = key.strip_prefix('d')?.split_once('.')?;
    let plain = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    if !plain(id) || !plain(piece) {
        return None;
    }
    Some((id.parse().ok()?, piece.parse().ok()?))
}

/// How many pieces `id` runs to, going by the last piece of it in the store.
///
/// Not how many are there. A draft whose second piece has gone missing and
/// whose third has not is still three pieces long, and counting up to the
/// gap would open its first piece as though it were the whole draft, ready
/// to be written on over what survives after it. Asked for by its true
/// length, the missing piece comes back as missing and the draft is left
/// alone.
#[must_use]
pub fn pieces_of(id: u32, keys: &[String]) -> usize {
    keys.iter()
        .filter_map(|key| piece_of(key))
        .filter(|(draft, _)| *draft == id)
        .map(|(_, piece)| piece + 1)
        .max()
        .unwrap_or(0)
}

/// Everything waiting to reach storage, and what happened to what was sent.
///
/// One write is out at a time for any key. What is typed meanwhile replaces
/// what is waiting, so a burst of typing costs the store one write and then
/// one more, not one per character. Nothing is ever dropped on a failure:
/// the latest words stay here until a write of them is acknowledged.
#[derive(Debug, Default)]
pub struct Saver {
    records: BTreeMap<String, (Record, Option<u64>)>,
}

impl Saver {
    /// Sets what `key` should hold. Nothing is written until [`Self::flush`].
    pub fn put(&mut self, key: &str, bytes: Vec<u8>) {
        let record = self.records.entry(key.to_owned()).or_insert_with(|| {
            (
                Record::restored(Vec::new(), MAX_STORE_VALUE).expect("an empty record fits"),
                None,
            )
        });
        // A value past the store's limit cannot happen: a piece is closed
        // long before it, and a paragraph is bounded. Were it to, the words
        // stay in the draft and the last good write stays in the store.
        let _unchanged_or_refused = record.0.replace(bytes);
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
        for (key, (record, sent)) in &mut self.records {
            if let Some(write) = record.begin() {
                *sent = Some(write.revision);
                context.store().save(key.as_str(), write.bytes);
            }
        }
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
        self.records.remove(key);
        context.store().forget(key);
    }

    /// Whether every word is on storage.
    #[must_use]
    pub fn settled(&self) -> bool {
        self.records
            .values()
            .all(|(record, _)| record.status() == Status::Saved)
    }

    /// Why the last write failed, if one did and has not been tried again.
    #[must_use]
    pub fn failure(&self) -> Option<&str> {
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
        let restored = Shelf::restore(Some(&shelf.encode())).expect("a list just written");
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
        let newer = String::from_utf8(shelf.encode())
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
        let restored = Shelf::restore(Some(&shelf.encode())).expect("a list just written");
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
            .entries
            .iter()
            .map(|entry| entry.id)
            .collect::<Vec<_>>();
        assert_eq!(ids, [4, 9]);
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
