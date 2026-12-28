//! Where an application keeps what it needs to open where it closed.
//!
//! # Why a key-value store and not a directory
//!
//! An application that can name a path can name `../../../etc/init.d/rcS`, and
//! from then on every caller for the rest of time has to remember to sanitise
//! it. A key namespace deletes the class of mistake rather than defending
//! against it: there is no syntax here that can express somewhere else. The
//! validation in [`kobo_protocol::is_valid_key`] rejects rather than rewrites,
//! because a sanitiser that maps `a/b` and `a-b` onto the same file is a
//! sanitiser that lets one application quietly overwrite its own state.
//!
//! # Why every write is atomic
//!
//! This device loses power. It is a battery in a case with no shutdown button,
//! and the stock reader suspends it without asking. A state file caught
//! half-written is the specific failure that makes an application unopenable
//! for good, which is worse than losing the write: the reader cannot tell the
//! difference between a corrupt file and a broken application, and neither can
//! the application. So every value is written to a temporary file in the same
//! directory, flushed, and then renamed over the old one. A rename within a
//! directory either happened or did not, so a reader either sees the previous
//! value or the new one and never a splice of the two.
//!
//! # Why some keys are allowed to disappear
//!
//! Two different things want to be saved and they want opposite guarantees. A
//! reading position must never be dropped: losing it loses something the
//! reader cannot get back. A book cover is the opposite -- it came off the
//! network and can come off the network again, and the only reason to keep it
//! is that fetching it costs a radio and several seconds of somebody's life.
//!
//! Kept in one namespace, the second starves the first. A shelf of covers is
//! dozens of keys, the cap is [`MAX_STORE_KEYS`], and the failure would be a
//! reader losing their place in a novel because they scrolled past enough
//! artwork. So a key under [`kobo_protocol::CACHE_PREFIX`] is a *cache* key: counted
//! separately, capped separately, and thrown away oldest-first when its own
//! cap is reached. Durable keys have a separate allowance. Cache writes can
//! still fail for invalid values, a full filesystem or an I/O failure.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::private::PrivatePlace;
use kobo_protocol::{
    is_cache_key, is_valid_key, StoreError, StoreRequest, StoreResult, MAX_CACHE_KEYS,
    MAX_LISTED_KEYS, MAX_STORE_KEYS, MAX_STORE_VALUE,
};

/// One application's own small state.
#[derive(Clone, Debug)]
pub struct Store {
    root: Option<PathBuf>,
    private: Option<Private>,
}

/// What is kept somewhere else than on the card.
#[derive(Clone, Debug)]
struct Private {
    key: String,
    /// How the keys begin that are kept there besides that one.
    many: Option<String>,
    /// `None` when the key is set apart and there is nowhere to keep it.
    place: Option<PrivatePlace>,
}

impl Store {
    /// Opens the store an application keeps under `root`.
    ///
    /// The directory is created on the first write rather than here, so an
    /// application that never saves anything leaves nothing behind.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: Some(root.into()),
            private: None,
        }
    }

    /// Sets `key` apart, to be kept in `place` and never beside the others.
    ///
    /// The runtime says so for the application it has just identified. There
    /// is nothing in a request that could ask for it, so in every other
    /// application the same key is an ordinary one, in that application's own
    /// folder. With no `place` a save is refused and nothing is found: the
    /// card is not an answer, see [`crate::private`].
    #[must_use]
    pub fn with_private(mut self, key: &str, place: Option<PrivatePlace>) -> Self {
        self.private = Some(Private {
            key: key.to_owned(),
            many: None,
            place,
        });
        self
    }

    /// Keeps every key that begins with `prefix` in the same private place.
    ///
    /// These are many and each can be done without, so there is an allowance
    /// for all of them together, and what was written longest ago makes room
    /// for what is new. They do not count as the application's other keys do,
    /// and a list of those does not name them.
    #[must_use]
    pub fn with_private_prefix(mut self, prefix: &str) -> Self {
        if let Some(private) = &mut self.private {
            private.many = Some(prefix.to_owned());
        }
        self
    }

    /// A store that refuses everything, for a session with nowhere to write.
    ///
    /// Refusing is the honest answer. Accepting writes and dropping them would
    /// leave an application believing it had saved.
    #[must_use]
    pub const fn unavailable() -> Self {
        Self {
            root: None,
            private: None,
        }
    }

    /// Answers exactly one request.
    #[must_use]
    pub fn handle(&self, request: &StoreRequest) -> StoreResult {
        self.handle_with_write_fault(request, None)
    }

    /// Uses the ordinary validation path, with an optional failure before a write.
    #[must_use]
    pub fn handle_with_write_fault(
        &self,
        request: &StoreRequest,
        fault: Option<crate::WriteFault>,
    ) -> StoreResult {
        let Some(root) = self.root.as_deref() else {
            return StoreResult::Denied(StoreError::Unwritable);
        };
        if let Some(private) = &self.private {
            match request {
                StoreRequest::Save { key, value } if *key == private.key => {
                    return private.save(value, fault);
                }
                StoreRequest::Load { key } if *key == private.key => return private.load(),
                StoreRequest::Forget { key } if *key == private.key => {
                    return private.forget(root);
                }
                StoreRequest::Save { key, value } if private.is_one_of_many(key) => {
                    return private.save_one(key, value, fault);
                }
                StoreRequest::Load { key } if private.is_one_of_many(key) => {
                    return private.load_one(key);
                }
                StoreRequest::Forget { key } if private.is_one_of_many(key) => {
                    return private.forget_one(key);
                }
                StoreRequest::List => return private.list(root),
                _ => {}
            }
        }
        match request {
            StoreRequest::Save { key, value } => Self::save(root, key, value, fault),
            StoreRequest::Load { key } => Self::load(root, key),
            StoreRequest::Forget { key } => Self::forget(root, key),
            StoreRequest::List => Self::list(root),
            // Deliberately not a wildcard. The shelf answers these, and if a
            // caller routed one here it went to the wrong place -- saying so
            // is better than silently denying something that is supported.
            StoreRequest::ShelfWrite { .. }
            | StoreRequest::ShelfRead { .. }
            | StoreRequest::ShelfRemove { .. }
            | StoreRequest::ShelfList => StoreResult::Denied(StoreError::Unwritable),
        }
    }

    fn save(root: &Path, key: &str, value: &[u8], fault: Option<crate::WriteFault>) -> StoreResult {
        if !is_valid_key(key) {
            return StoreResult::Denied(StoreError::BadKey);
        }
        if value.len() > MAX_STORE_VALUE {
            return StoreResult::Denied(StoreError::TooFull);
        }
        // Counted before the write, and only for a key that is not already
        // there, so rewriting an existing value can never be refused for want
        // of room. An application that cannot overwrite its own state is an
        // application that cannot recover from being nearly full.
        let new_key = !root.join(key).exists();
        if new_key && !is_cache_key(key) && Self::count(root) >= MAX_STORE_KEYS {
            return StoreResult::Denied(StoreError::TooFull);
        }
        if let Some(fault) = fault {
            return StoreResult::Denied(fault.error());
        }
        if new_key && is_cache_key(key) {
            if let Err(error) = Self::evict(root, MAX_CACHE_KEYS.saturating_sub(1)) {
                return StoreResult::Denied(crate::persistence::store_error(&error));
            }
        }
        if let Err(error) = crate::persistence::ensure_directory(root) {
            return StoreResult::Denied(crate::persistence::store_error(&error));
        }
        // The temporary name carries the key so two concurrent saves of
        // different keys cannot collide on one scratch file.
        let temporary = root.join(format!(".{key}.writing"));
        if let Err(error) = write_then_rename(&temporary, &root.join(key), value) {
            let _ignored = fs::remove_file(&temporary);
            return StoreResult::Denied(crate::persistence::store_error(&error));
        }
        StoreResult::Saved { key: key.into() }
    }

    fn load(root: &Path, key: &str) -> StoreResult {
        if !is_valid_key(key) {
            return StoreResult::Denied(StoreError::BadKey);
        }
        let file = match fs::File::open(root.join(key)) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return StoreResult::Loaded {
                    key: key.into(),
                    value: None,
                };
            }
            Err(_) => return StoreResult::Denied(StoreError::Unwritable),
        };
        // A damaged or externally replaced file must not allocate beyond the
        // store bound or look like first launch. Preserve it for recovery.
        let mut value = Vec::new();
        if file
            .take(MAX_STORE_VALUE as u64 + 1)
            .read_to_end(&mut value)
            .is_err()
        {
            return StoreResult::Denied(StoreError::Unwritable);
        }
        if value.len() > MAX_STORE_VALUE {
            return StoreResult::Denied(StoreError::TooFull);
        }
        StoreResult::Loaded {
            key: key.into(),
            value: Some(value),
        }
    }

    fn forget(root: &Path, key: &str) -> StoreResult {
        if !is_valid_key(key) {
            return StoreResult::Denied(StoreError::BadKey);
        }
        match crate::persistence::remove(root, &[&root.join(key)]) {
            Ok(()) => StoreResult::Forgotten { key: key.into() },
            Err(_) => StoreResult::Denied(StoreError::Unwritable),
        }
    }

    fn list(root: &Path) -> StoreResult {
        Self::listed(Self::names(root))
    }

    fn listed(names: Vec<String>) -> StoreResult {
        // A cache key is one an application already knows how to do without,
        // so where there is not room for every name it is those that go.
        let (cached, mut keys): (Vec<_>, Vec<_>) =
            names.into_iter().partition(|key| is_cache_key(key));
        let left = MAX_LISTED_KEYS.saturating_sub(keys.len());
        keys.extend(cached.into_iter().take(left));
        keys.truncate(MAX_LISTED_KEYS);
        keys.sort();
        StoreResult::Keys(keys)
    }

    /// Every key on disk, sorted, cache keys included.
    fn names(root: &Path) -> Vec<String> {
        let mut keys: Vec<String> = fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            // A half-finished write is not a key, and neither is anything else
            // that arrived here without going through `save`.
            .filter(|name| is_valid_key(name))
            .collect();
        keys.sort();
        keys
    }

    /// Durable keys only, which is what the cap is about.
    fn count(root: &Path) -> usize {
        Self::names(root)
            .iter()
            .filter(|key| !is_cache_key(key))
            .count()
    }

    /// Throws cache entries away until at most `keep` remain.
    ///
    /// Oldest written first, not least recently read. True recency would mean
    /// a write on every read, and this is flash in a device somebody expects
    /// to last years: spending a write to record that a cover was looked at
    /// costs more than fetching the cover again would. Age of the value is
    /// also the honest measure for what this holds -- artwork that came off a
    /// catalogue page nobody has returned to.
    ///
    /// A file whose age cannot be read sorts oldest, so a directory the clock
    /// went backwards on still shrinks rather than growing without limit.
    ///
    /// Several go at once. Finding the oldest asks the card for the age of
    /// every file, and at the cap that would come with every cover kept.
    fn evict(root: &Path, keep: usize) -> std::io::Result<()> {
        let cached: Vec<String> = Self::names(root)
            .into_iter()
            .filter(|key| is_cache_key(key))
            .collect();
        if cached.len() <= keep {
            return Ok(());
        }
        let keep = keep.saturating_sub(EVICTED_TOGETHER - 1);
        let mut cached: Vec<(SystemTime, String)> = cached
            .into_iter()
            .map(|key| {
                let written = fs::metadata(root.join(&key))
                    .and_then(|data| data.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                (written, key)
            })
            .collect();
        cached.sort();
        for (_, key) in &cached[..cached.len() - keep] {
            match fs::remove_file(root.join(key)) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

impl Private {
    /// The checks an ordinary save makes, in the same order. The number of
    /// keys is not among them: there is one, and it takes no room on the card.
    fn save(&self, value: &[u8], fault: Option<crate::WriteFault>) -> StoreResult {
        if !is_valid_key(&self.key) {
            return StoreResult::Denied(StoreError::BadKey);
        }
        if value.len() > MAX_STORE_VALUE {
            return StoreResult::Denied(StoreError::TooFull);
        }
        if let Some(fault) = fault {
            return StoreResult::Denied(fault.error());
        }
        let Some(place) = &self.place else {
            return StoreResult::Denied(StoreError::Unwritable);
        };
        match place.save(&self.key, value) {
            Ok(()) => StoreResult::Saved {
                key: self.key.clone(),
            },
            Err(error) => StoreResult::Denied(crate::persistence::store_error(&error)),
        }
    }

    fn load(&self) -> StoreResult {
        match self
            .place
            .as_ref()
            .map_or(Ok(None), |place| place.load(&self.key))
        {
            Ok(value) => StoreResult::Loaded {
                key: self.key.clone(),
                value,
            },
            Err(_) => StoreResult::Denied(StoreError::Unwritable),
        }
    }

    /// Clears the private place, and a file of the same name on the card too.
    /// The runtime never puts one there, but somebody asking for this to be
    /// gone means all of it, whoever copied it where.
    fn forget(&self, root: &Path) -> StoreResult {
        let cleared = self.place.as_ref().map_or(
            // Nothing can be said about a place that cannot be reached.
            Err(StoreError::Unwritable),
            |place| place.clear().map_err(|_| StoreError::Unwritable),
        );
        match (cleared, Store::forget(root, &self.key)) {
            (Ok(()), on_the_card) => on_the_card,
            (Err(error), _) => StoreResult::Denied(error),
        }
    }

    fn is_one_of_many(&self, key: &str) -> bool {
        self.many.as_ref().is_some_and(|many| key.starts_with(many))
    }

    /// Saves one of the many, and lets the oldest go when there is no more
    /// room for it. This one is written first: if that fails, nothing is lost.
    fn save_one(&self, key: &str, value: &[u8], fault: Option<crate::WriteFault>) -> StoreResult {
        if !is_valid_key(key) {
            return StoreResult::Denied(StoreError::BadKey);
        }
        if value.len() > MAX_STORE_VALUE {
            return StoreResult::Denied(StoreError::TooFull);
        }
        if let Some(fault) = fault {
            return StoreResult::Denied(fault.error());
        }
        let (Some(place), Some(many)) = (&self.place, &self.many) else {
            return StoreResult::Denied(StoreError::Unwritable);
        };
        let saved = place
            .save(key, value)
            .and_then(|()| place.make_room(many, key, PRIVATE_COUNT, PRIVATE_ROOM));
        match saved {
            Ok(()) => StoreResult::Saved { key: key.into() },
            Err(error) => StoreResult::Denied(crate::persistence::store_error(&error)),
        }
    }

    fn load_one(&self, key: &str) -> StoreResult {
        if !is_valid_key(key) {
            return StoreResult::Denied(StoreError::BadKey);
        }
        match self.place.as_ref().map_or(Ok(None), |p| p.load_one(key)) {
            Ok(value) => StoreResult::Loaded {
                key: key.into(),
                value,
            },
            Err(_) => StoreResult::Denied(StoreError::Unwritable),
        }
    }

    fn forget_one(&self, key: &str) -> StoreResult {
        if !is_valid_key(key) {
            return StoreResult::Denied(StoreError::BadKey);
        }
        match self.place.as_ref().map(|place| place.forget_one(key)) {
            Some(Ok(())) => StoreResult::Forgotten { key: key.into() },
            _ => StoreResult::Denied(StoreError::Unwritable),
        }
    }

    /// Every key, this one from where it is kept and not from the card.
    fn list(&self, root: &Path) -> StoreResult {
        let mut names = Store::names(root);
        names.retain(|name| *name != self.key && !self.is_one_of_many(name));
        if self
            .place
            .as_ref()
            .is_some_and(|place| place.has(&self.key))
        {
            names.push(self.key.clone());
            names.sort();
        }
        Store::listed(names)
    }
}

/// How many of the many private values there may be, and how much room all of
/// them may take. The partition they are on also holds the reader's own
/// software, and on some models little of it is free.
const PRIVATE_COUNT: usize = 64;
const PRIVATE_ROOM: u64 = 8 * 1024 * 1024;

/// How many cache entries make room for the ones that follow.
const EVICTED_TOGETHER: usize = 16;

fn write_then_rename(temporary: &Path, final_path: &Path, value: &[u8]) -> std::io::Result<()> {
    {
        let mut file = fs::File::create(temporary)?;
        file.write_all(value)?;
    }
    crate::persistence::publish(temporary, final_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary_root() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "kobo-store-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ignored = fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn injected_write_failure_keeps_validation_and_does_not_evict_or_replace() {
        let root = temporary_root();
        fs::create_dir_all(&root).unwrap();
        for index in 0..MAX_CACHE_KEYS {
            fs::write(root.join(format!("cache.item-{index}")), b"cached").unwrap();
        }
        fs::write(root.join("note"), b"original").unwrap();
        let store = Store::new(&root);
        let save = |key: &str, value: Vec<u8>| StoreRequest::Save {
            key: key.into(),
            value,
        };
        let fault = Some(crate::WriteFault::NoRoom);
        assert_eq!(
            store.handle_with_write_fault(&save("../note", vec![]), fault),
            StoreResult::Denied(StoreError::BadKey)
        );
        assert_eq!(
            store.handle_with_write_fault(&save("note", vec![0; MAX_STORE_VALUE + 1]), fault),
            StoreResult::Denied(StoreError::TooFull)
        );
        for key in ["note", "cache.new"] {
            assert_eq!(
                store.handle_with_write_fault(&save(key, b"replacement".to_vec()), fault),
                StoreResult::Denied(StoreError::NoRoom)
            );
        }
        assert_eq!(fs::read(root.join("note")).unwrap(), b"original");
        assert_eq!(
            Store::names(&root)
                .iter()
                .filter(|key| is_cache_key(key))
                .count(),
            MAX_CACHE_KEYS
        );
        assert!(!root.join("cache.new").exists());
        assert_eq!(
            store.handle_with_write_fault(&StoreRequest::Load { key: "note".into() }, fault),
            StoreResult::Loaded {
                key: "note".into(),
                value: Some(b"original".to_vec())
            }
        );
        assert_eq!(
            store.handle_with_write_fault(&StoreRequest::Forget { key: "note".into() }, fault),
            StoreResult::Forgotten { key: "note".into() }
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_failed_cache_eviction_does_not_exceed_the_allowance() {
        let root = temporary_root();
        fs::create_dir_all(&root).unwrap();
        for index in 0..MAX_CACHE_KEYS {
            fs::create_dir(root.join(format!("cache.item-{index}"))).unwrap();
        }
        let store = Store::new(&root);
        assert_eq!(
            store.handle(&StoreRequest::Save {
                key: "cache.new".into(),
                value: vec![1]
            }),
            StoreResult::Denied(StoreError::Unwritable)
        );
        assert_eq!(Store::names(&root).len(), MAX_CACHE_KEYS);
        assert!(!root.join("cache.new").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_corrupt_and_unreadable_records_are_distinct_without_deletion() {
        let root = temporary_root();
        let store = Store::new(&root);
        let load = StoreRequest::Load {
            key: "article".into(),
        };
        assert_eq!(
            store.handle(&load),
            StoreResult::Loaded {
                key: "article".into(),
                value: None
            }
        );
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("article"), vec![0; MAX_STORE_VALUE + 1]).unwrap();
        assert_eq!(
            store.handle(&load),
            StoreResult::Denied(StoreError::TooFull)
        );
        assert_eq!(
            fs::metadata(root.join("article")).unwrap().len(),
            MAX_STORE_VALUE as u64 + 1
        );
        fs::remove_file(root.join("article")).unwrap();
        fs::create_dir(root.join("article")).unwrap();
        assert_eq!(
            store.handle(&load),
            StoreResult::Denied(StoreError::Unwritable)
        );
        assert_eq!(
            store.handle(&StoreRequest::Forget {
                key: "article".into()
            }),
            StoreResult::Denied(StoreError::Unwritable)
        );
        assert!(root.join("article").is_dir());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_value_survives_being_saved_and_loaded() {
        let store = Store::new(temporary_root());
        assert_eq!(
            store.handle(&StoreRequest::Save {
                key: "tasks".into(),
                value: b"milk".to_vec(),
            }),
            StoreResult::Saved {
                key: "tasks".into()
            }
        );
        assert_eq!(
            store.handle(&StoreRequest::Load {
                key: "tasks".into()
            }),
            StoreResult::Loaded {
                key: "tasks".into(),
                value: Some(b"milk".to_vec()),
            }
        );
    }

    #[test]
    fn a_key_that_was_never_written_loads_as_nothing() {
        let store = Store::new(temporary_root());
        assert_eq!(
            store.handle(&StoreRequest::Load {
                key: "never".into()
            }),
            StoreResult::Loaded {
                key: "never".into(),
                value: None,
            }
        );
    }

    #[test]
    fn an_empty_value_is_not_the_same_as_no_value() {
        // A cleared list is a real state. An application that could not tell it
        // from a first run would helpfully restore the deleted items.
        let store = Store::new(temporary_root());
        let _ignored = store.handle(&StoreRequest::Save {
            key: "list".into(),
            value: Vec::new(),
        });
        assert_eq!(
            store.handle(&StoreRequest::Load { key: "list".into() }),
            StoreResult::Loaded {
                key: "list".into(),
                value: Some(Vec::new()),
            }
        );
    }

    #[test]
    fn a_key_cannot_name_somewhere_else() {
        let root = temporary_root();
        let store = Store::new(&root);
        for escape in ["../escaped", "..", "/etc/passwd", ".hidden", "a/b"] {
            assert_eq!(
                store.handle(&StoreRequest::Save {
                    key: escape.into(),
                    value: b"x".to_vec(),
                }),
                StoreResult::Denied(StoreError::BadKey),
                "{escape} was accepted"
            );
        }
        // Nothing was created outside the store, and the store itself was never
        // brought into existence by a refused write.
        assert!(!root.exists());
    }

    #[test]
    fn an_oversized_value_is_refused_and_leaves_the_old_one() {
        let store = Store::new(temporary_root());
        let _ignored = store.handle(&StoreRequest::Save {
            key: "k".into(),
            value: b"original".to_vec(),
        });
        assert_eq!(
            store.handle(&StoreRequest::Save {
                key: "k".into(),
                value: vec![0; MAX_STORE_VALUE + 1],
            }),
            StoreResult::Denied(StoreError::TooFull)
        );
        assert_eq!(
            store.handle(&StoreRequest::Load { key: "k".into() }),
            StoreResult::Loaded {
                key: "k".into(),
                value: Some(b"original".to_vec()),
            }
        );
    }

    #[test]
    fn overwriting_still_works_when_the_store_is_full() {
        let root = temporary_root();
        let store = Store::new(&root);
        for index in 0..MAX_STORE_KEYS {
            let _ignored = store.handle(&StoreRequest::Save {
                key: format!("k{index}"),
                value: b"x".to_vec(),
            });
        }
        // A new key has nowhere to go...
        assert_eq!(
            store.handle(&StoreRequest::Save {
                key: "one-more".into(),
                value: b"x".to_vec(),
            }),
            StoreResult::Denied(StoreError::TooFull)
        );
        // ...but an application must always be able to update what it already
        // has, or it can never save its way back out of being full.
        assert_eq!(
            store.handle(&StoreRequest::Save {
                key: "k0".into(),
                value: b"updated".to_vec(),
            }),
            StoreResult::Saved { key: "k0".into() }
        );
    }

    #[test]
    fn forgetting_something_absent_is_a_success() {
        let store = Store::new(temporary_root());
        assert_eq!(
            store.handle(&StoreRequest::Forget {
                key: "absent".into()
            }),
            StoreResult::Forgotten {
                key: "absent".into()
            }
        );
    }

    #[test]
    fn listing_reports_only_finished_writes() {
        let root = temporary_root();
        let store = Store::new(&root);
        let _ignored = store.handle(&StoreRequest::Save {
            key: "real".into(),
            value: b"x".to_vec(),
        });
        // A scratch file left by a write that died mid-flight must not appear
        // as a key, or an application would try to load a half-written value.
        fs::write(root.join(".real.writing"), b"half").expect("scratch");
        assert_eq!(
            store.handle(&StoreRequest::List),
            StoreResult::Keys(vec!["real".into()])
        );
    }

    /// Backdates a value so eviction order is a fact rather than a race.
    ///
    /// Two saves in one test land in the same instant on a filesystem with
    /// coarse timestamps, and then "oldest" is whatever the sort happened to
    /// do. Setting the time makes the test about the policy.
    fn backdate(root: &Path, key: &str, seconds: u64) {
        let handle = fs::File::options()
            .write(true)
            .open(root.join(key))
            .expect("open");
        let when = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000 - seconds);
        handle
            .set_times(fs::FileTimes::new().set_accessed(when).set_modified(when))
            .expect("times");
    }

    fn save(store: &Store, key: &str, value: &[u8]) -> StoreResult {
        store.handle(&StoreRequest::Save {
            key: key.into(),
            value: value.to_vec(),
        })
    }

    fn keys(store: &Store) -> Vec<String> {
        match store.handle(&StoreRequest::List) {
            StoreResult::Keys(keys) => keys,
            other => panic!("expected a listing, got {other:?}"),
        }
    }

    #[test]
    fn a_full_cache_makes_room_by_dropping_the_oldest_rather_than_refusing() {
        let root = temporary_root();
        let store = Store::new(&root);
        for index in 0..MAX_CACHE_KEYS {
            assert!(matches!(
                save(&store, &format!("cache.cover{index:03}"), b"art"),
                StoreResult::Saved { .. }
            ));
            // Oldest first: entry zero is the one that has been there longest.
            backdate(
                &root,
                &format!("cache.cover{index:03}"),
                1000 - index as u64,
            );
        }
        assert_eq!(keys(&store).len(), MAX_CACHE_KEYS);
        assert!(matches!(
            save(&store, "cache.newest", b"art"),
            StoreResult::Saved { .. }
        ));
        let after = keys(&store);
        assert_eq!(after.len(), MAX_CACHE_KEYS + 1 - EVICTED_TOGETHER);
        assert!(after.contains(&"cache.newest".to_owned()));
        assert!(!after.contains(&"cache.cover000".to_owned()));
        let first = format!("cache.cover{EVICTED_TOGETHER:03}");
        assert!(after.contains(&first), "and no more than that");
        assert!(!after.contains(&format!("cache.cover{:03}", EVICTED_TOGETHER - 1)));
    }

    /// An application built against an older runtime refuses a longer listing
    /// than it knew, and what it lists its keys for is the durable ones.
    #[test]
    fn a_listing_names_every_durable_key_however_much_artwork_is_kept() {
        let root = temporary_root();
        let store = Store::new(&root);
        fs::create_dir_all(&root).unwrap();
        for index in 0..MAX_CACHE_KEYS {
            fs::write(root.join(format!("cache.c{index:03}")), b"art").unwrap();
        }
        for index in 0..MAX_STORE_KEYS {
            fs::write(root.join(format!("place{index:03}")), b"page").unwrap();
        }
        let StoreResult::Keys(listed) = store.handle(&StoreRequest::List) else {
            panic!("a listing");
        };
        assert_eq!(listed.len(), MAX_LISTED_KEYS);
        let durable = listed.iter().filter(|key| !is_cache_key(key)).count();
        assert_eq!(durable, MAX_STORE_KEYS);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_shelf_of_artwork_cannot_crowd_out_a_reading_position() {
        let root = temporary_root();
        let store = Store::new(&root);
        for index in 0..MAX_CACHE_KEYS {
            let _ignored = save(&store, &format!("cache.cover{index:03}"), b"art");
        }
        // The durable namespace is untouched by a cache at its cap, which is
        // the whole reason the two are counted apart: the failure this rules
        // out is somebody losing their place in a novel because they scrolled
        // past enough covers.
        assert!(matches!(
            save(&store, "place-in-the-book", b"page 40"),
            StoreResult::Saved { .. }
        ));
        assert_eq!(
            store.handle(&StoreRequest::Load {
                key: "place-in-the-book".into()
            }),
            StoreResult::Loaded {
                key: "place-in-the-book".into(),
                value: Some(b"page 40".to_vec()),
            }
        );
    }

    #[test]
    fn eviction_never_takes_a_durable_key() {
        let root = temporary_root();
        let store = Store::new(&root);
        let _ignored = save(&store, "subscriptions", b"one");
        backdate(&root, "subscriptions", 9_999);
        for index in 0..=MAX_CACHE_KEYS {
            let _ignored = save(&store, &format!("cache.c{index:03}"), b"art");
        }
        // Older than every cache entry, and still here.
        assert!(keys(&store).contains(&"subscriptions".to_owned()));
    }

    #[test]
    fn a_durable_store_at_its_cap_still_refuses() {
        let root = temporary_root();
        let store = Store::new(&root);
        for index in 0..MAX_STORE_KEYS {
            let _ignored = save(&store, &format!("k{index:03}"), b"x");
        }
        assert_eq!(
            save(&store, "one-too-many", b"x"),
            StoreResult::Denied(StoreError::TooFull)
        );
        // Rewriting what is already there is still allowed at the cap.
        assert!(matches!(
            save(&store, "k000", b"y"),
            StoreResult::Saved { .. }
        ));
    }

    #[test]
    fn a_session_with_nowhere_to_write_refuses_rather_than_pretends() {
        let store = Store::unavailable();
        assert_eq!(
            store.handle(&StoreRequest::Save {
                key: "k".into(),
                value: b"x".to_vec(),
            }),
            StoreResult::Denied(StoreError::Unwritable)
        );
    }
}
