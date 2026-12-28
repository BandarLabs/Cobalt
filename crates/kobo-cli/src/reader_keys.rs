//! Which reader is which, by the key it proves itself with.
//!
//! A saved reader was recognised by its serial, which it reads out of a file
//! and says when asked. That tells two honest readers apart, and it is all
//! the store ever checked. It proves nothing about a dishonest one: a serial
//! is printed on the box, and anything that answers SSH as root can say it.
//! SSH itself checked the reader's host key against the address it was
//! dialled at, which is a lease. A reader that moved to an address this
//! computer had never dialled was taken on whatever key answered there, and
//! a second Kobo that took over an old lease was refused for the wrong
//! reason, in ssh's own alarming words.
//!
//! So each saved reader's host key is kept here beside its serial, and every
//! connection to a saved reader is checked against that key whatever address
//! it answers at. The file is in the form ssh reads, under a name of its own
//! for each reader rather than an address, so ssh does the checking: the
//! session is refused before a byte of a book or a pairing is written, and
//! no second login is spent asking.
//!
//! The key is learnt when the owner saves the reader: `kobo setup`, `kobo
//! pair` and `kobo stream init` all hold it to the key of the login that
//! read its serial. A reader saved before this existed is held to the key it
//! shows the first time it is identified afterwards, which is the same trust
//! the address-keyed check gave it and never less.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// The file beside the saved readers that holds their keys.
const FILE: &str = "reader-keys";

/// The name a saved reader's key is filed under, before its serial.
const ALIAS: &str = "cobalt-reader-";

/// The name a key seen during an identifying login is filed under. Nothing
/// is ever checked against it: the file it goes in is made for one login and
/// read straight after.
const SEEN_ALIAS: &str = "cobalt-seen";

/// What ssh says, and the alias it names, when a key does not match.
const SSH_REFUSED: &str = "Host key verification failed";

/// Where the keys are kept for the companion's folder `config`.
#[must_use]
pub fn path_in(config: &Path) -> PathBuf {
    config.join(FILE)
}

/// The name a reader's key is filed under. Only letters and digits of the
/// serial are used, so nothing the reader says can become part of an ssh
/// option or a second field in the file.
#[must_use]
pub fn alias(serial: &str) -> String {
    let safe: String = serial.chars().filter(char::is_ascii_alphanumeric).collect();
    format!("{ALIAS}{safe}")
}

/// Every saved reader's key, by serial.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Keys {
    /// The alias and the key, as `type base64`, one per reader.
    entries: Vec<(String, String)>,
}

impl Keys {
    /// Reads the file's text. A line that is not an alias and a key is
    /// passed over, so a hand edit gone wrong costs that one reader.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut keys = Self::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut fields = line.split_whitespace();
            let (Some(alias), Some(kind), Some(body)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            if !alias.starts_with(ALIAS) {
                continue;
            }
            if let Some(key) = key_of(kind, body) {
                keys.entries.retain(|(known, _)| known != alias);
                keys.entries.push((alias.to_owned(), key));
            }
        }
        keys
    }

    /// The file's text, in the form ssh reads as a list of known hosts.
    #[must_use]
    pub fn render(&self) -> String {
        let mut text = String::new();
        for (alias, key) in &self.entries {
            text.push_str(alias);
            text.push(' ');
            text.push_str(key);
            text.push('\n');
        }
        text
    }

    /// The keys at `path`; a missing or unreadable file holds none.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .map(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    /// Writes the keys to `path`, beside it first and then moved into
    /// place, so a reader never sees half a file.
    ///
    /// # Errors
    /// When the folder or the file cannot be written.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("{} cannot be made: {error}", parent.display()))?;
        }
        let partial = path.with_extension("writing");
        std::fs::write(&partial, self.render())
            .and_then(|()| std::fs::rename(&partial, path))
            .map_err(|error| format!("{} cannot be written: {error}", path.display()))
    }

    /// The key kept for the reader with this serial.
    #[must_use]
    pub fn of(&self, serial: &str) -> Option<&str> {
        let alias = alias(serial);
        self.entries
            .iter()
            .find(|(known, _)| *known == alias)
            .map(|(_, key)| key.as_str())
    }

    /// Keeps `key` for the reader with this serial, in place of any other.
    pub fn set(&mut self, serial: &str, key: &str) {
        let alias = alias(serial);
        self.entries.retain(|(known, _)| *known != alias);
        self.entries.push((alias, key.to_owned()));
    }

    /// Forgets the key of the reader with this serial.
    pub fn remove(&mut self, serial: &str) {
        let alias = alias(serial);
        self.entries.retain(|(known, _)| *known != alias);
    }
}

/// `kind body` as a key, when both look like the parts of one.
fn key_of(kind: &str, body: &str) -> Option<String> {
    let kind_ok = !kind.is_empty()
        && kind
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'@' | b'.'));
    let body_ok = !body.is_empty()
        && body
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='));
    (kind_ok && body_ok).then(|| format!("{kind} {body}"))
}

/// What a reader's answer to an identifying login comes to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verdict {
    /// It showed the key kept for its serial.
    Proven,
    /// It is a saved reader with no key kept yet, and the key it showed is
    /// kept from now on.
    FirstSight,
    /// It is a saved reader with no key kept, and the login did not say
    /// which key it showed, so there is nothing to keep. It is taken as it
    /// was before keys were kept.
    Unpinned,
    /// It said the serial of a saved reader and showed another key.
    Refused,
    /// No reader with its serial is saved here.
    Stranger,
}

/// Judges one answer: the key kept for the serial it said, the key it
/// showed, and whether a reader with that serial is saved.
#[must_use]
pub fn judge(kept: Option<&str>, shown: Option<&str>, saved: bool) -> Verdict {
    match (kept, shown) {
        (Some(kept), Some(shown)) if kept == shown => Verdict::Proven,
        (Some(_), _) => Verdict::Refused,
        (None, Some(_)) if saved => Verdict::FirstSight,
        (None, None) if saved => Verdict::Unpinned,
        (None, _) => Verdict::Stranger,
    }
}

/// The addresses this process has seen a saved reader prove itself at,
/// beside its serial.
///
/// A command finds the reader once and then makes several connections to
/// the address it found, and every one of them is held to the same reader:
/// a lease that changes hands between the first and the last is refused,
/// not written to.
static PROVEN: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// Where a saved reader showed another reader's key in this process, so the
/// search that then finds nothing can say why.
static REFUSED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// Notes that the reader with `serial` proved itself at `host`.
pub fn proven_at(host: &str, serial: &str) {
    if let Ok(mut proven) = PROVEN.lock() {
        proven.retain(|(at, _)| at != host);
        proven.push((host.to_owned(), serial.to_owned()));
    }
}

/// Notes that something at `host` said `serial` and did not prove it.
fn refused_at(host: &str, serial: &str) {
    if let Ok(mut proven) = PROVEN.lock() {
        proven.retain(|(at, _)| at != host);
    }
    if let Ok(mut refused) = REFUSED.lock() {
        refused.retain(|(at, _)| at != host);
        refused.push((host.to_owned(), serial.to_owned()));
    }
}

/// Forgets the refusals of `serial`, before a search that will make its
/// own, so a process that searches all day says only what it saw last.
pub fn clear_refused(serial: &str) {
    if let Ok(mut refused) = REFUSED.lock() {
        refused.retain(|(_, said)| said != serial);
    }
}

/// The address where something last said `serial` in this process and
/// showed another key.
#[must_use]
pub fn refused(serial: &str) -> Option<String> {
    REFUSED.lock().ok().and_then(|refused| {
        refused
            .iter()
            .rev()
            .find(|(_, said)| said == serial)
            .map(|(at, _)| at.clone())
    })
}

/// Decides what an identifying login at `host` comes to, keeping a first
/// key and noting a proof or a refusal for the connections that follow.
///
/// True when the answer may be taken for the reader it says it is.
pub fn admit(host: &str, identity: &crate::connect::Identity) -> bool {
    admit_in(
        &crate::clip_delivery::config_root(),
        host,
        &identity.serial,
        identity.host_key.as_deref(),
    )
}

/// [`admit`] against the keys and saved readers in `config`.
pub fn admit_in(config: &Path, host: &str, serial: &str, shown: Option<&str>) -> bool {
    if serial.is_empty() {
        return true;
    }
    let path = path_in(config);
    let mut keys = Keys::load(&path);
    let saved = crate::readers::Store::load(&config.join("readers"))
        .unwrap_or_default()
        .readers
        .iter()
        .any(|reader| reader.serial == serial);
    match judge(keys.of(serial), shown, saved) {
        Verdict::Proven => {
            proven_at(host, serial);
            true
        }
        Verdict::FirstSight => {
            if let Some(shown) = shown {
                keys.set(serial, shown);
                // A key that cannot be written is learnt again next time;
                // the reader in front of us is no less itself for it.
                let _ = keys.save(&path);
            }
            proven_at(host, serial);
            true
        }
        Verdict::Unpinned | Verdict::Stranger => true,
        Verdict::Refused => {
            refused_at(host, serial);
            false
        }
    }
}

/// Keeps the key the owner's reader showed as it was saved, in place of
/// any kept before. Says whether a different key was replaced, which the
/// owner is told: it is what a reset reader looks like, and also what a
/// stranger in its place would look like.
///
/// # Errors
/// When the file cannot be written.
pub fn pin(serial: &str, key: Option<&str>) -> Result<bool, String> {
    pin_in(&crate::clip_delivery::config_root(), serial, key)
}

/// [`pin`] in the companion folder `config`.
///
/// # Errors
/// When the file cannot be written.
pub fn pin_in(config: &Path, serial: &str, key: Option<&str>) -> Result<bool, String> {
    let Some(key) = key else {
        return Ok(false);
    };
    let path = path_in(config);
    let mut keys = Keys::load(&path);
    let replaced = keys.of(serial).is_some_and(|kept| kept != key);
    keys.set(serial, key);
    keys.save(&path)?;
    Ok(replaced)
}

/// The key kept for the reader with `serial`, when one is.
#[must_use]
pub fn kept(serial: &str) -> Option<String> {
    Keys::load(&path_in(&crate::clip_delivery::config_root()))
        .of(serial)
        .map(str::to_owned)
}

/// Forgets the key of a reader that is no longer saved.
pub fn unpin_in(config: &Path, serial: &str) {
    let path = path_in(config);
    let mut keys = Keys::load(&path);
    if keys.of(serial).is_some() {
        keys.remove(serial);
        let _ = keys.save(&path);
    }
}

/// The serial of the saved reader a connection to `host` must be, when one
/// must be: proven at it in this process, or else the saved reader with a
/// kept key that answered there most recently.
fn expected_at(config: &Path, host: &str, keys: &Keys) -> Option<String> {
    // A cable host is spelt for one saved reader, and the line it leads to
    // is found by that reader's serial, so there is no lease here that could
    // have changed hands.
    if crate::cable::is_host(host) {
        let store = crate::readers::Store::load(&config.join("readers")).unwrap_or_default();
        return crate::cable::serial_in(&store, host);
    }
    let proven = PROVEN.lock().ok().and_then(|proven| {
        proven
            .iter()
            .find(|(at, _)| at == host)
            .map(|(_, serial)| serial.clone())
    });
    if proven.is_some() {
        return proven;
    }
    let store = crate::readers::Store::load(&config.join("readers")).unwrap_or_default();
    store
        .readers
        .iter()
        .filter(|reader| keys.of(&reader.serial).is_some())
        .filter_map(|reader| {
            if reader.tunnel_at(host) {
                return Some((0, reader.serial.clone()));
            }
            reader
                .addresses
                .iter()
                .position(|address| address.eq_ignore_ascii_case(host))
                .map(|place| (place, reader.serial.clone()))
        })
        .min_by_key(|(place, _)| *place)
        .map(|(_, serial)| serial)
}

/// The serial of the saved reader a connection to `host` is held to, when
/// there is one and its key is kept: the reader [`options_for`] names.
#[must_use]
pub fn pinned_at(host: &str) -> Option<String> {
    pinned_in(&crate::clip_delivery::config_root(), host)
}

/// [`pinned_at`] against the companion folder `config`.
#[must_use]
pub fn pinned_in(config: &Path, host: &str) -> Option<String> {
    pinned_key_in(config, host).map(|(serial, _)| serial)
}

/// [`pinned_at`] with the key kept for that reader, for something that has
/// to change when the key does.
#[must_use]
pub fn pinned_key_at(host: &str) -> Option<(String, String)> {
    pinned_key_in(&crate::clip_delivery::config_root(), host)
}

/// [`pinned_key_at`] against the companion folder `config`.
#[must_use]
pub fn pinned_key_in(config: &Path, host: &str) -> Option<(String, String)> {
    let keys = Keys::load(&path_in(config));
    let serial = expected_at(config, host, &keys)?;
    let key = keys.of(&serial)?.to_owned();
    Some((serial, key))
}

/// The ssh options that hold a connection to `host` to its saved reader's
/// key, or `None` when no saved reader is known to be there.
///
/// None leaves ssh as it always was, checking the key against the address:
/// a reader named only by address for one command, that this computer never
/// saved, has nothing else to be held to.
#[must_use]
pub fn options_for(host: &str) -> Option<Vec<String>> {
    options_in(&crate::clip_delivery::config_root(), host)
}

/// [`options_for`] against the companion folder `config`.
#[must_use]
pub fn options_in(config: &Path, host: &str) -> Option<Vec<String>> {
    let path = path_in(config);
    let serial = pinned_in(config, host)?;
    Some(vec![
        "-o".to_owned(),
        format!("UserKnownHostsFile={}", option_path(&path)),
        "-o".to_owned(),
        format!("HostKeyAlias={}", alias(&serial)),
        "-o".to_owned(),
        "StrictHostKeyChecking=yes".to_owned(),
        "-o".to_owned(),
        "CheckHostIP=no".to_owned(),
    ])
}

/// The ssh options for an identifying login: whatever key is shown is
/// accepted, and written to `file` so it can be judged once the serial is
/// known.
#[must_use]
pub fn seeing_options(file: &Path) -> Vec<String> {
    vec![
        "-o".to_owned(),
        format!("UserKnownHostsFile={}", option_path(file)),
        "-o".to_owned(),
        format!("HostKeyAlias={SEEN_ALIAS}"),
        "-o".to_owned(),
        "StrictHostKeyChecking=accept-new".to_owned(),
        "-o".to_owned(),
        "CheckHostIP=no".to_owned(),
        "-o".to_owned(),
        "HashKnownHosts=no".to_owned(),
    ]
}

/// A file for one identifying login to write the key it saw to, which does
/// not exist yet.
#[must_use]
pub fn seeing_file() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let file = std::env::temp_dir().join(format!(
        "kobo-seen-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&file);
    file
}

/// The key an identifying login wrote to `file`.
#[must_use]
pub fn seen(file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    text.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let (Some(alias), Some(kind), Some(body)) = (fields.next(), fields.next(), fields.next())
        else {
            return None;
        };
        (alias == SEEN_ALIAS).then(|| key_of(kind, body)).flatten()
    })
}

/// A path as an ssh option's value. ssh reads `%` as the start of a token
/// and a space as the end of the value, so the first is doubled and a path
/// holding the second is quoted.
fn option_path(path: &Path) -> String {
    let text = path.display().to_string().replace('%', "%%");
    if text.contains(' ') {
        format!("\"{text}\"")
    } else {
        text
    }
}

/// The start every refusal is worded with, so a caller adding advice about
/// a reader that never answered can tell that this one did.
const REFUSAL_OPENS: &str = "The Kobo at ";
const REFUSAL_MIDDLE: &str = " does not have the key ";

/// What the owner is told when a Kobo at `host` said it was the reader
/// saved as `name` and could not prove it.
#[must_use]
pub fn refusal(host: &str, name: &str) -> String {
    let pair = if name.contains(char::is_whitespace) {
        format!("kobo pair \"{name}\"")
    } else {
        format!("kobo pair {name}")
    };
    crate::console::target(format!(
        "{REFUSAL_OPENS}{host} is not \"{name}\": it{REFUSAL_MIDDLE}\"{name}\" had when it was \
         saved, so nothing was sent to it. If \"{name}\" was reset, save it again with: {pair}"
    ))
}

/// The refusal for whatever at `host` said a saved reader's serial in this
/// process and could not prove it.
#[must_use]
pub fn refusal_at(host: &str) -> Option<String> {
    let serial = REFUSED.lock().ok().and_then(|refused| {
        refused
            .iter()
            .rev()
            .find(|(at, _)| at == host)
            .map(|(_, serial)| serial.clone())
    })?;
    let store = crate::readers::Store::load(&crate::readers::store_path()).unwrap_or_default();
    let name = store
        .readers
        .iter()
        .find(|reader| reader.serial == serial)
        .map_or_else(
            || "your saved reader".to_owned(),
            |reader| reader.nickname.clone(),
        );
    Some(refusal(host, &name))
}

/// Whether `error` is a [`refusal`].
#[must_use]
pub fn is_refusal(error: &str) -> bool {
    crate::console::display(error).starts_with(REFUSAL_OPENS) && error.contains(REFUSAL_MIDDLE)
}

/// The refusal for an ssh session to `host` that ssh ended because the key
/// was not the saved reader's, read from what ssh said.
#[must_use]
pub fn refusal_in(host: &str, stderr: &str) -> Option<String> {
    refusal_from(&crate::clip_delivery::config_root(), host, stderr)
}

/// [`refusal_in`] with the saved readers in `config`.
#[must_use]
pub fn refusal_from(config: &Path, host: &str, stderr: &str) -> Option<String> {
    if !stderr.contains(SSH_REFUSED) {
        return None;
    }
    let start = stderr.find(ALIAS)? + ALIAS.len();
    let serial: String = stderr[start..]
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect();
    if serial.is_empty() {
        return None;
    }
    let store = crate::readers::Store::load(&config.join("readers")).unwrap_or_default();
    let name = store
        .readers
        .iter()
        .find(|reader| alias(&reader.serial) == alias(&serial))
        .map_or_else(
            || "your saved reader".to_owned(),
            |reader| reader.nickname.clone(),
        );
    Some(refusal(host, &name))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ED: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKeyOfTheClara";
    const OTHER: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKeyOfAStranger";

    fn scratch(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("kobo-reader-keys-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("scratch folder");
        folder
    }

    fn save_reader(config: &Path, name: &str, serial: &str, addresses: &[&str]) {
        let mut store = crate::readers::Store::load(&config.join("readers")).unwrap_or_default();
        for address in addresses.iter().rev() {
            store.remember(serial, address, Some(name));
        }
        store.save(&config.join("readers")).expect("store saved");
    }

    #[test]
    fn a_reader_that_shows_the_key_it_was_saved_with_is_proven_and_any_other_is_refused() {
        assert_eq!(judge(Some(ED), Some(ED), true), Verdict::Proven);
        assert_eq!(judge(Some(ED), Some(OTHER), true), Verdict::Refused);
        assert_eq!(
            judge(Some(ED), None, true),
            Verdict::Refused,
            "a login that cannot say which key it saw proves nothing"
        );
        assert_eq!(judge(None, Some(OTHER), true), Verdict::FirstSight);
        assert_eq!(judge(None, None, true), Verdict::Unpinned);
        assert_eq!(judge(None, Some(OTHER), false), Verdict::Stranger);
    }

    #[test]
    fn the_keys_file_is_one_line_per_reader_under_its_serial_and_reads_back_the_same() {
        let mut keys = Keys::default();
        keys.set("N365410043013", ED);
        keys.set("N418000000001", OTHER);
        keys.set("N365410043013", OTHER);
        let text = keys.render();
        assert_eq!(
            text,
            format!("cobalt-reader-N418000000001 {OTHER}\ncobalt-reader-N365410043013 {OTHER}\n")
        );
        assert_eq!(Keys::parse(&text), keys);
        keys.remove("N418000000001");
        assert_eq!(keys.of("N418000000001"), None);
        assert_eq!(keys.of("N365410043013"), Some(OTHER));
    }

    #[test]
    fn a_line_that_is_not_an_alias_and_a_key_is_passed_over() {
        let keys = Keys::parse(
            "# kept by kobo\n\
             192.168.1.23 ssh-ed25519 AAAA\n\
             cobalt-reader-N1 ssh-ed25519\n\
             cobalt-reader-N2 ssh-ed25519 AAAA;rm\n\
             cobalt-reader-N3 ssh-ed25519 AAAAgood\n",
        );
        assert_eq!(keys.of("N1"), None);
        assert_eq!(keys.of("N2"), None);
        assert_eq!(keys.of("N3"), Some("ssh-ed25519 AAAAgood"));
    }

    #[test]
    fn nothing_a_reader_says_as_its_serial_can_reach_an_ssh_option() {
        assert_eq!(
            alias("N365 -oProxyCommand=x\nHost *"),
            "cobalt-reader-N365oProxyCommandxHost"
        );
    }

    #[test]
    fn a_saved_reader_seen_for_the_first_time_has_its_key_kept_and_a_stranger_does_not() {
        let config = scratch("first-sight");
        save_reader(&config, "clara", "N365410043013", &["192.0.2.9"]);
        assert!(admit_in(&config, "192.0.2.9", "N365410043013", Some(ED)));
        assert!(admit_in(
            &config,
            "192.0.2.30",
            "N418999999999",
            Some(OTHER)
        ));
        let keys = Keys::load(&path_in(&config));
        assert_eq!(keys.of("N365410043013"), Some(ED));
        assert_eq!(keys.of("N418999999999"), None);
        let _ = std::fs::remove_dir_all(config);
    }

    #[test]
    fn a_kobo_that_says_a_saved_serial_with_another_key_is_refused_and_remembered_as_refused() {
        let config = scratch("impostor");
        save_reader(&config, "clara", "N365410043014", &["192.0.2.9"]);
        pin_in(&config, "N365410043014", Some(ED)).expect("pinned");
        assert!(!admit_in(
            &config,
            "192.0.2.77",
            "N365410043014",
            Some(OTHER)
        ));
        assert_eq!(refused("N365410043014").as_deref(), Some("192.0.2.77"));
        assert!(admit_in(&config, "192.0.2.9", "N365410043014", Some(ED)));
        let _ = std::fs::remove_dir_all(config);
    }

    #[test]
    fn a_connection_to_an_address_a_saved_reader_answered_at_is_held_to_that_readers_key() {
        let config = scratch("options");
        save_reader(
            &config,
            "clara",
            "N365410043015",
            &["192.0.2.41", "clara.example.ts.net"],
        );
        assert_eq!(
            options_in(&config, "192.0.2.41"),
            None,
            "a reader with no key kept yet is reached as before"
        );
        pin_in(&config, "N365410043015", Some(ED)).expect("pinned");
        for host in ["192.0.2.41", "clara.example.ts.net"] {
            let options = options_in(&config, host).expect("held to the key");
            assert!(options.contains(&"StrictHostKeyChecking=yes".to_owned()));
            assert!(options.contains(&"HostKeyAlias=cobalt-reader-N365410043015".to_owned()));
            assert!(options
                .iter()
                .any(|option| option.starts_with("UserKnownHostsFile=")
                    && option.ends_with("reader-keys")));
        }
        assert_eq!(options_in(&config, "192.0.2.200"), None);
        let _ = std::fs::remove_dir_all(config);
    }

    #[test]
    fn an_address_proven_in_this_process_is_held_to_the_reader_proven_there() {
        let config = scratch("proven");
        save_reader(&config, "study", "N418000000016", &["192.0.2.61"]);
        save_reader(
            &config,
            "den",
            "N418000000017",
            &["192.0.2.62", "192.0.2.61"],
        );
        pin_in(&config, "N418000000016", Some(ED)).expect("pinned");
        pin_in(&config, "N418000000017", Some(OTHER)).expect("pinned");
        let before = options_in(&config, "192.0.2.61").expect("held");
        assert!(before.contains(&"HostKeyAlias=cobalt-reader-N418000000016".to_owned()));
        proven_at("192.0.2.61", "N418000000017");
        let after = options_in(&config, "192.0.2.61").expect("held");
        assert!(after.contains(&"HostKeyAlias=cobalt-reader-N418000000017".to_owned()));
        let _ = std::fs::remove_dir_all(config);
    }

    #[test]
    fn pairing_again_replaces_a_key_and_says_so() {
        let config = scratch("repin");
        assert!(!pin_in(&config, "N1", Some(ED)).expect("pinned"));
        assert!(!pin_in(&config, "N1", Some(ED)).expect("pinned"));
        assert!(pin_in(&config, "N1", Some(OTHER)).expect("pinned"));
        unpin_in(&config, "N1");
        assert_eq!(Keys::load(&path_in(&config)).of("N1"), None);
        let _ = std::fs::remove_dir_all(config);
    }

    #[test]
    fn the_key_an_identifying_login_saw_is_read_back_from_its_file() {
        let config = scratch("seen");
        let file = config.join("seen");
        std::fs::write(&file, format!("{SEEN_ALIAS} {ED}\n")).expect("written");
        assert_eq!(seen(&file).as_deref(), Some(ED));
        std::fs::write(&file, format!("elsewhere {ED}\n")).expect("written");
        assert_eq!(seen(&file), None);
        let _ = std::fs::remove_dir_all(config);
    }

    #[test]
    fn ssh_refusing_a_saved_readers_key_is_told_as_that_reader_by_name() {
        let config = scratch("refusal");
        save_reader(&config, "Clara BW", "N365410043016", &["192.0.2.9"]);
        let stderr = "@@@@@@@@@@@@@@@@\n@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @\n\
                      Host key for cobalt-reader-N365410043016 has changed and you have \
                      requested strict checking.\nHost key verification failed.\n";
        let said = refusal_from(&config, "192.0.2.9", stderr).expect("a refusal");
        assert!(is_refusal(&said));
        assert_eq!(
            crate::console::display(&said),
            "The Kobo at 192.0.2.9 is not \"Clara BW\": it does not have the key \"Clara BW\" \
             had when it was saved, so nothing was sent to it. If \"Clara BW\" was reset, save \
             it again with: kobo pair \"Clara BW\""
        );
        assert_eq!(
            refusal_from(&config, "192.0.2.9", "Connection refused"),
            None
        );
        assert!(!is_refusal(
            "ssh: connect to host 192.0.2.9 port 22: Connection refused"
        ));
        let _ = std::fs::remove_dir_all(config);
    }

    #[test]
    fn a_path_with_a_space_or_a_percent_survives_being_an_ssh_option() {
        assert_eq!(option_path(Path::new("/tmp/a b/keys")), "\"/tmp/a b/keys\"");
        assert_eq!(option_path(Path::new("/tmp/100%/keys")), "/tmp/100%%/keys");
    }
}
