//! NickelMenu's start window, and why a session waits for it to close.
//!
//! NickelMenu protects the reader from a menu that crashes it: as Nickel loads
//! the plugin, NickelMenu renames its own library to `libnm.so.failsafe`, and it
//! puts the name back only once Nickel has been up for a while. If Nickel stops
//! inside that window, the rename back never happens and the next boot comes up
//! with no NickelMenu at all, which for most owners means no way into Cobalt.
//!
//! Stopping Nickel is the first thing a session does. A person cannot open the
//! menu that early, but a computer can: a script over SSH, the Mac app, or an
//! owner's own automation can start Cobalt seconds after a restart. That is how
//! a reader lost its menu on 2 December 2026, and the only cure was a rename
//! over SSH that most owners cannot do. So the session waits for the name to
//! come back first, which costs nothing on every start that is not in the
//! window and a few seconds on the rare one that is.
//!
//! The same window opens again at the other end of a session, when Cobalt
//! starts Nickel back up, and some of the ways a session ends reboot the
//! reader seconds later. On 5 December 2026 a reader came back from one of
//! those with its menu switched off. [`Witness`] closes that end: it records
//! NickelMenu's library while the menu is known to work, and puts that exact
//! file's name back before a reboot Cobalt asks for, which is the rename
//! NickelMenu would have made itself a few seconds later.

use std::fs;
use std::path::Path;
use std::time::Duration;

/// Where the firmware loads Qt plugins from, NickelMenu among them.
pub const PLUGIN_DIRECTORY: &str = "/usr/local/Kobo/imageformats";

/// NickelMenu's library under the name Nickel loads.
pub const LIBRARY: &str = "libnm.so";

/// The same library while NickelMenu's start window is open, or after a start
/// that was interrupted.
pub const FAILSAFE: &str = "libnm.so.failsafe";

/// How long after Nickel starts the window can still be open.
///
/// NickelMenu itself waits about twenty seconds before it renames the library
/// back. A loaded reader with Nickel still building its home screen was seen
/// to take longer, so the bound is three times that. Past it the rename is not
/// coming: NickelMenu was already switched off by an earlier start, and
/// waiting longer would only delay a session that cannot make things worse.
pub const WINDOW: Duration = Duration::from_secs(60);

/// Linux reports process start times in these ticks, and has done on every
/// architecture a Kobo runs since long before any of them shipped.
const TICKS_PER_SECOND: u64 = 100;

/// What the plugin directory says about NickelMenu right now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuState {
    /// The library is under its own name, so Nickel loaded it or will.
    Loaded,
    /// Only the failsafe name exists: the window is open, or it closed on an
    /// interrupted start and NickelMenu is switched off until someone renames
    /// it back.
    Failsafe,
    /// Neither name exists. NickelMenu is not installed, which is usually a
    /// firmware update having removed it.
    Absent,
}

/// Reads [`MenuState`] from a plugin directory.
#[must_use]
pub fn state_in(directory: &Path) -> MenuState {
    if directory.join(LIBRARY).is_file() {
        MenuState::Loaded
    } else if directory.join(FAILSAFE).is_file() {
        MenuState::Failsafe
    } else {
        MenuState::Absent
    }
}

/// How long a session should still wait before stopping Nickel.
///
/// `None` when there is nothing to wait for: the library is under its own
/// name, NickelMenu is not installed, or Nickel has been up longer than
/// [`WINDOW`] and the rename is not coming.
#[must_use]
pub fn wait_before_stopping(state: MenuState, reader_age: Duration) -> Option<Duration> {
    match state {
        MenuState::Failsafe if reader_age < WINDOW => Some(WINDOW - reader_age),
        _ => None,
    }
}

/// How long the process `pid` has been running, read from `/proc`.
///
/// `None` when either file cannot be read or parsed, which a caller should
/// treat as "long enough": refusing to start a session over a missing `/proc`
/// entry would turn a safety wait into an outage.
#[must_use]
pub fn process_age(pid: i32) -> Option<Duration> {
    process_age_in(Path::new("/proc"), pid)
}

fn process_age_in(proc_root: &Path, pid: i32) -> Option<Duration> {
    let stat = fs::read_to_string(proc_root.join(pid.to_string()).join("stat")).ok()?;
    let uptime = fs::read_to_string(proc_root.join("uptime")).ok()?;
    age_from(&stat, &uptime)
}

/// The age of a process from its `stat` line and the system's `uptime`.
///
/// The command name in `stat` is in parentheses and may itself contain spaces
/// or parentheses, so fields are counted from the last `)`.
fn age_from(stat: &str, uptime: &str) -> Option<Duration> {
    let after_name = &stat[stat.rfind(')')? + 1..];
    // After the name, field 3 (state) is the first; start time is field 22.
    let start_ticks: u64 = after_name.split_whitespace().nth(19)?.parse().ok()?;
    let up_seconds: f64 = uptime.split_whitespace().next()?.parse().ok()?;
    if !up_seconds.is_finite() || up_seconds < 0.0 {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let started = start_ticks as f64 / TICKS_PER_SECOND as f64;
    let age = (up_seconds - started).max(0.0);
    Some(Duration::from_secs_f64(age))
}

/// NickelMenu's library as it was when a session began, while the menu was
/// known to be working.
///
/// Only Cobalt's own interruptions are undone with it, and nothing else on
/// the reader is touched. It is taken only from a clean state, the library
/// under its own name and no failsafe copy beside it, so a menu that was
/// already switched off, or never installed, is never switched on by Cobalt.
/// And it names one file: a rename keeps the file's identity, so the failsafe
/// copy is put back only when it is that same file, unchanged, and nothing
/// has since taken the library's name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Witness {
    identity: Identity,
}

/// What a file is, as far as a rename cannot change it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Identity {
    device: u64,
    inode: u64,
    length: u64,
    modified: Option<std::time::SystemTime>,
}

impl Identity {
    fn of(path: &Path) -> Option<Self> {
        let metadata = fs::symlink_metadata(path).ok()?;
        if !metadata.file_type().is_file() {
            return None;
        }
        #[cfg(unix)]
        let (device, inode) = {
            use std::os::unix::fs::MetadataExt as _;
            (metadata.dev(), metadata.ino())
        };
        #[cfg(not(unix))]
        let (device, inode) = (0, 0);
        Some(Self {
            device,
            inode,
            length: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }
}

/// What [`Witness::restore`] did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Restored {
    /// The library was already under its own name; nothing was changed.
    AlreadyLoaded,
    /// The witnessed file was under the failsafe name and has its own back.
    PutBack,
    /// Nothing was changed, because the failsafe copy is missing, is not the
    /// witnessed file, or the rename failed.
    LeftAlone,
}

impl Witness {
    /// Records the library in `directory`, or nothing when the menu is not in
    /// a clean, working state.
    #[must_use]
    pub fn take(directory: &Path) -> Option<Self> {
        if directory.join(FAILSAFE).exists() {
            return None;
        }
        Identity::of(&directory.join(LIBRARY)).map(|identity| Self { identity })
    }

    /// Whether the library is back under its own name, which is NickelMenu
    /// saying its start window has closed.
    #[must_use]
    pub fn closed(&self, directory: &Path) -> bool {
        directory.join(LIBRARY).exists()
    }

    /// Puts the witnessed library's name back, if NickelMenu's window is
    /// open on exactly that file.
    #[must_use]
    pub fn restore(&self, directory: &Path) -> Restored {
        let library = directory.join(LIBRARY);
        if library.exists() || fs::symlink_metadata(&library).is_ok() {
            return Restored::AlreadyLoaded;
        }
        let failsafe = directory.join(FAILSAFE);
        if Identity::of(&failsafe) != Some(self.identity) {
            return Restored::LeftAlone;
        }
        if put_back(&failsafe, &library).is_err() {
            return Restored::LeftAlone;
        }
        // The rename is only as durable as the directory entry, and the next
        // thing that happens is a reboot.
        if let Ok(handle) = fs::File::open(directory) {
            let _ = handle.sync_all();
        }
        Restored::PutBack
    }
}

/// Gives `failsafe` the name `library`, refusing if anything holds that name.
///
/// A rename replaces whatever is at the destination, so a library an
/// installer put there between the check and the rename would be lost under
/// the old one. A hard link fails when the name is taken, which makes the
/// check and the move one step, and only then is the failsafe name removed.
/// Both names are in one directory on one filesystem, so the link cannot fail
/// for crossing a device.
fn put_back(failsafe: &Path, library: &Path) -> std::io::Result<()> {
    fs::hard_link(failsafe, library)?;
    fs::remove_file(failsafe)
}

#[cfg(test)]
mod tests {
    use super::{
        age_from, state_in, wait_before_stopping, MenuState, Restored, Witness, FAILSAFE, LIBRARY,
        WINDOW,
    };
    use std::fs;
    use std::time::Duration;

    fn directory(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "kobo-hal-nickel-menu-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create plugin directory");
        path
    }

    #[test]
    fn the_library_under_its_own_name_is_loaded_even_beside_a_stale_failsafe_copy() {
        let plugins = directory("loaded");
        fs::write(plugins.join(LIBRARY), b"nm").expect("library");
        fs::write(plugins.join(FAILSAFE), b"nm").expect("failsafe");
        assert_eq!(state_in(&plugins), MenuState::Loaded);
        let _ = fs::remove_dir_all(plugins);
    }

    #[test]
    fn only_the_failsafe_name_means_the_window_is_open_or_the_menu_is_switched_off() {
        let plugins = directory("failsafe");
        fs::write(plugins.join(FAILSAFE), b"nm").expect("failsafe");
        assert_eq!(state_in(&plugins), MenuState::Failsafe);
        let _ = fs::remove_dir_all(plugins);
    }

    #[test]
    fn neither_name_means_nickel_menu_is_not_installed() {
        let plugins = directory("absent");
        assert_eq!(state_in(&plugins), MenuState::Absent);
        let _ = fs::remove_dir_all(plugins);
    }

    #[test]
    fn a_session_started_inside_the_window_waits_for_the_rest_of_it() {
        assert_eq!(
            wait_before_stopping(MenuState::Failsafe, Duration::from_secs(8)),
            Some(WINDOW - Duration::from_secs(8))
        );
    }

    #[test]
    fn a_session_never_waits_once_the_window_has_passed_or_when_there_is_no_window() {
        assert_eq!(wait_before_stopping(MenuState::Failsafe, WINDOW), None);
        assert_eq!(
            wait_before_stopping(MenuState::Loaded, Duration::ZERO),
            None
        );
        assert_eq!(
            wait_before_stopping(MenuState::Absent, Duration::ZERO),
            None
        );
    }

    #[test]
    fn the_age_comes_from_the_start_time_after_a_name_that_holds_spaces_and_parentheses() {
        // Field 22 is the twentieth after the name: 1200 ticks, twelve seconds.
        let stat = "4079 (nick el) (x)) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 1200 99";
        assert_eq!(
            age_from(stat, "52.00 100.00"),
            Some(Duration::from_secs(40))
        );
    }

    #[test]
    fn an_unreadable_stat_line_gives_no_age_rather_than_a_wrong_one() {
        assert_eq!(age_from("4079 nickel S", "10.0 1.0"), None);
        assert_eq!(age_from("4079 (nickel) S 1", "not a number"), None);
    }

    /// The window Cobalt's own restart of the reader opened is closed again
    /// before Cobalt reboots it: the same file goes back under its own name.
    #[test]
    fn a_witnessed_library_left_under_the_failsafe_name_is_put_back() {
        let plugins = directory("witness-put-back");
        fs::write(plugins.join(LIBRARY), b"nickel menu").expect("library");
        let witness = Witness::take(&plugins).expect("a working menu is witnessed");
        // What NickelMenu does as a restarted reader loads it.
        fs::rename(plugins.join(LIBRARY), plugins.join(FAILSAFE)).expect("arm");
        assert!(!witness.closed(&plugins));
        assert_eq!(witness.restore(&plugins), Restored::PutBack);
        assert_eq!(state_in(&plugins), MenuState::Loaded);
        assert!(!plugins.join(FAILSAFE).exists());
        assert!(witness.closed(&plugins));
        let _ = fs::remove_dir_all(plugins);
    }

    #[test]
    fn a_menu_already_back_under_its_own_name_is_not_touched() {
        let plugins = directory("witness-loaded");
        fs::write(plugins.join(LIBRARY), b"nickel menu").expect("library");
        let witness = Witness::take(&plugins).expect("witnessed");
        assert_eq!(witness.restore(&plugins), Restored::AlreadyLoaded);
        assert_eq!(
            fs::read(plugins.join(LIBRARY)).expect("read"),
            b"nickel menu"
        );
        let _ = fs::remove_dir_all(plugins);
    }

    /// A menu Cobalt did not see working is never switched on by Cobalt.
    #[test]
    fn nothing_is_witnessed_unless_the_menu_was_working_and_clean() {
        let switched_off = directory("witness-off");
        fs::write(switched_off.join(FAILSAFE), b"nickel menu").expect("failsafe");
        assert_eq!(Witness::take(&switched_off), None);
        let both = directory("witness-both");
        fs::write(both.join(LIBRARY), b"nickel menu").expect("library");
        fs::write(both.join(FAILSAFE), b"nickel menu").expect("failsafe");
        assert_eq!(Witness::take(&both), None);
        let absent = directory("witness-absent");
        assert_eq!(Witness::take(&absent), None);
        for plugins in [switched_off, both, absent] {
            let _ = fs::remove_dir_all(plugins);
        }
    }

    /// Only the witnessed file goes back: a different or changed file under
    /// the failsafe name is someone else's, and stays where it is.
    #[test]
    fn a_failsafe_copy_that_is_not_the_witnessed_file_is_left_alone() {
        let plugins = directory("witness-other");
        fs::write(plugins.join(LIBRARY), b"nickel menu").expect("library");
        let witness = Witness::take(&plugins).expect("witnessed");
        fs::remove_file(plugins.join(LIBRARY)).expect("remove");
        fs::write(plugins.join(FAILSAFE), b"another build").expect("other file");
        assert_eq!(witness.restore(&plugins), Restored::LeftAlone);
        assert_eq!(state_in(&plugins), MenuState::Failsafe);
        let _ = fs::remove_dir_all(plugins);
    }

    /// A library that appears under the name between the check and the move
    /// is never replaced: the move refuses and both files stay as they are.
    #[test]
    fn putting_back_never_replaces_a_library_that_took_the_name_meanwhile() {
        let plugins = directory("witness-race");
        fs::write(plugins.join(FAILSAFE), b"witnessed").expect("failsafe");
        fs::write(plugins.join(LIBRARY), b"installed meanwhile").expect("library");
        assert!(super::put_back(&plugins.join(FAILSAFE), &plugins.join(LIBRARY)).is_err());
        assert_eq!(
            fs::read(plugins.join(LIBRARY)).expect("read"),
            b"installed meanwhile"
        );
        assert_eq!(
            fs::read(plugins.join(FAILSAFE)).expect("read"),
            b"witnessed"
        );
        let _ = fs::remove_dir_all(plugins);
    }

    #[test]
    fn nothing_is_restored_once_the_failsafe_copy_is_gone() {
        let plugins = directory("witness-gone");
        fs::write(plugins.join(LIBRARY), b"nickel menu").expect("library");
        let witness = Witness::take(&plugins).expect("witnessed");
        fs::remove_file(plugins.join(LIBRARY)).expect("uninstalled");
        assert_eq!(witness.restore(&plugins), Restored::LeftAlone);
        assert_eq!(state_in(&plugins), MenuState::Absent);
        let _ = fs::remove_dir_all(plugins);
    }
}
