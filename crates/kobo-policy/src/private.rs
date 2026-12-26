//! A second place for values that must not leave the reader with its card.
//!
//! # Why the card will not do
//!
//! Everything else an application saves is on the book partition, which a
//! computer sees as a drive the moment the cable goes in, and which a backup
//! copies whole. That is right for a reading position. What keeps somebody
//! signed in to a site is not a reading position: whoever has the file is
//! signed in, on any machine. So it is kept on the reader's own partition,
//! which the cable does not show and no backup reads.
//!
//! # Why there is a mark on the card
//!
//! The same distance is a trouble the other way round. Removing an
//! application, or Cobalt, is mostly done from a computer, and a computer
//! cannot reach this place to empty it. So the value is sealed, and the key
//! to it is the mark: a small file on the card, among the state of the
//! application the place belongs to. Either half is worth nothing alone.
//! Whatever takes the application or Cobalt away takes the mark away too, and
//! from that moment nobody can read what is left here, whatever becomes of
//! it. The runtime clears it when it next looks.
//!
//! That makes the mark a secret like any other. A backup leaves it out, or
//! somebody who has the backup and the reader has both halves.
//!
//! A mark that is missing, or damaged, or is not the one a value was sealed
//! with means that nothing is kept. That is what removal looks like from
//! here, so it is no failure and is not reported as one.
//!
//! # Why nothing falls back to the card
//!
//! A value that cannot be kept here is refused, and the application is told.
//! Saving it on the card in that case would put it in the one place it was
//! meant to be kept out of, and nobody would be told that it had happened.

use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::{Component, Path, PathBuf};

use kobo_protocol::MAX_STORE_VALUE;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305, NONCE_LEN};

/// How a mark's name begins; the name of its place follows. The dot in front
/// keeps it out of reach of the application whose folder it lies in: no key
/// may begin with one.
const MARK: &str = ".private-";

const KEY_LEN: usize = 32;

/// The first byte of a sealed value. Another way of sealing gets another.
const VERSION: u8 = 1;

/// What sealing adds: the version, the nonce and the tag.
const SEALING: usize = 1 + NONCE_LEN + 16;

/// Whether a path inside an installation is a mark, which no copy of the
/// card's folders may hold.
#[must_use]
pub fn is_mark(inside: &Path) -> bool {
    let mut parts = inside.components();
    let mut next = || match parts.next() {
        Some(Component::Normal(part)) => part.to_str(),
        _ => None,
    };
    next() == Some("state")
        && next().is_some()
        && next().is_some_and(|name| name.starts_with(MARK))
        && parts.next().is_none()
}

/// Takes away the marks among one application's state, so that nothing it
/// kept off the card can be read again.
///
/// Apart from [`PrivatePlace`] because whoever removes an application may be
/// a computer with the card mounted, which reaches the marks and nothing else.
///
/// # Errors
///
/// When a mark is there and could not be removed.
pub fn remove_marks(state: &Path) -> io::Result<()> {
    let mut removed = false;
    for entry in entries(state)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(MARK))
        {
            removed |= remove_whatever(&entry.path())?;
        }
    }
    if removed {
        crate::persistence::sync_directory(state)?;
    }
    Ok(())
}

/// The same for every application of an installation.
///
/// # Errors
///
/// As [`remove_marks`].
pub fn remove_every_mark(installation: &Path) -> io::Result<()> {
    for entry in entries(&installation.join("state"))? {
        remove_marks(&entry?.path())?;
    }
    Ok(())
}

/// What lies in a folder, or nothing when there is no folder of that name. A
/// link is not followed: what it leads to is not part of the installation.
fn entries(folder: &Path) -> io::Result<impl Iterator<Item = io::Result<fs::DirEntry>>> {
    let stands = match fs::symlink_metadata(folder) {
        Ok(found) => found.is_dir(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    let listing = if stands {
        Some(fs::read_dir(folder)?)
    } else {
        None
    };
    Ok(listing.into_iter().flatten())
}

/// What a mark holds. It has no `Debug`, so that no log and no failed
/// assertion can print it.
struct Key([u8; KEY_LEN]);

impl Key {
    fn new() -> io::Result<Self> {
        let mut bytes = [0; KEY_LEN];
        kobo_abi::entropy::random_bytes(&mut bytes)?;
        Ok(Self(bytes))
    }

    fn cipher(&self) -> io::Result<LessSafeKey> {
        UnboundKey::new(&CHACHA20_POLY1305, &self.0)
            .map(LessSafeKey::new)
            .map_err(|_| io::Error::other("the key does not fit the cipher"))
    }
}

/// One application's private place.
#[derive(Clone, Debug)]
pub struct PrivatePlace {
    /// The folder all private places share. Only the runtime writes in it.
    home: PathBuf,
    folder: PathBuf,
    name: String,
    mark: PathBuf,
}

/// Whether a folder stands at `path`.
///
/// Anything else there is refused, a link above all. Only the superuser can
/// have put it there, but a link would carry what is written to wherever it
/// points, and that can be the card.
fn folder_stands(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => Ok(true),
        Ok(_) => Err(io::Error::other("not a folder of the runtime's own")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// The same for a file.
fn file_stands(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_file() => Ok(true),
        Ok(_) => Err(io::Error::other("not a file of the runtime's own")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Removes whatever is at `path`: a folder with all it holds, anything else
/// by its name alone. A link goes and what it points at stays. Answers whether
/// there was anything.
fn remove_whatever(path: &Path) -> io::Result<bool> {
    let removed = match fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) => Err(error),
    };
    match removed {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(unix)]
fn close_to_others(folder: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    if fs::symlink_metadata(folder)?.permissions().mode() & 0o7777 == 0o700 {
        return Ok(());
    }
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700))
}

/// Windows keeps a folder under the user's profile to that user, and no
/// reader runs it.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps, reason = "the other arm can fail")]
fn close_to_others(_: &Path) -> io::Result<()> {
    Ok(())
}

/// Writes a file that was not there before. Made anew rather than opened, so
/// that it never has another mode than this one, not even for a moment, and
/// so that nothing already lying under the name is written through.
fn write_new(path: &Path, value: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)?.write_all(value)
}

impl PrivatePlace {
    /// The place called `name` in `home`, for the application whose state is
    /// kept in `state` on the card. Nothing is made until something is saved.
    #[must_use]
    pub fn new(home: impl Into<PathBuf>, name: &str, state: &Path) -> Self {
        let home = home.into();
        Self {
            folder: home.join(name),
            home,
            name: name.to_owned(),
            mark: state.join(format!("{MARK}{name}")),
        }
    }

    fn temporary(&self, key: &str) -> PathBuf {
        self.folder.join(format!(".{key}.writing"))
    }

    /// Makes the folders, or says why there is nowhere to write.
    fn prepare(&self) -> io::Result<()> {
        // What the shared folder lies in belongs to other parts of the
        // runtime too, so it is made as they make it and its mode is left.
        if let Some(above) = self.home.parent() {
            if !folder_stands(above)? {
                fs::create_dir_all(above)?;
            }
        }
        for folder in [&self.home, &self.folder] {
            folder_stands(folder)?;
            crate::persistence::ensure_directory(folder)?;
            close_to_others(folder)?;
        }
        Ok(())
    }

    /// The key on the card, or `None` when what is there cannot be one.
    ///
    /// A card that does not answer is a failure and not a missing mark: it may
    /// answer next time, and until then nothing must be cleared.
    fn key(&self) -> io::Result<Option<Key>> {
        match fs::symlink_metadata(&self.mark) {
            Ok(found) if found.is_file() => {}
            Ok(_) => return Ok(None),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        }
        let mut bytes = Vec::with_capacity(KEY_LEN + 1);
        fs::File::open(&self.mark)?
            .take(KEY_LEN as u64 + 1)
            .read_to_end(&mut bytes)?;
        Ok(bytes.try_into().ok().map(Key))
    }

    /// Makes a key and puts it on the card, flushed. It is there before
    /// anything is sealed with it: a value whose key was lost with the power
    /// would be cleared at the next start, after the application had been
    /// told that it was saved.
    fn put_key(&self) -> io::Result<Key> {
        let Some(state) = self.mark.parent() else {
            return Err(io::Error::other("the mark has no folder"));
        };
        let key = Key::new()?;
        crate::persistence::ensure_directory(state)?;
        remove_whatever(&self.mark)?;
        let put = write_new(&self.mark, &key.0)
            .and_then(|()| kobo_protocol::durability::sync_file(&self.mark))
            .and_then(|()| crate::persistence::sync_directory(state));
        if let Err(error) = put {
            let _ignored = fs::remove_file(&self.mark);
            return Err(error);
        }
        Ok(key)
    }

    /// What a value is sealed to besides its key. One copied to another
    /// place, or to another name in this one, does not open there.
    fn bound_to(&self, key: &str) -> Vec<u8> {
        [&[VERSION], self.name.as_bytes(), &[0], key.as_bytes()].concat()
    }

    fn seal(&self, with: &Key, key: &str, value: &[u8]) -> io::Result<Vec<u8>> {
        let mut nonce = [0; NONCE_LEN];
        kobo_abi::entropy::random_bytes(&mut nonce)?;
        let mut sealed = Vec::with_capacity(value.len() + SEALING);
        sealed.push(VERSION);
        sealed.extend(nonce);
        sealed.extend(value);
        let tag = with
            .cipher()?
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(self.bound_to(key)),
                &mut sealed[1 + NONCE_LEN..],
            )
            .map_err(|_| io::Error::other("the value could not be sealed"))?;
        sealed.extend(tag.as_ref());
        Ok(sealed)
    }

    /// Opens a sealed value, or answers `None` when this key does not open it.
    fn unseal(&self, with: &Key, key: &str, mut sealed: Vec<u8>) -> io::Result<Option<Vec<u8>>> {
        if sealed.len() < SEALING || sealed[0] != VERSION {
            return Ok(None);
        }
        let mut body = sealed.split_off(1 + NONCE_LEN);
        let Ok(nonce) = Nonce::try_assume_unique_for_key(&sealed[1..]) else {
            return Ok(None);
        };
        let opened = with
            .cipher()?
            .open_in_place(nonce, Aad::from(self.bound_to(key)), &mut body)
            .map(|value| value.len());
        Ok(opened.ok().map(|length| {
            body.truncate(length);
            body
        }))
    }

    pub(crate) fn save(&self, key: &str, value: &[u8]) -> io::Result<()> {
        self.prepare()?;
        let kept = self.folder.join(key);
        file_stands(&kept)?;
        let with = match self.key()? {
            Some(with) => with,
            None if self.is_waiting_for_the_card()? => {
                return Err(io::Error::other("the card that holds the key is away"));
            }
            None => self.put_key()?,
        };
        let sealed = self.seal(&with, key, value)?;
        // Left by a save that lost its power halfway.
        let temporary = self.temporary(key);
        remove_whatever(&temporary)?;
        let written = write_new(&temporary, &sealed)
            .and_then(|()| crate::persistence::publish(&temporary, &kept));
        if written.is_err() {
            let _ignored = fs::remove_file(&temporary);
        }
        written
    }

    /// Whether something is kept while the folder of its key is gone. That is
    /// what a card that dropped out looks like. A new key made now would take
    /// the place of the old one, and all that was kept would be lost for good.
    fn is_waiting_for_the_card(&self) -> io::Result<bool> {
        if self.mark.parent().is_some_and(Path::is_dir) {
            return Ok(false);
        }
        for found in fs::read_dir(&self.folder)? {
            // What begins with a dot is a save that lost its power halfway.
            if !found?.file_name().to_string_lossy().starts_with('.') {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn has(&self, key: &str) -> bool {
        self.load(key).is_ok_and(|value| value.is_some())
    }

    /// Reads what is kept under `key`, or says that nothing is. What cannot
    /// be opened is nothing, and is cleared: its key is gone, so it can never
    /// be opened again. With the folder of the key gone too it is left alone:
    /// that is also what a card that dropped out looks like, and it comes
    /// back. [`Self::settle`] clears it at the next start if it does not.
    pub(crate) fn load(&self, key: &str) -> io::Result<Option<Vec<u8>>> {
        let Some(found) = self.read(key)? else {
            return Ok(None);
        };
        if found.is_some() {
            return Ok(found);
        }
        if self.mark.parent().is_some_and(Path::is_dir) {
            // A clearing that fails changes nothing here. It is tried again
            // at the next start, and what is left stays shut.
            let _ignored = self.clear();
        }
        Ok(None)
    }

    /// The same for a value that is one of many. One of them that is damaged
    /// goes alone, as it says nothing about the others.
    pub(crate) fn load_one(&self, key: &str) -> io::Result<Option<Vec<u8>>> {
        let Some(found) = self.read(key)? else {
            return Ok(None);
        };
        if found.is_none() && self.key()?.is_some() {
            let _ignored = self.forget_one(key);
        }
        Ok(found)
    }

    /// What is kept under `key`: `None` when there is no such file, and
    /// `Some(None)` when there is one that does not open.
    #[allow(
        clippy::option_option,
        reason = "one caller forgets a file that does not open, and leaves one that is not there"
    )]
    fn read(&self, key: &str) -> io::Result<Option<Option<Vec<u8>>>> {
        let kept = self.folder.join(key);
        if !folder_stands(&self.home)? || !folder_stands(&self.folder)? || !file_stands(&kept)? {
            return Ok(None);
        }
        let Some(with) = self.key()? else {
            return Ok(Some(None));
        };
        let longest = MAX_STORE_VALUE + SEALING;
        let mut sealed = Vec::new();
        fs::File::open(&kept)?
            .take(longest as u64 + 1)
            .read_to_end(&mut sealed)?;
        if sealed.len() > longest {
            return Ok(Some(None));
        }
        self.unseal(&with, key, sealed).map(Some)
    }

    /// Takes one value away and leaves the others.
    pub(crate) fn forget_one(&self, key: &str) -> io::Result<()> {
        if !folder_stands(&self.home)? || !folder_stands(&self.folder)? {
            return Ok(());
        }
        if remove_whatever(&self.folder.join(key))? {
            crate::persistence::sync_directory(&self.folder)?;
        }
        Ok(())
    }

    /// Takes away the values written longest ago among those whose names begin
    /// with `prefix`, until there are no more than `count` and they take no
    /// more than `room` bytes. The one called `new` stays whatever it takes.
    pub(crate) fn make_room(
        &self,
        prefix: &str,
        new: &str,
        count: usize,
        room: u64,
    ) -> io::Result<()> {
        let mut others = Vec::new();
        let mut taken = 0;
        for entry in fs::read_dir(&self.folder)? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !name.starts_with(prefix) {
                continue;
            }
            let data = entry.metadata()?;
            taken += data.len();
            if name != new {
                // One whose age cannot be read goes first, so that a clock
                // that ran backwards does not keep it for ever.
                let written = data.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                others.push((written, name, data.len()));
            }
        }
        others.sort();
        let mut left = others.len() + 1;
        for (_, name, size) in others {
            if left <= count && taken <= room {
                break;
            }
            remove_whatever(&self.folder.join(name))?;
            left -= 1;
            taken -= size;
        }
        Ok(())
    }

    /// Empties the place and takes it away, folder, mark and all.
    ///
    /// The whole folder goes and not the one file, so that a half-written
    /// copy beside it goes too. Nothing here is refused for being a link: a
    /// link in place of the folder is removed itself, since a place that
    /// could not be cleared would be worse than one that could not be used.
    ///
    /// # Errors
    ///
    /// When something could not be removed. The mark and what it opens are
    /// tried apart, since either one gone is enough to shut the place for
    /// good. [`Self::settle`] finishes the rest.
    pub fn clear(&self) -> io::Result<()> {
        let unmarked = self.remove_mark();
        self.remove_folder()?;
        unmarked
    }

    fn remove_mark(&self) -> io::Result<()> {
        match self.mark.parent() {
            Some(state) if remove_whatever(&self.mark)? => {
                crate::persistence::sync_directory(state)
            }
            _ => Ok(()),
        }
    }

    fn remove_folder(&self) -> io::Result<()> {
        if fs::symlink_metadata(&self.home).is_ok_and(|found| found.is_dir()) {
            remove_whatever(&self.folder)?;
            crate::persistence::sync_directory(&self.home)?;
        } else {
            remove_whatever(&self.home)?;
        }
        // The shared folder goes with the last place in it.
        if fs::remove_dir(&self.home).is_ok() {
            if let Some(above) = self.home.parent() {
                crate::persistence::sync_directory(above)?;
            }
        }
        Ok(())
    }

    /// Clears the place unless its application is `installed` and its mark
    /// still stands. Asked before the application starts.
    ///
    /// # Errors
    ///
    /// As [`Self::clear`], or when the card does not answer. The place must
    /// not be used then: what it holds may belong to an application, or to a
    /// Cobalt, that was removed.
    pub fn settle(&self, installed: bool) -> io::Result<()> {
        if installed && self.key()?.is_some() {
            return Ok(());
        }
        self.clear()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::store::Store;
    use crate::WriteFault;
    use kobo_protocol::{StoreError, StoreRequest, StoreResult, MAX_STORE_KEYS, MAX_STORE_VALUE};
    use std::os::unix::fs::{symlink, PermissionsExt as _};

    const KEY: &str = "cookies";

    /// A reader with two partitions: the card, and its own.
    struct Reader(PathBuf);

    impl Reader {
        fn new(name: &str) -> Self {
            let base = std::env::temp_dir().join(format!(
                "cobalt-private-place-{}-{name}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ignored = fs::remove_dir_all(&base);
            fs::create_dir_all(base.join("card")).unwrap();
            fs::create_dir_all(base.join("own")).unwrap();
            Self(base)
        }
        fn state(&self) -> PathBuf {
            self.0.join("card/state/browser")
        }
        fn home(&self) -> PathBuf {
            self.0.join("own/cobalt/private")
        }
        fn folder(&self) -> PathBuf {
            self.home().join("browser")
        }
        fn place(&self) -> PrivatePlace {
            PrivatePlace::new(self.home(), "browser", &self.state())
        }
        fn mark(&self) -> PathBuf {
            self.state().join(".private-browser")
        }
        /// The bytes of every file under `below`, one after another.
        fn all_bytes(&self, below: &str) -> Vec<u8> {
            let mut pending = vec![self.0.join(below)];
            let mut all = Vec::new();
            while let Some(folder) = pending.pop() {
                for entry in fs::read_dir(folder).unwrap().flatten() {
                    if entry.path().is_dir() {
                        pending.push(entry.path());
                    } else {
                        all.extend(fs::read(entry.path()).unwrap());
                    }
                }
            }
            all
        }
        fn store(&self) -> Store {
            Store::new(self.state()).with_private(KEY, Some(self.place()))
        }
        /// What lies in a folder, hidden names too, or nothing when it is gone.
        fn names(folder: &Path) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(folder)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Reader {
        fn drop(&mut self) {
            let _ignored = fs::remove_dir_all(&self.0);
        }
    }

    fn save(store: &Store, key: &str, value: &[u8]) -> StoreResult {
        store.handle(&StoreRequest::Save {
            key: key.into(),
            value: value.to_vec(),
        })
    }

    fn load(store: &Store, key: &str) -> StoreResult {
        store.handle(&StoreRequest::Load { key: key.into() })
    }

    fn forget(store: &Store) -> StoreResult {
        store.handle(&StoreRequest::Forget { key: KEY.into() })
    }

    fn found(value: Option<&[u8]>) -> StoreResult {
        StoreResult::Loaded {
            key: KEY.into(),
            value: value.map(<[u8]>::to_vec),
        }
    }

    fn refused() -> StoreResult {
        StoreResult::Denied(StoreError::Unwritable)
    }

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
    }

    #[test]
    fn one_key_is_kept_off_the_card_and_every_other_beside_the_rest() {
        let reader = Reader::new("apart");
        let store = reader.store();
        assert_eq!(load(&store, KEY), found(None));
        assert!(!reader.home().exists(), "asking made a folder");
        assert!(matches!(
            save(&store, KEY, b"jar"),
            StoreResult::Saved { .. }
        ));
        assert!(matches!(
            save(&store, "history", b"h"),
            StoreResult::Saved { .. }
        ));
        assert_eq!(Reader::names(&reader.folder()), [KEY]);
        assert_eq!(
            Reader::names(&reader.state()),
            [".private-browser", "history"]
        );
        assert_eq!(load(&store, KEY), found(Some(b"jar")));
        assert_eq!(
            store.handle(&StoreRequest::List),
            StoreResult::Keys(vec![KEY.into(), "history".into()])
        );
    }

    #[test]
    fn the_folders_are_closed_to_others_and_so_is_every_file_at_every_moment() {
        let reader = Reader::new("modes");
        let store = reader.store();
        let _ignored = save(&store, KEY, b"one");
        // Opened up by something else, and closed again by the next save.
        for folder in [reader.home(), reader.folder()] {
            fs::set_permissions(folder, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::set_permissions(reader.folder().join(KEY), fs::Permissions::from_mode(0o644)).unwrap();
        let _ignored = save(&store, KEY, b"two");
        assert_eq!(mode(&reader.home()), 0o700);
        assert_eq!(mode(&reader.folder()), 0o700);
        assert_eq!(mode(&reader.folder().join(KEY)), 0o600);
        let fresh = reader.0.join("fresh");
        write_new(&fresh, b"x").unwrap();
        assert_eq!(mode(&fresh), 0o600, "before it has its name too");
        assert!(write_new(&fresh, b"y").is_err(), "written over");
    }

    #[test]
    fn a_save_puts_a_new_file_in_place_of_the_old_one() {
        use std::os::unix::fs::MetadataExt as _;
        let reader = Reader::new("renamed");
        let store = reader.store();
        let _ignored = save(&store, KEY, b"one");
        let kept = reader.folder().join(KEY);
        // Held open, so that its number cannot be given to the next file.
        let before = fs::File::open(&kept).unwrap();
        let _ignored = save(&store, KEY, b"two");
        assert_ne!(
            before.metadata().unwrap().ino(),
            fs::metadata(&kept).unwrap().ino()
        );
        assert_eq!(Reader::names(&reader.folder()), [KEY]);
    }

    #[test]
    fn a_card_that_drops_out_for_a_moment_signs_nobody_out() {
        let reader = Reader::new("dropped-out");
        let store = reader.store();
        let _ignored = save(&store, KEY, b"jar");
        let away = reader.0.join("away");
        fs::rename(reader.0.join("card"), &away).unwrap();
        assert_eq!(load(&store, KEY), found(None));
        fs::rename(&away, reader.0.join("card")).unwrap();
        assert_eq!(load(&store, KEY), found(Some(b"jar")));
        // Still gone at the next start, it was removed.
        fs::remove_dir_all(reader.0.join("card")).unwrap();
        reader.place().settle(true).unwrap();
        assert!(!reader.home().exists());
    }

    #[test]
    fn a_save_while_the_card_is_away_fails_and_leaves_what_was_kept() {
        let reader = Reader::new("saved-while-away");
        let store = reader.store();
        let _ignored = save(&store, KEY, b"jar");
        let away = reader.0.join("away");
        fs::rename(reader.0.join("card"), &away).unwrap();
        assert!(!matches!(
            save(&store, KEY, b"newer"),
            StoreResult::Saved { .. }
        ));
        assert!(
            !reader.0.join("card").exists(),
            "a folder in place of the card"
        );
        fs::rename(&away, reader.0.join("card")).unwrap();
        assert_eq!(load(&store, KEY), found(Some(b"jar")));
        assert!(matches!(
            save(&store, KEY, b"newer"),
            StoreResult::Saved { .. }
        ));
        assert_eq!(load(&store, KEY), found(Some(b"newer")));
    }

    #[test]
    fn a_link_in_place_of_a_folder_is_refused_and_nothing_goes_through_it() {
        for at in [
            "own/cobalt",
            "own/cobalt/private",
            "own/cobalt/private/browser",
        ] {
            let reader = Reader::new(&format!("link-{}", at.len()));
            let store = reader.store();
            let elsewhere = reader.0.join("card/elsewhere");
            fs::create_dir_all(elsewhere.join("private/browser")).unwrap();
            fs::create_dir_all(elsewhere.join("browser")).unwrap();
            let link = reader.0.join(at);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            symlink(&elsewhere, &link).unwrap();
            assert_eq!(save(&store, KEY, b"jar"), refused(), "{at}");
            for folder in ["", "browser", "private/browser"] {
                assert!(!elsewhere.join(folder).join(KEY).exists(), "{at}");
            }
            assert!(
                !reader.state().join(KEY).exists(),
                "it fell back to the card"
            );
        }
    }

    #[test]
    fn nothing_is_read_through_a_link() {
        let reader = Reader::new("read-link");
        let store = reader.store();
        let _ignored = save(&store, KEY, b"jar");
        let planted = reader.0.join("card/planted");
        fs::create_dir_all(&planted).unwrap();
        fs::write(planted.join(KEY), b"planted").unwrap();

        let kept = reader.folder().join(KEY);
        fs::remove_file(&kept).unwrap();
        symlink(planted.join(KEY), &kept).unwrap();
        assert_eq!(load(&store, KEY), refused());
        assert_eq!(save(&store, KEY, b"new"), refused());
        assert_eq!(fs::read(planted.join(KEY)).unwrap(), b"planted");

        fs::remove_dir_all(reader.folder()).unwrap();
        symlink(&planted, reader.folder()).unwrap();
        assert_eq!(load(&store, KEY), refused());
        // Clearing is not refused, or the owner could never get rid of it.
        assert!(matches!(forget(&store), StoreResult::Forgotten { .. }));
        assert!(!reader.home().exists());
        assert_eq!(fs::read(planted.join(KEY)).unwrap(), b"planted");
        assert!(matches!(
            save(&store, KEY, b"new"),
            StoreResult::Saved { .. }
        ));
    }

    #[test]
    fn a_link_under_the_name_of_the_half_written_file_is_not_written_through() {
        let reader = Reader::new("temporary-link");
        let store = reader.store();
        let _ignored = save(&store, KEY, b"one");
        let planted = reader.0.join("card/planted");
        fs::write(&planted, b"planted").unwrap();
        symlink(&planted, reader.folder().join(".cookies.writing")).unwrap();
        assert!(matches!(
            save(&store, KEY, b"two"),
            StoreResult::Saved { .. }
        ));
        assert_eq!(fs::read(&planted).unwrap(), b"planted");
        assert_eq!(load(&store, KEY), found(Some(b"two")));
    }

    #[test]
    fn a_folder_that_cannot_be_made_fails_the_save_and_leaves_the_card_alone() {
        let reader = Reader::new("no-folder");
        fs::write(reader.0.join("own/cobalt"), b"a file where the folder goes").unwrap();
        let store = reader.store();
        assert_eq!(save(&store, KEY, b"jar"), refused());
        assert!(!reader.state().exists());
        // Everything else the application saves goes on as before.
        assert!(matches!(
            save(&store, "history", b"h"),
            StoreResult::Saved { .. }
        ));
        assert_eq!(Reader::names(&reader.state()), ["history"]);
    }

    #[test]
    fn with_no_place_at_all_the_key_is_refused_and_a_file_on_the_card_is_not_read() {
        let reader = Reader::new("no-place");
        fs::create_dir_all(reader.state()).unwrap();
        fs::write(reader.state().join(KEY), b"planted").unwrap();
        for place in [None, Some(reader.place())] {
            let store = Store::new(reader.state()).with_private(KEY, place.clone());
            assert_eq!(load(&store, KEY), found(None));
            assert_eq!(store.handle(&StoreRequest::List), StoreResult::Keys(vec![]));
            if place.is_none() {
                assert_eq!(save(&store, KEY, b"jar"), refused());
                assert_eq!(forget(&store), refused());
            }
        }
    }

    #[test]
    fn a_value_over_the_limit_is_refused_and_the_one_before_it_stays() {
        let reader = Reader::new("limit");
        let store = reader.store();
        let full = vec![b'x'; MAX_STORE_VALUE];
        assert!(matches!(
            save(&store, KEY, &full),
            StoreResult::Saved { .. }
        ));
        assert_eq!(
            save(&store, KEY, &vec![b'y'; MAX_STORE_VALUE + 1]),
            StoreResult::Denied(StoreError::TooFull)
        );
        assert_eq!(load(&store, KEY), found(Some(&full)));
        fs::write(
            reader.folder().join(KEY),
            vec![VERSION; MAX_STORE_VALUE + SEALING + 1],
        )
        .unwrap();
        assert_eq!(load(&store, KEY), found(None));
        assert!(!reader.home().exists());
    }

    #[test]
    fn the_private_key_takes_no_room_from_the_others_and_needs_none() {
        let reader = Reader::new("room");
        let store = reader.store();
        for index in 0..MAX_STORE_KEYS {
            let _ignored = save(&store, &format!("k{index}"), b"");
        }
        assert_eq!(
            save(&store, "one-more", b""),
            StoreResult::Denied(StoreError::TooFull)
        );
        assert!(matches!(
            save(&store, KEY, b"jar"),
            StoreResult::Saved { .. }
        ));
    }

    #[test]
    fn a_save_that_fails_leaves_what_was_there_and_no_half_written_file() {
        let reader = Reader::new("fault");
        let store = reader.store();
        let _ignored = save(&store, KEY, b"one");
        let asked = StoreRequest::Save {
            key: KEY.into(),
            value: b"two".to_vec(),
        };
        assert_eq!(
            store.handle_with_write_fault(&asked, Some(WriteFault::NoRoom)),
            StoreResult::Denied(StoreError::NoRoom)
        );
        assert_eq!(load(&store, KEY), found(Some(b"one")));
        assert_eq!(Reader::names(&reader.folder()), [KEY]);
    }

    #[test]
    fn forgetting_leaves_no_file_no_half_written_file_no_folder_and_no_mark() {
        let reader = Reader::new("forget");
        let store = reader.store();
        let _ignored = save(&store, KEY, b"jar");
        let _ignored = save(&store, "history", b"h");
        fs::write(reader.folder().join(".cookies.writing"), b"half a jar").unwrap();
        fs::write(reader.state().join(KEY), b"copied here by somebody").unwrap();
        assert!(matches!(forget(&store), StoreResult::Forgotten { .. }));
        assert!(!reader.home().exists());
        assert_eq!(Reader::names(&reader.state()), ["history"]);
        assert_eq!(load(&store, KEY), found(None));
        // Forgetting what is not there is no failure, as with any key.
        assert!(matches!(forget(&store), StoreResult::Forgotten { .. }));
        assert!(matches!(
            save(&store, KEY, b"new"),
            StoreResult::Saved { .. }
        ));
        assert_eq!(load(&store, KEY), found(Some(b"new")));
    }

    #[test]
    fn a_half_written_file_with_nothing_beside_it_is_forgotten_too() {
        let reader = Reader::new("half");
        let store = reader.store();
        let _ignored = save(&store, KEY, b"jar");
        fs::remove_file(reader.folder().join(KEY)).unwrap();
        fs::write(reader.folder().join(".cookies.writing"), b"half a jar").unwrap();
        assert_eq!(load(&store, KEY), found(None));
        assert!(matches!(forget(&store), StoreResult::Forgotten { .. }));
        assert!(!reader.home().exists());
    }

    #[test]
    fn a_place_is_kept_only_while_its_app_is_installed_and_its_mark_stands() {
        for (installed, marked, kept) in [
            (true, true, true),
            (true, false, false),
            (false, true, false),
            (false, false, false),
        ] {
            let reader = Reader::new(&format!("settle-{installed}-{marked}"));
            let store = reader.store();
            let _ignored = save(&store, KEY, b"jar");
            let _ignored = save(&store, "history", b"h");
            if !marked {
                fs::remove_file(reader.mark()).unwrap();
            }
            reader.place().settle(installed).unwrap();
            assert_eq!(reader.home().exists(), kept, "{installed} {marked}");
            assert_eq!(reader.mark().exists(), kept);
            assert!(reader.state().join("history").exists());
        }
        // A reader where nothing was ever kept is left as it is.
        let reader = Reader::new("settle-nothing");
        reader.place().settle(true).unwrap();
        assert_eq!(Reader::names(&reader.0.join("own")), Vec::<String>::new());
        assert_eq!(Reader::names(&reader.0.join("card")), Vec::<String>::new());
    }

    fn contains(all: &[u8], needle: &[u8]) -> bool {
        all.windows(needle.len()).any(|part| part == needle)
    }

    #[test]
    fn the_value_is_on_neither_partition_in_the_clear() {
        let reader = Reader::new("clear-text");
        let store = reader.store();
        let value = b"needle=in-a-haystack; ".repeat(40);
        let _ignored = save(&store, KEY, &value);
        for below in ["card", "own"] {
            assert!(!contains(&reader.all_bytes(below), b"needle"), "{below}");
        }
        // Each half is where it belongs, and only there.
        let key = fs::read(reader.mark()).unwrap();
        assert_eq!(key.len(), KEY_LEN);
        assert!(!contains(&reader.all_bytes("own"), &key));
        let sealed = fs::read(reader.folder().join(KEY)).unwrap();
        assert_eq!(sealed.len(), value.len() + SEALING);
        assert_eq!(sealed[0], VERSION);
        assert!(!contains(&reader.all_bytes("card"), &sealed[1..17]));
        assert_eq!(load(&store, KEY), found(Some(&value)));
    }

    #[test]
    fn one_key_serves_every_save_and_no_two_saves_look_alike() {
        let reader = Reader::new("nonce");
        let store = reader.store();
        let mut seen = std::collections::BTreeSet::new();
        let _ignored = save(&store, KEY, b"jar");
        let key = fs::read(reader.mark()).unwrap();
        for _ in 0..20 {
            let _ignored = save(&store, KEY, b"jar");
            let sealed = fs::read(reader.folder().join(KEY)).unwrap();
            assert!(seen.insert(sealed[1..=NONCE_LEN].to_vec()), "a nonce twice");
        }
        assert_eq!(fs::read(reader.mark()).unwrap(), key);
        assert_eq!(mode(&reader.mark()), 0o600);
        // Another reader, or this one after a clearing, has another key.
        let _ignored = forget(&store);
        let _ignored = save(&store, KEY, b"jar");
        assert_ne!(fs::read(reader.mark()).unwrap(), key);
    }

    #[test]
    fn a_mark_that_cannot_open_the_value_means_that_nothing_is_kept() {
        type Damage = fn(&Reader);
        let damages: [(&str, Damage); 8] = [
            ("mark-missing", |reader| {
                fs::remove_file(reader.mark()).unwrap();
            }),
            ("mark-empty", |reader| {
                fs::write(reader.mark(), b"").unwrap();
            }),
            ("mark-short", |reader| {
                fs::write(reader.mark(), [7; 31]).unwrap();
            }),
            ("mark-long", |reader| {
                fs::write(reader.mark(), [7; 33]).unwrap();
            }),
            ("mark-other", |reader| {
                fs::write(reader.mark(), [7; 32]).unwrap();
            }),
            ("mark-linked", |reader| {
                let elsewhere = reader.0.join("card/elsewhere");
                fs::rename(reader.mark(), &elsewhere).unwrap();
                symlink(elsewhere, reader.mark()).unwrap();
            }),
            ("value-short", |reader| {
                fs::write(reader.folder().join(KEY), [VERSION; SEALING - 1]).unwrap();
            }),
            ("value-changed", |reader| {
                let kept = reader.folder().join(KEY);
                let mut sealed = fs::read(&kept).unwrap();
                *sealed.last_mut().unwrap() ^= 1;
                fs::write(kept, sealed).unwrap();
            }),
        ];
        for (name, damage) in damages {
            let reader = Reader::new(name);
            let store = reader.store();
            let _ignored = save(&store, KEY, b"jar");
            let _ignored = save(&store, "history", b"h");
            damage(&reader);
            assert_eq!(load(&store, KEY), found(None), "{name}");
            assert!(!reader.home().exists(), "{name}: not cleared");
            assert_eq!(Reader::names(&reader.state()), ["history"], "{name}");
            // And signing in again works as it does the first time.
            assert!(matches!(
                save(&store, KEY, b"new"),
                StoreResult::Saved { .. }
            ));
            assert_eq!(load(&store, KEY), found(Some(b"new")), "{name}");
        }
    }

    #[test]
    fn every_byte_in_front_of_the_value_is_checked_too() {
        for at in [0, 1, NONCE_LEN] {
            let reader = Reader::new(&format!("front-{at}"));
            let store = reader.store();
            let _ignored = save(&store, KEY, b"jar");
            let kept = reader.folder().join(KEY);
            let mut sealed = fs::read(&kept).unwrap();
            sealed[at] ^= 1;
            fs::write(&kept, sealed).unwrap();
            assert_eq!(load(&store, KEY), found(None), "byte {at}");
        }
    }

    #[test]
    fn a_value_copied_to_another_place_or_name_does_not_open_there() {
        let reader = Reader::new("bound");
        let place = reader.place();
        place.save(KEY, b"jar").unwrap();
        fs::copy(reader.folder().join(KEY), reader.folder().join("other")).unwrap();
        let other = PrivatePlace::new(reader.home(), "browser-development", &reader.state());
        other.save(KEY, b"trial").unwrap();
        // Even with the key of the first place, as if both had one.
        fs::copy(
            reader.mark(),
            reader.state().join(".private-browser-development"),
        )
        .unwrap();
        fs::copy(
            reader.folder().join(KEY),
            reader.home().join("browser-development").join(KEY),
        )
        .unwrap();
        assert_eq!(other.load(KEY).unwrap(), None);
        assert_eq!(place.load(KEY).unwrap().as_deref(), Some(&b"jar"[..]));
        assert_eq!(place.load("other").unwrap(), None);
    }

    #[test]
    fn a_card_that_takes_no_key_fails_the_save_and_nothing_is_written() {
        let reader = Reader::new("no-key");
        fs::write(reader.0.join("card/state"), b"a file where the folder goes").unwrap();
        assert_eq!(save(&reader.store(), KEY, b"jar"), refused());
        assert_eq!(Reader::names(&reader.folder()), Vec::<String>::new());
    }

    #[test]
    fn a_mark_is_known_by_where_it_lies_and_by_its_name() {
        for (path, is) in [
            ("state/browser/.private-browser", true),
            ("state/browser/.private-browser-development", true),
            ("state/browser/history", false),
            ("state/browser/private-browser", false),
            ("state/.private-browser", false),
            ("state/browser/deeper/.private-browser", false),
            ("data/browser/.private-browser", false),
            ("state/browser", false),
            ("../state/browser/.private-browser", false),
        ] {
            assert_eq!(is_mark(Path::new(path)), is, "{path}");
        }
    }

    #[test]
    fn removing_the_marks_leaves_everything_else_and_nothing_can_be_read_again() {
        let reader = Reader::new("marks");
        let store = reader.store();
        let _ignored = save(&store, KEY, b"jar");
        let _ignored = save(&store, "history", b"h");
        fs::create_dir_all(reader.0.join("card/state/brief")).unwrap();
        fs::write(reader.0.join("card/state/brief/seen"), b"s").unwrap();
        fs::write(reader.0.join("card/state/a-file"), b"f").unwrap();
        let elsewhere = reader.0.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join(".private-browser"), b"not ours").unwrap();
        symlink(&elsewhere, reader.0.join("card/state/linked")).unwrap();
        remove_every_mark(&reader.0.join("card")).unwrap();
        assert_eq!(Reader::names(&reader.state()), ["history"]);
        assert_eq!(
            Reader::names(&reader.0.join("card/state")),
            ["a-file", "brief", "browser", "linked"]
        );
        assert!(elsewhere.join(".private-browser").exists());
        assert_eq!(load(&store, KEY), found(None));
        // An installation with no state at all has no marks to remove.
        remove_every_mark(&reader.0.join("nowhere")).unwrap();
    }

    #[test]
    fn clearing_one_place_leaves_the_others() {
        let reader = Reader::new("others");
        let _ignored = save(&reader.store(), KEY, b"jar");
        fs::create_dir(reader.home().join("another")).unwrap();
        reader.place().clear().unwrap();
        assert_eq!(Reader::names(&reader.home()), ["another"]);
    }

    /// The store of an application that keeps a value for each of many sites.
    fn of_many(reader: &Reader) -> Store {
        reader.store().with_private_prefix("site.")
    }
    fn value_of(store: &Store, key: &str) -> Option<Vec<u8>> {
        match store.handle(&StoreRequest::Load { key: key.into() }) {
            StoreResult::Loaded { value, .. } => value,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn what_many_sites_left_is_sealed_off_the_card_and_not_listed() {
        let reader = Reader::new("many");
        let store = of_many(&reader);
        save(&store, KEY, b"jar");
        save(&store, "site.a", b"a-secret-word");
        save(&store, "plain", b"on the card");
        assert_eq!(value_of(&store, "site.a").unwrap(), b"a-secret-word");
        for below in ["card", "own"] {
            let all = reader.all_bytes(below);
            assert!(!all.windows(13).any(|w| w == b"a-secret-word"), "{below}");
        }
        assert_eq!(
            store.handle(&StoreRequest::List),
            StoreResult::Keys(vec![KEY.into(), "plain".into()])
        );
        // One goes alone, and all of them with the place.
        save(&store, "site.b", b"b");
        let _ = store.handle(&StoreRequest::Forget {
            key: "site.a".into(),
        });
        assert_eq!(value_of(&store, "site.a"), None);
        assert_eq!(value_of(&store, "site.b").unwrap(), b"b");
        let _ = store.handle(&StoreRequest::Forget { key: KEY.into() });
        assert_eq!(value_of(&store, "site.b"), None);
        assert!(!reader.folder().exists());
    }

    #[test]
    fn a_damaged_value_of_one_site_does_not_take_the_others_with_it() {
        let reader = Reader::new("damaged-one");
        let store = of_many(&reader);
        save(&store, KEY, b"jar");
        save(&store, "site.a", b"a");
        save(&store, "site.b", b"b");
        fs::write(reader.folder().join("site.a"), b"not what was sealed").unwrap();
        assert_eq!(value_of(&store, "site.a"), None);
        assert!(!reader.folder().join("site.a").exists());
        assert_eq!(value_of(&store, "site.b").unwrap(), b"b");
        assert_eq!(value_of(&store, KEY).unwrap(), b"jar");
        // Neither does one that was sealed for another site open.
        let of_b = fs::read(reader.folder().join("site.b")).unwrap();
        fs::write(reader.folder().join("site.c"), of_b).unwrap();
        assert_eq!(value_of(&store, "site.c"), None);
    }

    #[test]
    fn the_sites_written_longest_ago_make_room_for_a_new_one() {
        let reader = Reader::new("room");
        let place = reader.place();
        place.save(KEY, &[0; 500]).unwrap();
        let day = std::time::Duration::from_secs(24 * 60 * 60);
        for (n, name) in ["site.a", "site.b", "site.c", "site.d"].iter().enumerate() {
            place.save(name, &[0; 100]).unwrap();
            let written = std::time::SystemTime::now() - day * (9 - u32::try_from(n).unwrap());
            let file = fs::File::options()
                .write(true)
                .open(reader.folder().join(name))
                .unwrap();
            file.set_modified(written).unwrap();
        }
        let left = |count, room| {
            place.make_room("site.", "site.b", count, room).unwrap();
            Reader::names(&reader.folder())
        };
        assert_eq!(left(4, 4000).len(), 5);
        // The new one stays although it is among the oldest.
        assert_eq!(left(3, 4000), [KEY, "site.b", "site.c", "site.d"]);
        assert_eq!(left(3, 300), [KEY, "site.b", "site.d"]);
        assert_eq!(left(3, 0), [KEY, "site.b"]);
    }

    #[test]
    fn without_a_place_what_a_site_left_is_refused_and_never_put_on_the_card() {
        let reader = Reader::new("many-nowhere");
        let store = Store::new(reader.state())
            .with_private(KEY, None)
            .with_private_prefix("site.");
        assert_eq!(
            save(&store, "site.a", b"a"),
            StoreResult::Denied(StoreError::Unwritable)
        );
        assert_eq!(value_of(&store, "site.a"), None);
        assert!(Reader::names(&reader.state()).is_empty());
    }
}
