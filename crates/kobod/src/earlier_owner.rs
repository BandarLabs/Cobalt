//! Keeps the welcome away from somebody who already uses Cobalt.
//!
//! The launcher welcomes an owner for whom it has nothing saved: no apps
//! opened lately, no notes put away and no welcome answered. Those records
//! are young. A reader updated from a release that kept none of them has
//! none, and neither has one whose owner only ever opens Books, so an update
//! would welcome somebody to what they have used for months.
//!
//! The launcher cannot tell, because it is shown only its own folder. The
//! runtime can, and says so before the launcher starts by answering the
//! welcome for them.
use std::fs;
use std::path::Path;

use kobo_policy::store::Store;
use kobo_protocol::{StoreRequest, StoreResult};

const LAUNCHER: &str = "launcher";
/// Any one of these and the launcher shows its grid without being told to.
const SETTLED_BY: [&str; 3] = [WELCOMED, "recent", "whats-new-seen"];
/// Where the launcher keeps that the welcome was seen or skipped.
const WELCOMED: &str = "welcome";
/// What is written there, apart from the launcher's own `done`, so that a
/// reader says who answered.
const EARLIER: &[u8] = b"earlier";
/// Open during the welcome itself, or before anybody has chosen anything.
const NOT_YET_USE: [&str; 3] = [LAUNCHER, "settings", "store"];

/// Answers the welcome for an owner who used Cobalt before this start.
///
/// A reader that cannot keep the answer is asked again at the next start.
pub fn settle(root: &Path) {
    let launcher = root.join("state").join(LAUNCHER);
    let settled = SETTLED_BY.iter().any(|key| launcher.join(key).exists());
    if settled || !used_before(root) {
        return;
    }
    let answer = StoreRequest::Save {
        key: WELCOMED.to_owned(),
        value: EARLIER.to_vec(),
    };
    if !matches!(
        Store::new(launcher).handle(&answer),
        StoreResult::Saved { .. }
    ) {
        eprintln!("keep that this owner needs no welcome: the card refused it");
    }
}

/// Whether nobody has used Cobalt here yet, so the first start may ask for a
/// language. [`settle`] has to run first. An owner who updates has never saved
/// a language either, and keeps English until they pick another in Settings.
pub fn is_new_owner(root: &Path) -> bool {
    let launcher = root.join("state").join(LAUNCHER);
    !SETTLED_BY.iter().any(|key| launcher.join(key).exists())
}

/// Whether an older Cobalt is kept beside this one, or an app has saved
/// something. An installation over USB leaves no older Cobalt, and a first
/// one leaves neither.
fn used_before(root: &Path) -> bool {
    root.with_file_name("cobalt.prev").is_dir()
        || fs::read_dir(root.join("state")).is_ok_and(|kept| {
            kept.flatten().any(|entry| {
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    return false;
                };
                // The runtime has folders of its own in there, and writes to
                // them on the first day.
                let an_app = root.join("bin").join(format!("kobo-{name}")).is_file()
                    || root.join("apps").join(name).is_dir();
                an_app && !NOT_YET_USE.contains(&name) && has_saved(&entry.path())
            })
        })
}

/// Whether an app keeps anything in `folder`. A dotted name is a mark of the
/// runtime's or half a write.
fn has_saved(folder: &Path) -> bool {
    fs::read_dir(folder).is_ok_and(|kept| {
        kept.flatten()
            .any(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Reader(PathBuf);

    impl Reader {
        /// What an installation holds before anybody has opened it.
        fn new(name: &str) -> Self {
            let adds = std::env::temp_dir().join(format!(
                "cobalt-earlier-owner-{}-{name}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&adds);
            let reader = Self(adds);
            for program in ["launcher", "settings", "store", "books", "todo"] {
                reader.put(&format!("cobalt/bin/kobo-{program}"));
            }
            reader
        }

        fn put(&self, path: &str) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
            fs::write(path, b"kept").expect("file");
        }

        /// What the launcher finds under its welcome key once this has run.
        fn welcomed(&self) -> Option<Vec<u8>> {
            let root = self.0.join("cobalt");
            settle(&root);
            let asked = StoreRequest::Load {
                key: WELCOMED.to_owned(),
            };
            match Store::new(root.join("state/launcher")).handle(&asked) {
                StoreResult::Loaded { value, .. } => value,
                other => panic!("{other:?}"),
            }
        }
    }

    impl Drop for Reader {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_new_owner_is_left_to_the_welcome() {
        let reader = Reader::new("new");
        assert_eq!(reader.welcomed(), None);
        // What setup, the first start and a visit to Settings for Wi-Fi leave.
        for path in [
            "cobalt/state/auto-update",
            "cobalt/state/time-zone",
            "cobalt/state/power/rest",
            "cobalt/state/notices/list",
            "cobalt/state/settings/sleep-after",
            "cobalt/state/store/search",
            "cobalt/state/todo/.private-mark",
            "cobalt/apps/sudoku/manifest.json",
        ] {
            reader.put(path);
        }
        assert_eq!(reader.welcomed(), None);
    }

    #[test]
    fn an_update_never_brings_the_welcome() {
        let reader = Reader::new("updated");
        reader.put("cobalt.prev/VERSION");
        assert_eq!(reader.welcomed().as_deref(), Some(EARLIER));
    }

    #[test]
    fn only_a_new_owner_is_asked_for_a_language_at_the_first_start() {
        let new = Reader::new("new-language");
        settle(&new.0.join("cobalt"));
        assert!(is_new_owner(&new.0.join("cobalt")));
        let updated = Reader::new("updated-language");
        updated.put("cobalt.prev/VERSION");
        settle(&updated.0.join("cobalt"));
        assert!(!is_new_owner(&updated.0.join("cobalt")));
        for key in SETTLED_BY {
            let used = Reader::new(&format!("used-{key}"));
            used.put(&format!("cobalt/state/launcher/{key}"));
            assert!(!is_new_owner(&used.0.join("cobalt")), "{key}");
        }
    }

    #[test]
    fn an_owner_who_only_reads_books_is_not_new() {
        let reader = Reader::new("books");
        reader.put("cobalt/state/books/place-7");
        assert_eq!(reader.welcomed().as_deref(), Some(EARLIER));
    }

    #[test]
    fn an_owner_of_a_store_app_is_not_new() {
        let reader = Reader::new("store-app");
        reader.put("cobalt/apps/sudoku/manifest.json");
        reader.put("cobalt/state/sudoku/game");
        assert_eq!(reader.welcomed().as_deref(), Some(EARLIER));
    }

    #[test]
    fn what_the_launcher_already_keeps_is_left_alone() {
        for key in ["recent", "whats-new-seen"] {
            let reader = Reader::new(key);
            reader.put("cobalt.prev/VERSION");
            reader.put(&format!("cobalt/state/launcher/{key}"));
            assert_eq!(reader.welcomed(), None, "{key}");
        }
        let reader = Reader::new("skipped");
        reader.put("cobalt.prev/VERSION");
        reader.put("cobalt/state/launcher/welcome");
        assert_eq!(reader.welcomed().as_deref(), Some(&b"kept"[..]));
    }

    #[test]
    fn a_start_page_alone_does_not_stand_for_the_welcome() {
        let reader = Reader::new("start-page");
        reader.put("cobalt.prev/VERSION");
        reader.put("cobalt/state/launcher/start-page");
        assert_eq!(reader.welcomed().as_deref(), Some(EARLIER));
    }

    #[test]
    fn the_launcher_settles_by_the_keys_named_here() {
        let launcher = include_str!("../../../examples/launcher/src/main.rs");
        let notes = include_str!("../../../examples/launcher/src/whats_new.rs");
        assert!(launcher.contains(&format!("const RECENT: &str = \"{}\";", SETTLED_BY[1])));
        assert!(notes.contains(&format!("const SEEN: &str = \"{}\";", SETTLED_BY[2])));
        assert!(launcher.contains(&format!("const WELCOMED: &str = \"{WELCOMED}\";")));
    }
}
