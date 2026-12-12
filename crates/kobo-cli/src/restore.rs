//! Puts a backup back on the reader it was taken from.
//!
//! A backup is only worth taking if it can be put back, and put back so that
//! every app opens to what it had. So a restore is the backup run the other
//! way, with the same care: it reads the backup against its manifest before
//! touching the reader and refuses one that does not match, says exactly
//! what it will change, asks, and copies the reader as it is now to this
//! computer first, so nothing on it is lost even when the backup is older.
//!
//! The owner folders the backup holds go back whole: each is assembled
//! beside the installation, every file checked as it lands, and only then
//! swapped in for the folder that was there. A swap that fails puts back
//! every folder already swapped. Files the reader had that the backup does
//! not are therefore removed with their folder, and the copy taken first
//! keeps them.
//!
//! Apps come back two ways. One the backup kept whole goes back as it was.
//! One whose program the backup left for the Store is installed again from
//! the reader's Store catalog, downloaded here and checked against the
//! catalog's signature and digests by the runtime's own install transaction,
//! so a restored app is one the reader's own Store would have installed, at
//! the version it offers now. Its data comes back with everything else.
//!
//! Cobalt must be closed: the session writes into these folders, and a
//! folder swapped under it would be written over the moment it saved. The
//! reader's book partition is FAT, which keeps no owner or mode, so nothing
//! is lost by the files arriving without the modes they had.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use kobo_app_store::Ed25519PublicKey;
use kobo_protocol::{DeviceError, UpdateChannel};

use crate::backup::{self, AppChoice, Entry};
use crate::setup::{self, OWNER_FOLDERS};

/// The usage, with each choice explained.
pub const USAGE: &str = concat!(
    "usage: kobo restore [--device IP | --reader NAME | --volume PATH] [--from DIR]\n",
    "                    [--dry-run] [--yes] [--no-backup] [--non-interactive]\n",
    "\n",
    "Puts a backup made by kobo backup back on the reader: what apps saved, their\n",
    "keys and accounts, dictionaries and Sync's folders, each as it was when the\n",
    "backup was taken. Apps from the Store are installed again from the Store at\n",
    "the version it offers now; apps you installed yourself go back as they were.\n",
    "It checks the backup first, says what it will change, asks, and backs up the\n",
    "reader as it is now before changing anything. Close Cobalt on the reader\n",
    "first.\n",
    "\n",
    "  --volume PATH      A reader plugged in over USB, mounted at PATH\n",
    "  --device IP        A reader on Wi-Fi at this address, over SSH\n",
    "  --reader NAME      A reader saved on this computer, over SSH\n",
    "  --from DIR         The backup to put back, instead of this reader's newest\n",
    "                     one in ~/.local/share/kobo/backups/SERIAL/\n",
    "  --dry-run          Say what it would change, and change nothing\n",
    "  --yes              Answer yes to the question before changing anything\n",
    "  --no-backup        Do not back up the reader first; files on it that the\n",
    "                     backup does not have are then lost\n",
    "  --non-interactive  Never ask; fail where a question would be needed\n",
    "\n",
    "With no reader named, it uses the one plugged in over USB, and otherwise the\n",
    "reader kobo setup saved."
);

/// Where a restore assembles what it will swap in, inside the installation
/// so the swap is a rename on one file system.
const STAGE: &str = ".restore-new";

/// Where a restore keeps what it swapped out until every file reads back.
/// Found on the reader, it means a restore stopped partway, and what is in
/// it may be the only copy of something, so nothing ever deletes it unasked.
pub(crate) const ASIDE: &str = ".restore-old";

/// A backup read back against its manifest and found whole.
pub(crate) struct Held {
    pub(crate) folder: PathBuf,
    /// When it was taken, as `2026-12-03T09:15:00Z`.
    pub(crate) taken: String,
    entries: Vec<Entry>,
    folders: Vec<String>,
    pub(crate) apps: Vec<AppChoice>,
}

/// Whether `path` is `folder` or inside it.
fn under(path: &str, folder: &str) -> bool {
    path == folder
        || path
            .strip_prefix(folder)
            .is_some_and(|rest| rest.starts_with('/'))
}

impl Held {
    /// The owner folders, `apps` aside, that the backup holds anything of.
    /// A folder it has nothing of is left on the reader as it is: a backup
    /// from before that folder existed says nothing about what it should hold.
    fn restored_folders(&self) -> Vec<&'static str> {
        OWNER_FOLDERS
            .iter()
            .copied()
            .filter(|folder| *folder != "apps")
            .filter(|folder| {
                self.folders.iter().any(|listed| under(listed, folder))
                    || self.entries.iter().any(|entry| under(&entry.path, folder))
            })
            .collect()
    }

    fn kept_apps(&self) -> Vec<&AppChoice> {
        self.apps.iter().filter(|app| !app.store).collect()
    }

    fn store_apps(&self) -> Vec<&AppChoice> {
        self.apps.iter().filter(|app| app.store).collect()
    }
}

/// Reads the backup in `folder` and checks every file against its manifest.
///
/// # Errors
///
/// When it is not a backup, lists a path a restore would never write, or
/// holds a file that is not the one backed up. Nothing is restored from a
/// backup that does not check out whole.
pub(crate) fn hold(folder: &Path) -> Result<Held, String> {
    let text = fs::read_to_string(folder.join(backup::MANIFEST)).map_err(|error| {
        format!(
            "{} is not a backup kobo can read ({error}). Name one made by kobo backup.",
            folder.display()
        )
    })?;
    let entries = backup::parse_manifest(&text).map_err(|error| {
        format!(
            "The manifest of the backup in {} has a line kobo cannot read ({error}), so the \
             backup cannot be trusted and nothing was restored.",
            folder.display()
        )
    })?;
    let folders = backup::parse_folders(&text);
    for path in entries
        .iter()
        .map(|entry| &entry.path)
        .chain(folders.iter())
    {
        if backup::owner_path(path).is_none() || path.chars().any(char::is_control) {
            return Err(format!(
                "The backup in {} lists {path:?}, which is not a place a restore writes, so \
                 nothing was restored.",
                folder.display()
            ));
        }
    }
    for entry in &entries {
        let path = folder.join(&entry.path);
        let matches = backup::digest_of(&path)
            .is_ok_and(|(size, sha256)| size == entry.size && sha256 == entry.sha256);
        if !matches {
            return Err(format!(
                "{} is not the file that was backed up, so this backup cannot be trusted and \
                 nothing was restored.",
                path.display()
            ));
        }
    }
    for listed in &folders {
        if !folder.join(listed).is_dir() {
            return Err(format!(
                "{} is missing from the backup, so it cannot be trusted and nothing was \
                 restored.",
                folder.join(listed).display()
            ));
        }
    }
    if let Some(unlisted) = unlisted_file(folder, &entries)? {
        return Err(format!(
            "{} is in the backup but not in its manifest, so the backup cannot be trusted and \
             nothing was restored.",
            unlisted.display()
        ));
    }
    let apps = match fs::read_to_string(folder.join(backup::APPS_LIST)) {
        Ok(text) => backup::parse_apps(&text)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => apps_from_entries(&entries),
        Err(error) => {
            return Err(format!(
                "read {}: {error}",
                folder.join(backup::APPS_LIST).display()
            ))
        }
    };
    for app in apps.iter().filter(|app| app.store) {
        let manifest = format!("apps/{}/manifest.json", app.name);
        if !entries.iter().any(|entry| entry.path == manifest) {
            return Err(format!(
                "The backup in {} says {} came from the Store but holds no manifest for it, \
                 so nothing was restored.",
                folder.display(),
                app.name
            ));
        }
    }
    let taken = folder
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(backup::taken)
        .unwrap_or_else(|| "an unknown time".to_owned());
    Ok(Held {
        folder: folder.to_owned(),
        taken,
        entries,
        folders,
        apps,
    })
}

/// The first file in the backup's owner folders that its manifest does not
/// list, when there is one.
///
/// A backup writes a manifest line for every file it copies, so a file with
/// none means a line was lost. That file would never be put back, while the
/// folder it is in still replaces the reader's, so the restore stops instead.
/// Only the owner folders are walked: the manifest and the apps list sit
/// beside them and are no file a restore writes.
///
/// The files a computer's file browser leaves in any folder it shows are
/// passed over, so looking at a backup does not spoil it. A restore never
/// writes them, because it writes only what the manifest lists.
fn unlisted_file(folder: &Path, entries: &[Entry]) -> Result<Option<PathBuf>, String> {
    let listed: BTreeSet<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
    let mut pending: Vec<PathBuf> = OWNER_FOLDERS
        .iter()
        .map(PathBuf::from)
        .filter(|owner| fs::symlink_metadata(folder.join(owner)).is_ok_and(|meta| meta.is_dir()))
        .collect();
    while let Some(relative) = pending.pop() {
        let here = folder.join(&relative);
        let items =
            fs::read_dir(&here).map_err(|error| format!("read {}: {error}", here.display()))?;
        for item in items {
            let item = item.map_err(|error| format!("read {}: {error}", here.display()))?;
            let inner = relative.join(item.file_name());
            let kind = item
                .file_type()
                .map_err(|error| format!("inspect {}: {error}", folder.join(&inner).display()))?;
            if kind.is_dir() {
                pending.push(inner);
            } else if kind.is_file()
                && !browser_leftover(&item.file_name().to_string_lossy())
                && !listed.contains(backup::slashed(&inner).as_str())
            {
                return Ok(Some(folder.join(inner)));
            }
        }
    }
    Ok(None)
}

/// Whether `name` is one a computer's file browser writes beside what it
/// shows: its folder settings, its thumbnails, or the halves it splits a
/// file into on a disk that cannot hold the rest.
fn browser_leftover(name: &str) -> bool {
    matches!(name, ".DS_Store" | "Thumbs.db" | "desktop.ini") || name.starts_with("._")
}

/// The apps in a backup from before [`backup::APPS_LIST`] was written, read
/// from what it holds. Those backups copied every app whole, so an app
/// folder with a program in it goes back as it was; one with a manifest and
/// no program can only have come from the Store.
fn apps_from_entries(entries: &[Entry]) -> Vec<AppChoice> {
    let names: BTreeSet<&str> = entries
        .iter()
        .filter_map(|entry| {
            let mut parts = entry.path.splitn(3, '/');
            match (parts.next(), parts.next(), parts.next()) {
                (Some("apps"), Some(name), Some(_)) => Some(name),
                _ => None,
            }
        })
        .filter(|name| !backup::is_previous(name))
        .collect();
    names
        .into_iter()
        .map(|name| {
            let program = format!("apps/{name}/bin/");
            let manifest = format!("apps/{name}/manifest.json");
            let store = !entries.iter().any(|entry| entry.path.starts_with(&program))
                && entries.iter().any(|entry| entry.path == manifest);
            AppChoice {
                name: name.to_owned(),
                version: "-".to_owned(),
                binary_sha256: "-".to_owned(),
                store,
            }
        })
        .collect()
}

/// What a restore needs to know about the reader before it plans.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Reader {
    /// The Cobalt release on it, which decides which Store builds may go on.
    version: String,
    channel: UpdateChannel,
    /// Whether it has any owner data yet, which decides whether there is
    /// anything to back up first.
    has_data: bool,
    /// The SHA-256 of every file of every installed app, by its path in the
    /// installation, older copies left after an update aside. A Store app
    /// whose files already match the Store's to the byte is left as it is
    /// rather than sent again: over Wi-Fi the reader takes uploads at a few
    /// hundred kilobytes a second, so sending every program again could
    /// outlast the reader staying awake.
    apps: BTreeMap<String, String>,
}

/// The script that checks the reader before anything is planned.
fn probe_script() -> String {
    format!(
        "cd /mnt/onboard/{} 2>/dev/null || {{ echo 'kobo-restore: no-cobalt' >&2; exit 3; }}\n\
         if pidof kobod >/dev/null 2>&1; then echo 'kobo-restore: running' >&2; exit 5; fi\n\
         if [ -e {ASIDE} ]; then echo 'kobo-restore: leftover' >&2; exit 4; fi\n\
         printf 'version=%s\\n' \"$(cat VERSION 2>/dev/null)\"\n\
         [ -f state/auto-update ] && sed 's/^/preference=/' state/auto-update\n\
         for folder in {}; do [ -d \"$folder\" ] && echo 'data=yes'; done\n\
         if [ -d apps ]; then find apps -type f ! -path 'apps/*.prev/*' | while IFS= read -r file; do sha256sum \"$file\" | sed 's/^/app=/'; done; fi\n\
         exit 0\n",
        setup::INSTALL_FOLDER,
        OWNER_FOLDERS.join(" ")
    )
}

fn parse_probe(stdout: &str) -> Reader {
    let preferences = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("preference="))
        .collect::<Vec<_>>()
        .join("\n");
    Reader {
        version: stdout
            .lines()
            .find_map(|line| line.strip_prefix("version="))
            .unwrap_or_default()
            .trim()
            .to_owned(),
        channel: crate::apps::usb::channel_in(&preferences),
        has_data: stdout.lines().any(|line| line == "data=yes"),
        apps: stdout
            .lines()
            .filter_map(|line| line.strip_prefix("app="))
            .filter_map(|line| {
                let (sha256, path) = line.split_once("  ")?;
                Some((path.to_owned(), sha256.to_owned()))
            })
            .collect(),
    }
}

/// The SHA-256 of every file of every app installed under `installation`,
/// by its path there, the copies an update keeps aside left out, as the
/// reader's probe lists them over SSH.
fn app_files_on(installation: &Path) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let mut pending = vec![PathBuf::from("apps")];
    while let Some(relative) = pending.pop() {
        let Ok(listing) = fs::read_dir(installation.join(&relative)) else {
            continue;
        };
        for item in listing.flatten() {
            let inner = relative.join(item.file_name());
            let Ok(kind) = item.file_type() else {
                continue;
            };
            if kind.is_dir() {
                let older = relative == Path::new("apps")
                    && item.file_name().to_string_lossy().ends_with(".prev");
                if !older {
                    pending.push(inner);
                }
            } else if kind.is_file() {
                if let Ok((_, sha256)) = backup::digest_of(&installation.join(&inner)) {
                    found.insert(backup::slashed(&inner), sha256);
                }
            }
        }
    }
    found
}

/// Says why the reader refused, in the words its scripts use.
fn refusal(said: &str, place: &str) -> Option<String> {
    if said.contains("kobo-restore: no-cobalt") {
        return Some(format!(
            "Cobalt is not installed on the reader at {place}. Install it with kobo setup, \
             then run kobo restore."
        ));
    }
    if said.contains("kobo-restore: running") {
        return Some(format!(
            "Cobalt is open on the reader at {place}. Close it, then run kobo restore again."
        ));
    }
    if said.contains("kobo-restore: leftover") {
        return Some(leftover(place));
    }
    if let Some(free) = said
        .lines()
        .find_map(|line| line.split("kobo-restore: full=").nth(1))
    {
        return Some(format!(
            "The reader at {place} has {} free and the restore needs more. Free some space \
             on it and try again; nothing was changed.",
            backup::size_text(free.trim().parse::<u64>().unwrap_or(0).saturating_mul(1024))
        ));
    }
    None
}

fn leftover(place: &str) -> String {
    format!(
        "A restore on the reader at {place} stopped partway before, and what it set aside \
         is still in .adds/cobalt/{ASIDE}. Nothing was changed. Copy that folder somewhere \
         safe and remove it from the reader, then run kobo restore again."
    )
}

fn probe_over_ssh(address: &str) -> Result<Reader, String> {
    let output = crate::run_remote_shell(
        &format!("root@{address}"),
        &probe_script(),
        // Hashing every installed program takes the single-core reader a
        // while; a quarter of a gigabyte is well under this.
        Duration::from_secs(300),
    )?;
    let said = String::from_utf8_lossy(&output.stderr);
    if let Some(refused) = refusal(&said, address) {
        return Err(refused);
    }
    if !output.status.success() {
        return Err(format!(
            "the reader at {address} could not be checked ({}): {}",
            output.status,
            said.trim()
        ));
    }
    Ok(parse_probe(&String::from_utf8_lossy(&output.stdout)))
}

fn probe_volume(volume: &Path) -> Result<Reader, String> {
    let installation = crate::apps::usb::Installation::on(volume)?;
    if installation.root.join(ASIDE).exists() {
        return Err(leftover(&volume.display().to_string()));
    }
    Ok(Reader {
        apps: app_files_on(&installation.root),
        version: installation.version,
        channel: installation.channel,
        has_data: backup::volume_has_owner_data(volume),
    })
}

const fn channel_name(channel: UpdateChannel) -> &'static str {
    match channel {
        UpdateChannel::Stable => "stable",
        UpdateChannel::Beta => "beta",
    }
}

fn names(apps: &[&AppChoice]) -> String {
    apps.iter()
        .map(|app| app.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// What a restore would do, one line each, in the order it does them.
fn plan_lines(held: &Held, first: Option<&Path>, channel: UpdateChannel) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(folder) = first {
        lines.push(format!(
            "would back up the reader as it is now to {}, so nothing on it is lost",
            folder.display()
        ));
    }
    let restored = held.restored_folders();
    let (files, bytes) = held
        .entries
        .iter()
        .filter(|entry| restored.iter().any(|folder| under(&entry.path, folder)))
        .fold((0_usize, 0_u64), |(files, bytes), entry| {
            (files + 1, bytes + entry.size)
        });
    if !restored.is_empty() {
        lines.push(format!(
            "would put back {} as they were at {}: {files} {}, {}",
            restored.join(", "),
            held.taken,
            if files == 1 { "file" } else { "files" },
            backup::size_text(bytes)
        ));
        lines.push(if first.is_some() {
            "would remove from those folders what the reader has and the backup does not; \
             the backup made first keeps it"
                .to_owned()
        } else {
            "would remove from those folders what the reader has and the backup does not, \
             and keep no copy of it"
                .to_owned()
        });
    }
    let kept = held.kept_apps();
    if !kept.is_empty() {
        lines.push(format!(
            "would put back {} {} as {}: {}",
            kept.len(),
            if kept.len() == 1 { "app" } else { "apps" },
            if kept.len() == 1 {
                "it was"
            } else {
                "they were"
            },
            names(&kept)
        ));
    }
    let store = held.store_apps();
    if !store.is_empty() {
        lines.push(format!(
            "would install {} {} again from the {} Store, at the version it offers now, \
             leaving any the reader already has exactly as the Store has them: {}",
            store.len(),
            if store.len() == 1 { "app" } else { "apps" },
            channel_name(channel),
            names(&store)
        ));
    }
    let untouched: Vec<&str> = OWNER_FOLDERS
        .iter()
        .copied()
        .filter(|folder| *folder != "apps" && !restored.contains(folder))
        .collect();
    if !untouched.is_empty() {
        lines.push(format!(
            "would leave {} as {} on the reader, because the backup has nothing of {}",
            untouched.join(", "),
            if untouched.len() == 1 {
                "it is"
            } else {
                "they are"
            },
            if untouched.len() == 1 { "it" } else { "them" }
        ));
    }
    lines.push("would read every restored file back on the reader".to_owned());
    lines
}

/// The Store apps, downloaded and checked, in an installation of their own
/// on this computer, ready to be written to the reader.
pub(crate) struct Staged {
    root: PathBuf,
    /// Each app installed here, with the version it is now.
    pub(crate) apps: Vec<(String, String)>,
    /// Why each app that could not be installed was not.
    pub(crate) missing: Vec<String>,
    /// Store apps not downloaded at all, because the reader still has the
    /// very build the backup recorded and the Store still offers it.
    pub(crate) in_place: Vec<String>,
}

/// Whether the reader still has `app` exactly as the backup recorded it: the
/// manifest and its signature the backup kept, byte for byte, and beside
/// them only the program whose digest the backup checked against the Store.
/// Anything missing, extra or different means it is sent again.
fn still_in_place(app: &AppChoice, held: &Held, on_reader: &BTreeMap<String, String>) -> bool {
    let folder = format!("apps/{}", app.name);
    let inside = format!("{folder}/");
    let kept: Vec<&Entry> = held
        .entries
        .iter()
        .filter(|entry| under(&entry.path, &folder))
        .collect();
    let there: Vec<(&String, &String)> = on_reader
        .iter()
        .filter(|(path, _)| path.starts_with(&inside))
        .collect();
    let program = format!("{inside}bin/");
    !kept.is_empty()
        && there.len() == kept.len() + 1
        && kept
            .iter()
            .all(|entry| on_reader.get(&entry.path) == Some(&entry.sha256))
        && there.iter().any(|(path, sha256)| {
            path.starts_with(&program) && sha256.as_str() == app.binary_sha256
        })
}

/// Installs every Store app the backup names into `root`, a scratch
/// installation on this computer, with the runtime's own transaction.
///
/// The transaction is the one the reader's Store runs, and the one
/// `kobo apps install` runs on a plugged-in reader: the catalog checked against
/// `key`, each package's length, digest and bundle signature checked before
/// anything is kept. Doing it here rather than on the reader means a reader
/// with Cobalt closed, which has nothing running that could install, gets
/// exactly what its Store would have given it.
///
/// # Errors
///
/// When the catalog cannot be fetched or does not verify. An app that is no
/// longer offered, needs a newer Cobalt, or fails to download is not an
/// error: it is said, and the rest are installed.
pub(crate) fn stage(
    held: &Held,
    version: &str,
    channel: UpdateChannel,
    key: &Ed25519PublicKey,
    mut fetch: impl FnMut(&str, u32) -> Result<Vec<u8>, DeviceError>,
    root: &Path,
    on_reader: &BTreeMap<String, String>,
) -> Result<Staged, String> {
    let mut staged = Staged {
        root: root.to_owned(),
        apps: Vec::new(),
        missing: Vec::new(),
        in_place: Vec::new(),
    };
    let wanted = held.store_apps();
    if wanted.is_empty() {
        return Ok(staged);
    }
    fs::create_dir_all(root.join("apps"))
        .and_then(|()| fs::write(root.join("VERSION"), format!("{version}\n")))
        .map_err(|error| format!("prepare {}: {error}", root.display()))?;
    let store = channel_name(channel);
    let offered =
        kobod::app_store::refresh_using(root, channel, key, &mut fetch).map_err(|error| {
            format!(
                "The {store} Store's catalog could not be fetched and checked ({error}), so \
                 nothing was changed. Check this computer's internet connection and try again."
            )
        })?;
    for app in wanted {
        let Some(offer) = offered.iter().find(|offer| offer.id == app.name) else {
            staged.missing.push(format!(
                "{} is no longer in the {store} Store, so it was not installed; its data was \
                 put back",
                app.name
            ));
            continue;
        };
        if !kobo_app_store::cobalt_version_at_least(version, &offer.minimum_cobalt_version) {
            staged.missing.push(format!(
                "{} {} needs Cobalt {} and the reader has {version}, so it was not installed; \
                 update the reader and install it from the Store",
                offer.title, offer.version, offer.minimum_cobalt_version
            ));
            continue;
        }
        // Store versions are never reused for another build, so the same
        // version is the same program the backup checked.
        if offer.version == app.version && still_in_place(app, held, on_reader) {
            staged.in_place.push(app.name.clone());
            continue;
        }
        match kobod::app_store::install_onto_using(
            root, &app.name, channel, key, version, &mut fetch,
        ) {
            Ok(()) => staged.apps.push((app.name.clone(), offer.version.clone())),
            Err(error) => staged.missing.push(format!(
                "{} could not be downloaded and checked ({error}), so it was not installed; \
                 install it from the Store",
                offer.title
            )),
        }
    }
    Ok(staged)
}

/// One file a restore writes, and where it comes from on this computer.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Put {
    /// Where it goes, relative to the installation.
    path: String,
    from: PathBuf,
    sha256: String,
    size: u64,
}

/// Everything a restore writes: the files, the folders to make, and the
/// paths that are swapped in whole for what is on the reader.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Writes {
    files: Vec<Put>,
    folders: Vec<String>,
    swaps: Vec<String>,
    /// Store apps already on the reader exactly as the Store has them, so
    /// neither sent nor swapped.
    unchanged: Vec<String>,
}

impl Writes {
    fn bytes(&self) -> u64 {
        self.files.iter().map(|put| put.size).sum()
    }
}

/// What a restore writes, given the files `on_reader` already has: every file
/// of the folders and kept apps the backup holds, and every Store app except
/// one whose files on the reader are already, path for path and byte for
/// byte, the ones the Store sent.
fn writes(
    held: &Held,
    staged: &Staged,
    on_reader: &BTreeMap<String, String>,
) -> Result<Writes, String> {
    let mut swaps: Vec<String> = held
        .restored_folders()
        .into_iter()
        .map(str::to_owned)
        .collect();
    for app in held.kept_apps() {
        let folder = format!("apps/{}", app.name);
        if held.entries.iter().any(|entry| under(&entry.path, &folder))
            || held.folders.iter().any(|listed| under(listed, &folder))
        {
            swaps.push(folder);
        }
    }
    let mut folders: BTreeSet<String> = held
        .folders
        .iter()
        .filter(|listed| swaps.iter().any(|swap| under(listed, swap)))
        .cloned()
        .collect();
    folders.extend(swaps.iter().cloned());
    let mut files: Vec<Put> = held
        .entries
        .iter()
        .filter(|entry| swaps.iter().any(|swap| under(&entry.path, swap)))
        .map(|entry| Put {
            path: entry.path.clone(),
            from: held.folder.join(&entry.path),
            sha256: entry.sha256.clone(),
            size: entry.size,
        })
        .collect();
    let mut unchanged = staged.in_place.clone();
    for (name, _) in &staged.apps {
        let folder = format!("apps/{name}");
        let mut app_folders = Vec::new();
        let mut app_files = Vec::new();
        let mut pending = vec![PathBuf::from(&folder)];
        while let Some(relative) = pending.pop() {
            app_folders.push(backup::slashed(&relative));
            let here = staged.root.join(&relative);
            let listing =
                fs::read_dir(&here).map_err(|error| format!("read {}: {error}", here.display()))?;
            for item in listing {
                let item = item.map_err(|error| format!("read {}: {error}", here.display()))?;
                let inner = relative.join(item.file_name());
                let kind = item
                    .file_type()
                    .map_err(|error| format!("inspect {}: {error}", inner.display()))?;
                if kind.is_dir() {
                    pending.push(inner);
                } else if kind.is_file() {
                    let from = staged.root.join(&inner);
                    let (size, sha256) = backup::digest_of(&from)
                        .map_err(|error| format!("read {}: {error}", from.display()))?;
                    app_files.push(Put {
                        path: backup::slashed(&inner),
                        from,
                        sha256,
                        size,
                    });
                }
            }
        }
        let inside = format!("{folder}/");
        let there: BTreeMap<&str, &str> = on_reader
            .iter()
            .filter(|(path, _)| path.starts_with(&inside))
            .map(|(path, sha256)| (path.as_str(), sha256.as_str()))
            .collect();
        let sent: BTreeMap<&str, &str> = app_files
            .iter()
            .map(|put| (put.path.as_str(), put.sha256.as_str()))
            .collect();
        if !sent.is_empty() && there == sent {
            unchanged.push(name.clone());
            continue;
        }
        folders.extend(app_folders);
        files.extend(app_files);
        swaps.push(folder);
    }
    Ok(Writes {
        files,
        folders: folders.into_iter().collect(),
        swaps,
        unchanged,
    })
}

/// Copies `from` to a new file at `to` and checks what landed.
fn copy_checked(from: &Path, to: &Path, sha256: &str) -> Result<(), String> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    // Copied by hand rather than with `fs::copy`, which on a Mac carries a
    // file's extended attributes and leaves a `._` file beside it on FAT.
    let copied = fs::File::open(from).and_then(|mut source| {
        let mut target = fs::File::create(to)?;
        io::copy(&mut source, &mut target)?;
        target.sync_all()
    });
    copied.map_err(|error| format!("write {}: {error}", to.display()))?;
    match backup::digest_of(to) {
        Ok((_, landed)) if landed == sha256 => Ok(()),
        _ => Err(format!("{} did not land as it was sent", to.display())),
    }
}

fn remove_path(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Whether `folder` holds anything but folders, which is what decides
/// whether what a failed restore set aside may be thrown away.
fn holds_files(folder: &Path) -> bool {
    let Ok(listing) = fs::read_dir(folder) else {
        return false;
    };
    listing.flatten().any(|item| match item.file_type() {
        Ok(kind) => !kind.is_dir() || holds_files(&item.path()),
        Err(_) => true,
    })
}

/// Puts every swapped path back the way it was and says why the restore
/// stopped. What was set aside is removed only once nothing is left in it.
fn undo_volume(installation: &Path, swapped: &[String], why: &str) -> String {
    let old = installation.join(ASIDE);
    for path in swapped.iter().rev() {
        let here = installation.join(path);
        let _ = remove_path(&here);
        let aside = old.join(path);
        if fs::symlink_metadata(&aside).is_ok() {
            let _ = fs::rename(&aside, &here);
        }
    }
    let _ = fs::remove_dir_all(installation.join(STAGE));
    if holds_files(&old) {
        return format!(
            "{why}. The reader was put back as it was, except for what is still in {}.",
            old.display()
        );
    }
    let _ = fs::remove_dir_all(&old);
    format!("{why}. The reader was put back as it was.")
}

/// Puts every folder and file of `writes` into `stage`, each file checked as
/// it lands, and makes the folder what is swapped out will go into.
fn assemble(stage: &Path, old: &Path, writes: &Writes) -> Result<(), String> {
    for folder in &writes.folders {
        fs::create_dir_all(stage.join(folder))
            .map_err(|error| format!("create {folder} on the reader: {error}"))?;
    }
    for put in &writes.files {
        copy_checked(&put.from, &stage.join(&put.path), &put.sha256)?;
    }
    fs::create_dir_all(old).map_err(|error| format!("create {}: {error}", old.display()))
}

/// Writes `writes` into the installation on a mounted reader. Returns how
/// many files read back as restored.
fn apply_on_volume(installation: &Path, writes: &Writes) -> Result<usize, String> {
    let stage = installation.join(STAGE);
    let old = installation.join(ASIDE);
    if old.exists() {
        return Err(leftover(&installation.display().to_string()));
    }
    let _ = fs::remove_dir_all(&stage);
    if let Err(error) = assemble(&stage, &old, writes) {
        let _ = fs::remove_dir_all(&stage);
        let _ = fs::remove_dir_all(&old);
        return Err(format!("{error}. Nothing on the reader was changed."));
    }
    let mut swapped = Vec::new();
    for path in &writes.swaps {
        let here = installation.join(path);
        let parent = Path::new(path).parent().unwrap_or_else(|| Path::new(""));
        if fs::symlink_metadata(&here).is_ok() {
            let aside = old.join(path);
            if let Err(error) =
                fs::create_dir_all(old.join(parent)).and_then(|()| fs::rename(&here, &aside))
            {
                return Err(undo_volume(
                    installation,
                    &swapped,
                    &format!("{path} could not be set aside ({error})"),
                ));
            }
        }
        swapped.push(path.clone());
        if let Err(error) = fs::create_dir_all(installation.join(parent))
            .and_then(|()| fs::rename(stage.join(path), &here))
        {
            return Err(undo_volume(
                installation,
                &swapped,
                &format!("{path} could not be put in place ({error})"),
            ));
        }
    }
    for put in &writes.files {
        let landed = backup::digest_of(&installation.join(&put.path))
            .is_ok_and(|(size, sha256)| size == put.size && sha256 == put.sha256);
        if !landed {
            return Err(undo_volume(
                installation,
                &swapped,
                &format!("{} did not read back as it was restored", put.path),
            ));
        }
    }
    let _ = fs::remove_dir_all(&old);
    let _ = fs::remove_dir_all(&stage);
    Ok(writes.files.len())
}

/// The start of the reader's script: refusals first, then the functions the
/// rest of it calls. `root` is the installation, given so a test can run the
/// script against a folder of its own.
///
/// The script arrives on the shell's input, so a dropped connection would
/// otherwise stop it wherever it had got to, and partway through the swaps
/// that leaves some folders restored and some not. The swaps and read-backs
/// travel as one function the shell has read whole before it starts any of
/// them, and ignoring the hang-up and the broken pipe lets it finish that
/// function once started, even with nobody left to hear how it went.
fn script_opening(root: &str, needed_kilobytes: u64) -> String {
    format!(
        "set -u\n\
         trap '' HUP PIPE\n\
         root={root}\n\
         stage=\"$root/{STAGE}\"\n\
         old=\"$root/{ASIDE}\"\n\
         cd \"$root\" 2>/dev/null || {{ echo 'kobo-restore: no-cobalt' >&2; exit 3; }}\n\
         if pidof kobod >/dev/null 2>&1; then echo 'kobo-restore: running' >&2; exit 5; fi\n\
         if [ -e \"$old\" ]; then echo 'kobo-restore: leftover' >&2; exit 4; fi\n\
         free=$(df -Pk \"$root\" 2>/dev/null | awk 'END {{ print $4 }}')\n\
         case \"$free\" in ''|*[!0-9]*) free='' ;; esac\n\
         if [ -n \"$free\" ] && [ \"$free\" -lt {needed_kilobytes} ]; then echo \"kobo-restore: full=$free\" >&2; exit 7; fi\n\
         fail() {{ echo \"kobo-restore: $1. Nothing on the reader was changed.\" >&2; rm -rf \"$stage\"; exit 8; }}\n\
         check() {{ got=$(sha256sum \"$partial\" | cut -d' ' -f1); [ \"$got\" = \"$1\" ] || fail \"${{partial#$stage/}} arrived damaged\"; }}\n\
         undo() {{\n\
         echo \"kobo-restore: $1\" >&2\n\
         if [ -f \"$old/.swapped\" ]; then\n\
         while IFS= read -r item; do\n\
         rm -rf \"$root/$item\"\n\
         if [ -e \"$old/$item\" ]; then mv \"$old/$item\" \"$root/$item\"; fi\n\
         done < \"$old/.swapped\"\n\
         fi\n\
         rm -rf \"$stage\"\n\
         if [ -z \"$(find \"$old\" ! -type d ! -path \"$old/.swapped\" 2>/dev/null | head -n 1)\" ]; then rm -rf \"$old\"; else echo 'kobo-restore: aside' >&2; fi\n\
         sync\n\
         exit 9\n\
         }}\n\
         swap() {{\n\
         parent=$(dirname \"$1\")\n\
         if [ -e \"$root/$1\" ] || [ -L \"$root/$1\" ]; then\n\
         mkdir -p \"$old/$parent\" && mv \"$root/$1\" \"$old/$1\" || undo \"$1 could not be set aside\"\n\
         fi\n\
         printf '%s\\n' \"$1\" >> \"$old/.swapped\" || undo \"$1 could not be noted\"\n\
         mkdir -p \"$root/$parent\" && mv \"$stage/$1\" \"$root/$1\" || undo \"$1 could not be put in place\"\n\
         }}\n\
         count=0\n\
         sum() {{ got=$(sha256sum \"$root/$2\" | cut -d' ' -f1); [ \"$got\" = \"$1\" ] || undo \"$2 did not read back as it was restored\"; count=$((count + 1)); }}\n\
         rm -rf \"$stage\"\n\
         mkdir -p \"$stage\" || fail 'a folder could not be made on the reader'\n"
    )
}

/// Fills `buffer` from `source` as far as it will go, short only at the end.
fn fill(source: &mut impl Read, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match source.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

/// Writes the whole restore to the reader's shell: every folder and file
/// into the stage, each file checked as it lands, then the swaps, then every
/// file read back where it now lives.
///
/// Files travel as base64 in slices, as a sent book does, and each is read
/// from this computer a slice at a time, so nothing large is ever held in
/// memory on either side.
fn feed_script(
    shell: &mut dyn Write,
    root: &str,
    writes: &Writes,
    needed_kilobytes: u64,
) -> io::Result<()> {
    shell.write_all(script_opening(root, needed_kilobytes).as_bytes())?;
    for folder in &writes.folders {
        writeln!(
            shell,
            "mkdir -p \"$stage\"/{} || fail 'a folder could not be made on the reader'",
            backup::shell_word(folder)
        )?;
    }
    let mut buffer = vec![0_u8; crate::UPLOAD_SLICE];
    for put in &writes.files {
        writeln!(
            shell,
            "partial=\"$stage\"/{}",
            backup::shell_word(&put.path)
        )?;
        writeln!(
            shell,
            ": > \"$partial\" || fail 'a file could not be written on the reader'"
        )?;
        let mut source = fs::File::open(&put.from)?;
        loop {
            let filled = fill(&mut source, &mut buffer)?;
            if filled == 0 {
                break;
            }
            crate::append_in_slices(shell, &buffer[..filled])?;
            if filled < buffer.len() {
                break;
            }
        }
        writeln!(shell, "check {}", put.sha256)?;
    }
    // The shell runs each line as it arrives, so swaps sent as lines of their
    // own would start while the rest were still on the way, and a connection
    // lost after the first would leave one folder restored and the others
    // not. Sent as one function, nothing of it runs until the shell has read
    // its closing brace, and the line that calls it comes after that: input
    // that ends anywhere short of the call leaves the reader as it was.
    writeln!(shell, "commit() {{")?;
    writeln!(
        shell,
        "mkdir -p \"$old\" && : > \"$old/.swapped\" || fail 'a folder could not be made on the reader'"
    )?;
    for path in &writes.swaps {
        writeln!(shell, "swap {}", backup::shell_word(path))?;
    }
    writeln!(shell, "sync")?;
    for put in &writes.files {
        writeln!(
            shell,
            "sum {} {}",
            put.sha256,
            backup::shell_word(&put.path)
        )?;
    }
    shell.write_all(
        b"rm -rf \"$old\" \"$stage\"\nsync\necho \"kobo-restore: verified $count\"\n}\ncommit\n",
    )
}

/// Room the stage needs on the reader, with a megabyte to spare.
fn needed_kilobytes(writes: &Writes) -> u64 {
    writes.bytes().div_ceil(1024) + 1024
}

/// How long a restore over Wi-Fi may take: a couple of minutes to settle,
/// and the time its size needs at the slowest speed worth waiting for once
/// base64 has made it a third larger.
fn patience(writes: &Writes) -> Duration {
    const SLOWEST: u64 = 50_000;
    Duration::from_secs(120 + writes.bytes().saturating_mul(4) / 3 / SLOWEST)
}

fn apply_over_ssh(address: &str, writes: &Writes) -> Result<usize, String> {
    let root = format!("/mnt/onboard/{}", setup::INSTALL_FOLDER);
    let needed = needed_kilobytes(writes);
    let owned = writes.clone();
    let output = crate::run_remote_shell_fed(
        &format!("root@{address}"),
        move |shell| feed_script(shell, &root, &owned, needed),
        patience(writes),
    )?;
    let said = String::from_utf8_lossy(&output.stderr);
    if let Some(refused) = refusal(&said, address) {
        return Err(refused);
    }
    let verified = String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("kobo-restore: verified "))
        .and_then(|count| count.trim().parse::<usize>().ok());
    match verified {
        Some(count) if output.status.success() && count == writes.files.len() => Ok(count),
        _ => {
            let why: Vec<&str> = said
                .lines()
                .filter_map(|line| line.strip_prefix("kobo-restore: "))
                .collect();
            let why = if why.is_empty() {
                format!("the reader stopped before the end ({})", output.status)
            } else {
                why.join(" ")
            };
            Err(if said.contains("kobo-restore: aside") {
                format!(
                    "The restore did not complete: {why}. Some of what it set aside is still \
                     in .adds/cobalt/{ASIDE} on the reader."
                )
            } else {
                format!("The restore did not complete: {why}")
            })
        }
    }
}

/// Everything a confirmed restore does, in order: the Store apps downloaded
/// and checked here, the reader backed up as it is now, then the writes.
/// Nothing on the reader changes until the first two have succeeded.
fn carry_out(
    held: &Held,
    reader: &Reader,
    first: Option<&Path>,
    source: &backup::Source,
    place: &str,
    key: &Ed25519PublicKey,
    scratch: &Path,
) -> Result<(usize, Staged, Vec<String>), String> {
    let store = held.store_apps().len();
    if store > 0 {
        crate::console::Console::progress(&format!(
            "checking {store} {} against the {} Store",
            if store == 1 { "app" } else { "apps" },
            channel_name(reader.channel)
        ));
    }
    let staged = stage(
        held,
        &reader.version,
        reader.channel,
        key,
        crate::apps::usb::published,
        scratch,
        &reader.apps,
    )?;
    if let Some(first) = first {
        crate::console::Console::progress(&format!(
            "backing up the reader at {place} as it is now"
        ));
        let copied = match source {
            backup::Source::Volume(mounted) => backup::from_volume(&mounted.volume, first),
            backup::Source::Remote { address, .. } => {
                backup::over_ssh(&format!("root@{address}"), first)
            }
        }
        .map_err(|error| {
            format!(
                "The backup of the reader as it is now did not complete, so nothing was \
                 changed: {error}"
            )
        })?;
        println!("{}", copied.describe());
    }
    let writes = writes(held, &staged, &reader.apps)?;
    crate::console::Console::progress(&format!(
        "writing {} to the reader at {place}",
        backup::size_text(writes.bytes())
    ));
    let count = match source {
        backup::Source::Volume(mounted) => {
            apply_on_volume(&mounted.volume.join(setup::INSTALL_FOLDER), &writes)?
        }
        backup::Source::Remote { address, .. } => apply_over_ssh(address, &writes)?,
    };
    Ok((count, staged, writes.unchanged))
}

/// `kobo restore`.
///
/// # Errors
///
/// For a command line it cannot read, a reader or backup it cannot find, a
/// backup that does not check out, a backup of the reader that did not
/// complete, or a restore that did not complete.
#[allow(clippy::too_many_lines)]
pub fn command(arguments: &[String]) -> Result<(), String> {
    if crate::wants_help(arguments) {
        return crate::print_command_help(USAGE);
    }
    let (target, rest) = crate::targets::TargetArgs::parse(arguments)?;
    let mut volume = None;
    let mut from = None;
    let mut dry_run = false;
    let mut yes = false;
    let mut no_backup = false;
    let mut non_interactive = false;
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--volume" if volume.is_none() => {
                volume =
                    Some(PathBuf::from(words.next().ok_or_else(|| {
                        crate::console::usage("--volume takes a path")
                    })?));
            }
            "--from" if from.is_none() => {
                from = Some(PathBuf::from(words.next().ok_or_else(|| {
                    crate::console::usage("--from takes a backup folder")
                })?));
            }
            "--dry-run" => dry_run = true,
            "--yes" => yes = true,
            "--no-backup" => no_backup = true,
            "--non-interactive" => non_interactive = true,
            _ => return Err(crate::console::usage(USAGE)),
        }
    }
    if non_interactive && !yes && !dry_run {
        return Err(crate::console::usage(
            "--non-interactive requires --yes for any change",
        ));
    }
    let source = backup::reader_source(&target, volume.as_deref())?;
    let (serial, place) = match &source {
        backup::Source::Volume(reader) => {
            (reader.serial.clone(), reader.volume.display().to_string())
        }
        backup::Source::Remote { address, serial } => (serial.clone(), address.clone()),
    };
    let root = backup::root()?;
    let folder = match from {
        Some(folder) => folder,
        None => {
            backup::latest(&root, &serial)
                .ok_or_else(|| {
                    format!(
                        "There is no backup of this reader ({serial}) on this computer. Make one \
                         with kobo backup, or name one with --from DIR."
                    )
                })?
                .folder
        }
    };
    let held = hold(&folder)?;
    println!(
        "Checked the backup taken at {} in {}: every file is as it was backed up.",
        held.taken,
        folder.display()
    );
    let reader = match &source {
        backup::Source::Volume(mounted) => probe_volume(&mounted.volume)?,
        backup::Source::Remote { address, .. } => probe_over_ssh(address)?,
    };
    let first =
        (!no_backup && reader.has_data).then(|| backup::destination(&root, &serial, backup::now()));
    println!("\nRestore {}:", if dry_run { "would" } else { "will" });
    for (index, line) in plan_lines(&held, first.as_deref(), reader.channel)
        .iter()
        .enumerate()
    {
        println!("  {}. {}", index + 1, crate::plan_step(line));
    }
    if dry_run {
        return Ok(());
    }
    if !yes {
        if non_interactive {
            return Err(crate::console::usage(
                "noninteractive restore was not explicitly confirmed with --yes",
            ));
        }
        if !crate::ask_on_terminal()? {
            println!("Declined; nothing was changed.");
            return Ok(());
        }
    }
    let key = crate::apps::usb::release_key()?;
    let scratch = std::env::temp_dir().join(format!(
        "kobo-restore-{}-{}",
        std::process::id(),
        backup::now()
    ));
    let _ = fs::remove_dir_all(&scratch);
    let finished = carry_out(
        &held,
        &reader,
        first.as_deref(),
        &source,
        &place,
        &key,
        &scratch,
    );
    let _ = fs::remove_dir_all(&scratch);
    let (count, staged, unchanged) = finished?;
    for missing in &staged.missing {
        println!("note: {missing}");
    }
    // Apps downloaded and then found identical on the reader were not
    // installed either.
    let installed = staged.apps.len() + staged.in_place.len() - unchanged.len();
    if installed > 0 {
        println!(
            "Installed {installed} {} again from the Store.",
            if installed == 1 { "app" } else { "apps" }
        );
    }
    if !unchanged.is_empty() {
        println!(
            "Left {} {} as {}: the reader already had {} exactly as the Store has {}.",
            unchanged.len(),
            if unchanged.len() == 1 { "app" } else { "apps" },
            if unchanged.len() == 1 {
                "it was"
            } else {
                "they were"
            },
            if unchanged.len() == 1 { "it" } else { "them" },
            if unchanged.len() == 1 { "it" } else { "them" }
        );
    }
    println!(
        "Restored {count} {} from the backup taken at {}, and read each one back on the reader.",
        if count == 1 { "file" } else { "files" },
        held.taken
    );
    if matches!(source, backup::Source::Volume(_)) {
        println!("Eject the reader before unplugging it.");
    }
    Ok(())
}

#[cfg(test)]
#[path = "restore_tests.rs"]
mod tests;
