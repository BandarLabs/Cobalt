//! Filesystem acknowledgement boundary for app records and published shelf files.
//! A successful rename is visible; only a successful parent flush acknowledges
//! its durability. After a failed flush the new value may already be visible,
//! so callers retain pending state and can retry, never claim rollback.

use std::collections::HashMap;
use std::fs;
use std::io;
#[cfg(unix)]
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};

/// A write failure injected after request validation and before filesystem changes.
/// Reads and removal remain available for recovery.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteFault {
    NoRoom,
    Unwritable,
}

impl WriteFault {
    pub(crate) const fn error(self) -> kobo_protocol::StoreError {
        match self {
            Self::NoRoom => kobo_protocol::StoreError::NoRoom,
            Self::Unwritable => kobo_protocol::StoreError::Unwritable,
        }
    }
}

pub(crate) fn store_error(error: &io::Error) -> kobo_protocol::StoreError {
    if error.kind() == io::ErrorKind::StorageFull {
        kobo_protocol::StoreError::NoRoom
    } else {
        kobo_protocol::StoreError::Unwritable
    }
}

fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// The shared implementation lives in `kobo_protocol::durability` so the CLI's
/// own flush sites cannot drift into a quieter platform arm.
pub(crate) fn sync_directory(path: &Path) -> io::Result<()> {
    kobo_protocol::durability::sync_directory(path)
}

/// The directories whose names are known to be on the disk, and what each and
/// its parent looked like when that was made sure of.
///
/// One for each place an application keeps things, so it stays small.
static CONFIRMED: LazyLock<Mutex<HashMap<PathBuf, Confirmed>>> = LazyLock::new(Mutex::default);

/// What a directory's name being on the disk rests on.
///
/// Flushing the parent is what puts it there, and it stays there until
/// something is added to the parent or taken from it. Either changes the
/// parent's time, and a directory removed and made again is another
/// directory, so when neither differs from what was seen before the flush,
/// that flush still stands. Anything that does differ costs one more flush
/// and nothing else, which is why a doubt is always settled that way.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(
    not(unix),
    allow(dead_code, reason = "nothing is ever remembered without inode numbers")
)]
struct Confirmed {
    directory: (u64, u64),
    parent: (u64, u64),
    parent_changed: (i64, i64, i64, i64),
}

impl Confirmed {
    #[cfg(unix)]
    fn look(path: &Path) -> Option<Self> {
        use std::os::unix::fs::MetadataExt as _;
        let directory = fs::metadata(path).ok()?;
        let parent = fs::metadata(parent(path)).ok()?;
        Some(Self {
            directory: (directory.dev(), directory.ino()),
            parent: (parent.dev(), parent.ino()),
            parent_changed: (
                parent.mtime(),
                parent.mtime_nsec(),
                parent.ctime(),
                parent.ctime_nsec(),
            ),
        })
    }

    /// Nothing here says which directory a path names, so nothing is ever
    /// remembered and every save flushes the parent, as it always did.
    #[cfg(not(unix))]
    fn look(_: &Path) -> Option<Self> {
        None
    }
}

pub(crate) fn ensure_directory(path: &Path) -> io::Result<()> {
    ensure_directory_with(path, &mut sync_directory)
}

fn ensure_directory_with(
    path: &Path,
    sync: &mut impl FnMut(&Path) -> io::Result<()>,
) -> io::Result<()> {
    if path.is_dir() {
        // Also handles retry after this directory was created but its parent
        // flush failed. Ancestors are made durable before a child is created.
        return if path.parent().is_some() {
            confirm(path, sync)
        } else {
            Ok(())
        };
    }
    if path.as_os_str().is_empty() {
        return Ok(());
    }
    let parent = parent(path);
    if parent != path {
        ensure_directory_with(parent, sync)?;
    }
    #[allow(unused_mut)] // Windows has no mode bits to set.
    let mut builder = fs::DirBuilder::new();
    // Windows has no Unix mode bits; a directory under the user profile is
    // already restricted to the owning account by its ACL.
    #[cfg(unix)]
    builder.mode(0o700);
    match builder.create(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => {}
        Err(error) => return Err(error),
    }
    confirm(path, sync)
}

/// Makes sure the name of the directory at `path` is on the disk, by flushing
/// its parent unless that has been done since the directory was made.
///
/// Every save used to flush the parent, the file and the directory, and on a
/// reader each flush is a wait on the card with the session's loop inside it.
/// The first of the three only says again what the one before it said.
///
/// Nothing is remembered from a flush that failed, so the save after it
/// flushes again. The look is taken before the flush and not after it, so a
/// directory replaced between the two is seen to have changed next time.
fn confirm(path: &Path, sync: &mut impl FnMut(&Path) -> io::Result<()>) -> io::Result<()> {
    let confirmed = || CONFIRMED.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Confirmed::look(path);
    if now.is_some() && confirmed().get(path).copied() == now {
        return Ok(());
    }
    sync(parent(path))?;
    if let Some(now) = now {
        confirmed().insert(path.to_path_buf(), now);
    }
    Ok(())
}

pub(crate) fn publish(partial: &Path, destination: &Path) -> io::Result<()> {
    publish_with(partial, destination, &mut sync_directory)
}

fn publish_with(
    partial: &Path,
    destination: &Path,
    sync: &mut impl FnMut(&Path) -> io::Result<()>,
) -> io::Result<()> {
    // The shared helper asks for write access only on Windows, where
    // FlushFileBuffers refuses a read-only handle; on the device this is the
    // read-only open and fsync it always was.
    kobo_protocol::durability::sync_file(partial)?;
    fs::rename(partial, destination)?;
    sync(parent(destination))
}

pub(crate) fn remove(root: &Path, paths: &[&Path]) -> io::Result<()> {
    remove_with(root, paths, &mut sync_directory)
}

fn remove_with(
    root: &Path,
    paths: &[&Path],
    sync: &mut impl FnMut(&Path) -> io::Result<()>,
) -> io::Result<()> {
    for path in paths {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    match fs::metadata(root) {
        Ok(metadata) if metadata.is_dir() => sync(root),
        // An existing non-directory root is damaged/unwritable, not empty.
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            "app data root is not a directory",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "cobalt-durability-{}-{name}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            #[allow(unused_mut)] // only the Unix arm sets a mode
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt as _;
                builder.mode(0o700);
            }
            builder.create(&root).unwrap();
            Self(root)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn failed_sync(_: &Path) -> io::Result<()> {
        Err(io::Error::other("injected directory flush failure"))
    }

    #[test]
    fn a_visible_rename_is_not_acknowledged_when_its_directory_cannot_flush() {
        let root = Scratch::new("publish");
        let partial = root.0.join("partial");
        let final_path = root.0.join("note");
        fs::write(&final_path, "old").unwrap();
        fs::write(&partial, "new").unwrap();
        assert!(publish_with(&partial, &final_path, &mut failed_sync).is_err());
        assert_eq!(
            fs::read(&final_path).unwrap(),
            b"new",
            "no false promise of rollback"
        );
        fs::write(&partial, "new").unwrap();
        publish(&partial, &final_path).unwrap();
        assert_eq!(fs::read(&final_path).unwrap(), b"new");
    }

    #[test]
    fn failed_delete_flush_can_be_retried_even_when_the_name_is_already_absent() {
        let root = Scratch::new("remove");
        let file = root.0.join("note");
        fs::write(&file, "original").unwrap();
        assert!(remove_with(&root.0, &[&file], &mut failed_sync).is_err());
        assert!(!file.exists());
        let mut flushed = false;
        remove_with(&root.0, &[&file], &mut |path| {
            assert_eq!(path, root.0);
            flushed = true;
            sync_directory(path)
        })
        .unwrap();
        assert!(
            flushed,
            "idempotent retry must still flush the previous unlink"
        );
    }

    #[test]
    fn new_directory_ancestors_are_confirmed_before_a_child_is_created() {
        let root = Scratch::new("mkdir");
        let parent = root.0.join("state");
        let child = parent.join("app");
        let mut failed_once = false;
        assert!(ensure_directory_with(&child, &mut |path| {
            if path == root.0 && parent.is_dir() {
                failed_once = true;
                Err(io::Error::other("parent not durable"))
            } else {
                sync_directory(path)
            }
        })
        .is_err());
        assert!(failed_once && parent.is_dir());
        assert!(
            !child.exists(),
            "do not create a child under an unconfirmed parent"
        );
        ensure_directory(&child).unwrap();
        assert!(child.is_dir());
    }

    /// Every parent flushed while making sure of `path`.
    #[cfg(unix)]
    fn flushed(path: &Path) -> Vec<PathBuf> {
        let mut flushed = Vec::new();
        ensure_directory_with(path, &mut |path| {
            flushed.push(path.to_path_buf());
            sync_directory(path)
        })
        .unwrap();
        flushed
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_already_made_sure_of_is_not_flushed_into_its_parent_again() {
        let root = Scratch::new("confirmed");
        let app = root.0.join("app");
        assert_eq!(flushed(&app).last(), Some(&root.0), "made, so flushed");
        for note in ["one", "two"] {
            assert!(flushed(&app).is_empty());
            let partial = app.join(".writing");
            fs::write(&partial, note).unwrap();
            // The file and its own directory are flushed at every save.
            let mut during = Vec::new();
            publish_with(&partial, &app.join(note), &mut |path| {
                during.push(path.to_path_buf());
                sync_directory(path)
            })
            .unwrap();
            assert_eq!(during, [app.clone()]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_whose_parent_could_not_be_flushed_is_flushed_again_until_it_is() {
        let root = Scratch::new("unconfirmed");
        // One folder further in, so that nothing another test does beside
        // this one's scratch folder counts as a change here.
        let state = root.0.join("state");
        let app = state.join("app");
        ensure_directory(&state).unwrap();
        assert!(ensure_directory_with(&app, &mut failed_sync).is_err());
        assert!(app.is_dir());
        assert!(ensure_directory_with(&app, &mut failed_sync).is_err());
        assert_eq!(flushed(&app), [state]);
        assert!(flushed(&app).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_removed_and_made_again_by_anybody_is_flushed_again() {
        let root = Scratch::new("remade");
        let app = root.0.join("app");
        ensure_directory(&app).unwrap();
        assert!(flushed(&app).is_empty());
        // By somebody else, so nothing here was told. A moment later, because
        // some disks count time in ticks of a few milliseconds and hand a
        // removed directory's number to the next one made.
        std::thread::sleep(std::time::Duration::from_millis(50));
        fs::remove_dir_all(&app).unwrap();
        fs::create_dir(&app).unwrap();
        assert_eq!(flushed(&app), [root.0.clone()]);
        assert!(flushed(&app).is_empty());
        // And by the next save, which makes it itself.
        fs::remove_dir_all(&app).unwrap();
        assert_eq!(flushed(&app).last(), Some(&root.0));
        assert!(flushed(&app).is_empty());
    }

    #[test]
    fn bad_roots_and_failed_unlinks_do_not_report_success() {
        let root = Scratch::new("bad-root");
        let directory = root.0.join("directory");
        fs::create_dir(&directory).unwrap();
        assert!(remove(&root.0, &[&directory]).is_err());
        let file = root.0.join("not-a-directory");
        fs::write(&file, "keep").unwrap();
        assert!(ensure_directory(&file).is_err());
        assert!(remove(&file, &[&file.join("record")]).is_err());
        assert_eq!(fs::read(file).unwrap(), b"keep");
    }
}
