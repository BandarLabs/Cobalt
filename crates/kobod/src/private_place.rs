//! The one application that keeps something off the card, and where.
//!
//! What keeps a reader signed in to sites is on the partition Cobalt already
//! keeps other keys on. It is not exported over USB, it outlives a restart
//! and a firmware update, and no backup reads it. It is sealed, and the key is
//! on the card: see [`kobo_policy::private`] for why.

use std::io;
use std::path::Path;

use kobo_policy::offers::SITE_PREFIX;
use kobo_policy::private::PrivatePlace;
use kobo_policy::store::Store;

/// Where private places are, one folder for each application that has one.
const HOME: &str = "/usr/local/cobalt/private";

/// The key Browse keeps its cookies under. Any other application that uses
/// this name has an ordinary value in its own folder on the card.
pub const KEY: &str = "cookies";

// What sites keep for their own scripts lies beside it, one value for each site
// under a name that begins with `SITE_PREFIX`. It can be as good as a cookie.

/// The place of the Browse that came with Cobalt or from the Store.
const SHIPPED: &str = kobo_protocol::WEB_BROWSER;

/// The place of a Browse started from anywhere else. A trial has to be able
/// to keep something, and must never be what reads the owner's sign-ins.
const TRIAL: &str = "browser-development";

/// The place called `name`. Its key lies among the state of Browse, whichever
/// Browse it is for, so removing the application takes both keys.
fn place(root: &Path, home: &Path, name: &str) -> PrivatePlace {
    let state = root.join("state").join(kobo_protocol::WEB_BROWSER);
    PrivatePlace::new(home, name, &state)
}

fn settled(root: &Path, home: &Path, name: &str) -> io::Result<PrivatePlace> {
    let place = place(root, home, name);
    // Whether Browse is installed says nothing about a trial of it.
    let installed =
        name == TRIAL || !crate::app_store::is_removed(root, kobo_protocol::WEB_BROWSER);
    place.settle(installed)?;
    Ok(place)
}

fn settle_in(root: &Path, home: &Path) -> io::Result<()> {
    // Both, and not only as far as the first that fails.
    let shipped = settled(root, home, SHIPPED);
    let trial = settled(root, home, TRIAL);
    shipped.and(trial).map(|_| ())
}

/// Clears what a removed Browse, or a removed Cobalt, left behind.
///
/// Asked for when a session starts and when an application was removed. A
/// computer that removes either takes the key and cannot reach the place
/// itself, so this is where that removal is finished.
///
/// # Errors
///
/// When something could not be removed. It is tried again at the next start,
/// and until then nothing is given to Browse from there.
pub fn settle(root: &Path) -> io::Result<()> {
    settle_in(root, Path::new(HOME))
}

/// The store of the application called `name`, started from `path`.
///
/// `root` is the installation. A place that could not be settled is not
/// used: what is in it was meant to be gone.
#[cfg_attr(not(feature = "device-write"), allow(dead_code))]
pub fn store(root: &Path, name: &str, path: &Path) -> Store {
    store_in(root, Path::new(HOME), name, path)
}

#[cfg_attr(not(feature = "device-write"), allow(dead_code))]
fn store_in(root: &Path, home: &Path, name: &str, path: &Path) -> Store {
    let store = Store::new(root.join("state").join(name));
    if name != kobo_protocol::WEB_BROWSER {
        return store;
    }
    let which = if crate::app_store::is_shipped(root, name, path) {
        SHIPPED
    } else {
        TRIAL
    };
    store
        .with_private(KEY, settled(root, home, which).ok())
        .with_private_prefix(SITE_PREFIX)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use kobo_protocol::{StoreRequest, StoreResult};
    use std::fs;
    use std::path::PathBuf;

    struct Reader {
        base: PathBuf,
    }

    impl Reader {
        fn new(name: &str) -> Self {
            let base = std::env::temp_dir().join(format!(
                "cobalt-private-{}-{name}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ignored = fs::remove_dir_all(&base);
            fs::create_dir_all(base.join("card/apps")).expect("card");
            fs::create_dir_all(base.join("inside")).expect("own partition");
            Self { base }
        }
        fn card(&self) -> PathBuf {
            self.base.join("card")
        }
        fn home(&self) -> PathBuf {
            self.base.join("inside/private")
        }
        fn store(&self, name: &str) -> Store {
            let shipped = self.card().join(format!("bin/kobo-{name}"));
            store_in(&self.card(), &self.home(), name, &shipped)
        }
        /// Browse as somebody working on it starts it.
        fn trial(&self) -> Store {
            let path = self.base.join("tmp/kobo-browser");
            store_in(&self.card(), &self.home(), "browser", &path)
        }
        /// Every file on the partition `under` whose bytes hold `needle`.
        fn holding(&self, under: &str, needle: &[u8]) -> Vec<PathBuf> {
            fn look(folder: &Path, needle: &[u8], found: &mut Vec<PathBuf>) {
                for entry in fs::read_dir(folder).expect("folder").flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        look(&path, needle, found);
                    } else if fs::read(&path)
                        .expect("file")
                        .windows(needle.len())
                        .any(|part| part == needle)
                    {
                        found.push(path);
                    }
                }
            }
            let mut found = Vec::new();
            look(&self.base.join(under), needle, &mut found);
            found
        }
    }

    impl Drop for Reader {
        fn drop(&mut self) {
            let _ignored = fs::remove_dir_all(&self.base);
        }
    }

    fn save(store: &Store, value: &[u8]) -> StoreResult {
        store.handle(&StoreRequest::Save {
            key: KEY.into(),
            value: value.to_vec(),
        })
    }

    fn kept(store: &Store) -> Option<Vec<u8>> {
        match store.handle(&StoreRequest::Load { key: KEY.into() }) {
            StoreResult::Loaded { value, .. } => value,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn only_browse_reaches_the_private_folder_and_the_same_key_elsewhere_is_an_ordinary_one() {
        let reader = Reader::new("only");
        let browse = reader.store("browser");
        assert!(matches!(save(&browse, b"jar"), StoreResult::Saved { .. }));
        assert!(reader.home().join("browser/cookies").is_file());
        for name in ["brief", "browse", "browser-2", "launcher", "settings"] {
            let other = reader.store(name);
            assert_eq!(kept(&other), None, "{name} read what Browse keeps");
            assert!(matches!(save(&other, b"mine"), StoreResult::Saved { .. }));
            let own = reader.card().join("state").join(name).join(KEY);
            assert_eq!(fs::read(own).expect("own file"), b"mine");
            assert!(matches!(
                other.handle(&StoreRequest::Forget { key: KEY.into() }),
                StoreResult::Forgotten { .. }
            ));
        }
        for key in [
            "../browser/cookies",
            "../../../inside/private/browser/cookies",
            "/usr/local/cobalt/private/browser/cookies",
            ".private-browser",
            ".cookies.writing",
        ] {
            let asked = StoreRequest::Load { key: key.into() };
            for name in ["brief", "browser"] {
                assert!(
                    matches!(reader.store(name).handle(&asked), StoreResult::Denied(_)),
                    "{name} asked for {key}"
                );
            }
        }
        assert_eq!(kept(&browse).as_deref(), Some(&b"jar"[..]));
        let folders: Vec<_> = fs::read_dir(reader.home()).expect("home").collect();
        assert_eq!(folders.len(), 1, "another application made a folder there");
    }

    #[test]
    fn nothing_of_what_browse_keeps_privately_is_ever_on_the_card() {
        // Backups, exports and the desktop programs copy from the card and
        // from nowhere else, so what is not there is in none of them.
        let reader = Reader::new("card");
        let browse = reader.store("browser");
        assert!(matches!(
            save(&browse, b"needle-1"),
            StoreResult::Saved { .. }
        ));
        assert!(matches!(
            save(&browse, b"needle-2"),
            StoreResult::Saved { .. }
        ));
        assert_eq!(reader.holding("card", b"needle"), Vec::<PathBuf>::new());
        // Nor is it in the clear on the partition it is kept on.
        assert_eq!(reader.holding("inside", b"needle"), Vec::<PathBuf>::new());
        let state = reader.card().join("state/browser");
        let names: Vec<_> = fs::read_dir(state)
            .expect("state")
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(names, [".private-browser"], "the key and nothing else");
    }

    #[test]
    fn what_browse_keeps_is_there_again_after_a_restart() {
        let reader = Reader::new("restart");
        save(&reader.store("browser"), b"jar");
        settle_in(&reader.card(), &reader.home()).expect("next start");
        assert_eq!(kept(&reader.store("browser")).as_deref(), Some(&b"jar"[..]));
    }

    #[test]
    fn a_browse_marked_as_removed_loses_the_place_while_its_other_state_stays() {
        let reader = Reader::new("removed");
        let browse = reader.store("browser");
        save(&browse, b"jar");
        let _ignored = browse.handle(&StoreRequest::Save {
            key: "history".into(),
            value: b"pages".to_vec(),
        });
        fs::write(reader.card().join("apps/browser.uninstalled"), "").expect("removed");
        settle_in(&reader.card(), &reader.home()).expect("settle");
        assert!(!reader.home().exists());
        assert!(!reader
            .card()
            .join("state/browser/.private-browser")
            .exists());
        assert!(reader.card().join("state/browser/history").is_file());
    }

    #[test]
    fn a_cobalt_removed_over_usb_and_installed_again_starts_signed_out() {
        let reader = Reader::new("undo");
        save(&reader.store("browser"), b"jar");
        // What `kobo setup --undo` does: the key first, then the owner's
        // folders. Even with those put back, nothing opens again.
        kobo_policy::private::remove_every_mark(&reader.card()).expect("marks");
        let recovered = reader.base.join("cobalt.recovery.0");
        fs::rename(reader.card().join("state"), &recovered).expect("undo");
        fs::rename(&recovered, reader.card().join("state")).expect("put back");
        assert_eq!(kept(&reader.store("browser")), None);
        assert!(!reader.home().exists());
    }

    #[test]
    fn a_browse_started_for_a_trial_never_meets_the_real_sign_ins() {
        let reader = Reader::new("trial");
        let real = reader.store("browser");
        save(&real, b"real");
        let trial = reader.trial();
        assert_eq!(kept(&trial), None);
        save(&trial, b"trial");
        assert_eq!(kept(&reader.trial()).as_deref(), Some(&b"trial"[..]));
        assert_eq!(
            kept(&reader.store("browser")).as_deref(),
            Some(&b"real"[..])
        );
        // It cannot throw them away either.
        let _ignored = trial.handle(&StoreRequest::Forget { key: KEY.into() });
        assert_eq!(kept(&trial), None);
        assert_eq!(kept(&real).as_deref(), Some(&b"real"[..]));

        // Removing Browse ends both.
        save(&trial, b"trial");
        kobo_policy::private::remove_marks(&reader.card().join("state/browser")).expect("marks");
        settle_in(&reader.card(), &reader.home()).expect("settle");
        assert!(!reader.home().exists());
    }

    #[test]
    fn only_a_program_in_its_own_place_counts_as_the_shipped_one() {
        let root = Path::new("/card");
        for (path, shipped) in [
            ("/card/bin/kobo-browser", true),
            ("/card/apps/browser/bin/kobo-browser", true),
            ("/card/apps/browser-2/bin/kobo-browser", false),
            ("/card/apps/brief/bin/kobo-browser", false),
            ("/card/bin/deeper/kobo-browser", false),
            ("/card/kobo-browser", false),
            ("/tmp/kobo-browser", false),
            ("/tmp/card/bin/kobo-browser", false),
        ] {
            assert_eq!(
                crate::app_store::is_shipped(root, "browser", Path::new(path)),
                shipped,
                "{path}"
            );
        }
    }

    #[test]
    fn a_place_that_cannot_be_cleared_is_given_to_nobody() {
        use std::os::unix::fs::PermissionsExt as _;
        let reader = Reader::new("stuck");
        save(&reader.store("browser"), b"jar");
        fs::remove_file(reader.card().join("state/browser/.private-browser")).expect("mark");
        let folder = reader.home().join("browser");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o500)).expect("mode");
        let stuck = fs::write(folder.join("probe"), "").is_err();
        let browse = reader.store("browser");
        // The superuser is not stopped by a mode, and then there is nothing
        // to see here.
        if stuck {
            assert_eq!(kept(&browse), None);
            assert!(matches!(save(&browse, b"new"), StoreResult::Denied(_)));
            assert_eq!(reader.holding("card", b"new"), Vec::<PathBuf>::new());
            fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).expect("mode");
        }
    }
}
