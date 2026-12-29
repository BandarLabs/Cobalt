//! A copy of the owner's Cobalt data on this computer.
//!
//! Everything an owner puts on a reader through Cobalt lives in a handful of
//! folders inside the installation: what apps saved, the keys and accounts
//! they were given, dictionaries, Sync's folders. Updates and setup carry
//! those folders forward, and nothing in Cobalt deletes them, but a reader
//! can still be dropped, reset or wiped by a firmware recovery. So the owner
//! can keep a copy here, and setup and repair take one before they change
//! anything.
//!
//! A backup is only ever read from the reader. Each one goes into a folder of
//! its own, named for the reader's serial and the moment it was taken, with
//! a manifest of every file's size and SHA-256 digest. The copy is read back
//! against that manifest before it is called done, and no backup is ever
//! deleted or overwritten by this command.
//!
//! An app's program is not the owner's data. When the reader's own signed
//! Store catalog publishes exactly the build that is installed, its program
//! is left out and `kobo restore` downloads it again; that is most of what a
//! reader holds, and the Store keeps every build it offers. An app the
//! catalog does not vouch for, one the owner installed themselves among them,
//! is copied whole, because nothing else could put it back. The copy each app
//! keeps from before its last update is left out too. What was decided for
//! each app is written beside the manifest, so a restore never has to guess.
//!
//! One kind of key is left out. What keeps somebody signed in to sites is
//! sealed on the reader's own partition, and its key is on the card so that
//! removing Cobalt removes it. A copy of that key would undo the point of
//! keeping the two apart, and a restored reader asks to sign in again.
//!
//! A backup holds the keys and accounts the owner gave their apps, so every
//! folder of it is readable by this computer's user alone, and every file.

use std::fmt::Write as _;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use std::collections::{BTreeMap, BTreeSet};

use kobo_app_store::{DetachedSignature, Ed25519PublicKey};
use ring::digest;
use serde_json::Value;

use crate::setup::{self, OWNER_FOLDERS};

/// The manifest each backup holds: one `sha256<TAB>size<TAB>path` line per
/// file, then one `-<TAB>dir<TAB>path` line per folder, each part sorted by
/// path. Folders are listed so a restore can put back the empty ones too, a
/// fresh reader's `dictionaries` and `sync` among them. A folder line has no
/// size, so a `kobo` from before folders were listed skips it rather than
/// counting it as a file.
pub const MANIFEST: &str = "manifest.tsv";

/// What the backup did with each app folder: one
/// `name<TAB>version<TAB>binary_sha256<TAB>store|kept` line per folder.
/// `store` means the program was left for the Store to send again; `kept`
/// means the folder is in the backup whole. Backups from before this file
/// have every app folder whole, and a restore reads them that way.
pub const APPS_LIST: &str = "apps.tsv";

/// The usage, with each choice explained.
pub const USAGE: &str = concat!(
    "usage: kobo backup [--device IP | --reader NAME | --volume PATH] [--out DIR]\n",
    "       kobo backup last [--json] [--device IP | --reader NAME | --volume PATH]\n",
    "\n",
    "Copies your Cobalt data off the reader to this computer: what apps saved,\n",
    "their keys and accounts, dictionaries and Sync's folders. Programs the\n",
    "Store publishes are left out, because kobo restore downloads them again;\n",
    "apps you installed yourself are copied whole. Each backup gets a folder of\n",
    "its own, readable only by you, with a manifest of every file, is checked\n",
    "against it after copying, and is never deleted. Nothing on the reader\n",
    "changes except a notice there saying the backup was made.\n",
    "Copy the Books and Articles folders on the Kobo drive separately.\n",
    "\n",
    "  --volume PATH  A reader plugged in over USB, mounted at PATH\n",
    "  --device IP    A reader on Wi-Fi at this address, over SSH\n",
    "  --reader NAME  A reader saved on this computer, over SSH\n",
    "  --out DIR      Where to put the backup folder, instead of\n",
    "                 ~/.local/share/kobo/backups/SERIAL/. Choose a disk that\n",
    "                 keeps file permissions, or the backup cannot be private.\n",
    "\n",
    "kobo backup last says when the newest backup of the reader was taken, how\n",
    "big it is and where it is. It reads this computer only; a saved reader need\n",
    "not be awake.\n",
    "\n",
    "With no reader named, it uses the one plugged in over USB, and otherwise the\n",
    "reader kobo setup saved."
);

/// What a finished backup holds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Backup {
    /// The folder the copy is in.
    pub folder: PathBuf,
    /// How many files it holds.
    pub files: usize,
    /// How many bytes they come to.
    pub bytes: u64,
    /// Said beside the result: links that were not followed, or a reader that
    /// changed while it was being copied.
    pub notes: Vec<String>,
}

impl Backup {
    /// The line that ends a backup, which the window reads its result from.
    #[must_use]
    pub fn describe(&self) -> String {
        format!(
            "Backed up {} ({} {}) to {}",
            size_text(self.bytes),
            self.files,
            if self.files == 1 { "file" } else { "files" },
            self.folder.display()
        )
    }
}

/// The most recent backup of one reader, as the window shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Latest {
    pub folder: PathBuf,
    /// When it was taken, as `2026-12-03T09:15:00Z`.
    pub taken: String,
    pub bytes: u64,
}

/// One app folder on the reader and what the backup did with it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AppChoice {
    /// The folder's name under `apps`, which is the app's id.
    pub(crate) name: String,
    /// From its manifest, or `-` when it has none that reads.
    pub(crate) version: String,
    pub(crate) binary_sha256: String,
    /// The Store publishes exactly this build, so its program was left out.
    pub(crate) store: bool,
}

/// Where backups are kept: `kobo/backups` in the same data folder the
/// installer keeps this computer's Cobalt release in.
///
/// # Errors
///
/// When there is no home folder to put it under.
pub fn root() -> Result<PathBuf, String> {
    let home = kobo_abi::home_directory().ok_or("HOME is not set")?;
    let data = std::env::var_os("XDG_DATA_HOME")
        .map_or_else(|| Path::new(&home).join(".local/share"), PathBuf::from);
    Ok(data.join("kobo").join("backups"))
}

/// The folder every backup of `serial` goes into.
#[must_use]
pub fn reader_folder(root: &Path, serial: &str) -> PathBuf {
    root.join(label(serial))
}

/// The folder a backup of `serial` taken at `seconds` goes into.
///
/// Named by serial rather than by the name the owner gave the reader, because
/// a name can be changed or given to another reader and a serial cannot.
#[must_use]
pub fn destination(root: &Path, serial: &str, seconds: u64) -> PathBuf {
    reader_folder(root, serial).join(stamp(seconds))
}

/// A serial as a folder name: anything but letters, digits, dots, dashes and
/// underscores becomes a dash, so no serial can name a path elsewhere.
fn label(serial: &str) -> String {
    let cleaned: String = serial
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
                character
            } else {
                '-'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches('.').to_owned();
    if cleaned.is_empty() {
        "reader".to_owned()
    } else {
        cleaned
    }
}

/// `seconds` since the epoch as `20261203T091500Z`, which sorts in time order.
fn stamp(seconds: u64) -> String {
    let (year, month, day, hour, minute, second) = civil(seconds);
    format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z")
}

/// A folder name from [`stamp`] read back as `2026-12-03T09:15:00Z`.
pub(crate) fn taken(name: &str) -> Option<String> {
    let bytes = name.as_bytes();
    let digits = |range: std::ops::Range<usize>| {
        bytes
            .get(range.clone())
            .filter(|part| part.iter().all(u8::is_ascii_digit))
            .map(|_| &name[range])
    };
    if bytes.len() != 16 || bytes[8] != b'T' || bytes[15] != b'Z' {
        return None;
    }
    Some(format!(
        "{}-{}-{}T{}:{}:{}Z",
        digits(0..4)?,
        digits(4..6)?,
        digits(6..8)?,
        digits(9..11)?,
        digits(11..13)?,
        digits(13..15)?
    ))
}

/// Seconds since the epoch as a UTC calendar date and time.
fn civil(seconds: u64) -> (u64, u64, u64, u64, u64, u64) {
    let days = seconds / 86_400;
    let rest = seconds % 86_400;
    // Days to a civil date, after Howard Hinnant's algorithm, shifted so the
    // year starts in March and leap days fall at its end.
    let shifted = days + 719_468;
    let era = shifted / 146_097;
    let day_of_era = shifted % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    (year, month, day, rest / 3600, rest % 3600 / 60, rest % 60)
}

pub(crate) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// A size the way a person reads one.
#[must_use]
pub fn size_text(bytes: u64) -> String {
    const MEGABYTE: u64 = 1_000_000;
    if bytes < 1000 {
        return format!("{bytes} bytes");
    }
    if bytes < MEGABYTE {
        return format!("{} kB", bytes.div_ceil(1000));
    }
    let tenths = (bytes + MEGABYTE / 20) / (MEGABYTE / 10);
    format!("{}.{} MB", tenths / 10, tenths % 10)
}

/// How often a long copy says how far it has got.
///
/// Often enough that a copy over Wi-Fi, which takes minutes, is never quiet
/// for long, and rarely enough that the lines can still be read.
const PROGRESS_EVERY: Duration = Duration::from_secs(2);

/// How far a copy has got, said every [`PROGRESS_EVERY`] on standard error.
///
/// The total is shared because over SSH it arrives on the reader's error
/// stream, read on another thread, while the copy is already running. Zero
/// means not known, and then only what has been copied is said.
struct Progress {
    total: Arc<AtomicU64>,
    copied: u64,
    said: Instant,
}

impl Progress {
    fn new(total: Arc<AtomicU64>) -> Self {
        Self {
            total,
            copied: 0,
            said: Instant::now(),
        }
    }

    fn add(&mut self, bytes: u64) {
        self.copied += bytes;
        if self.said.elapsed() >= PROGRESS_EVERY {
            self.said = Instant::now();
            crate::console::Console::progress(&progress_line(
                self.copied,
                self.total.load(Ordering::Relaxed),
            ));
        }
    }
}

/// One progress line. The window reads these to fill its progress bar, so
/// the shape is kept: `copied SIZE`, then ` of SIZE` when the total is
/// known. A total the reader rounded up to whole blocks can fall short of
/// the copy near its end; the copied size is never shown above it then,
/// because a bar past full reads as a fault.
fn progress_line(copied: u64, total: u64) -> String {
    if total == 0 {
        format!("copied {}", size_text(copied))
    } else {
        format!(
            "copied {} of {}",
            size_text(copied.min(total)),
            size_text(total)
        )
    }
}

/// Whether a mounted reader has anything of the owner's to copy.
#[must_use]
pub fn volume_has_owner_data(volume: &Path) -> bool {
    let installation = volume.join(setup::INSTALL_FOLDER);
    OWNER_FOLDERS.iter().any(|folder| {
        fs::symlink_metadata(installation.join(folder)).is_ok_and(|meta| meta.is_dir())
    })
}

/// The newest backup of `serial` under `root`, when there is one.
///
/// Only folders with a manifest count: a copy that stopped before its
/// manifest was written is not a backup anyone should be pointed at.
#[must_use]
pub fn latest(root: &Path, serial: &str) -> Option<Latest> {
    let reader = reader_folder(root, serial);
    let mut found: Vec<(String, PathBuf)> = fs::read_dir(&reader)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let when = taken(&name)?;
            let folder = entry.path();
            folder.join(MANIFEST).is_file().then_some((when, folder))
        })
        .collect();
    found.sort();
    let (taken, folder) = found.pop()?;
    // A manifest that does not read still names the newest backup, with no
    // size known. Passed over, a restore would quietly put back an older
    // backup than the owner expects; named, the restore says why it refuses.
    let bytes = fs::read_to_string(folder.join(MANIFEST))
        .ok()
        .and_then(|text| parse_manifest(&text).ok())
        .map_or(0, |entries| entries.iter().map(|entry| entry.size).sum());
    Some(Latest {
        folder,
        taken,
        bytes,
    })
}

/// One file in a backup, as the manifest lists it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Entry {
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) sha256: String,
}

fn manifest_text(entries: &[Entry], folders: &[String]) -> String {
    let mut text = String::new();
    for entry in entries {
        let _ = writeln!(text, "{}\t{}\t{}", entry.sha256, entry.size, entry.path);
    }
    for folder in folders {
        let _ = writeln!(text, "-\tdir\t{folder}");
    }
    text
}

/// The folders a manifest lists. A manifest from before folders were listed
/// has none, and its folders are still those its files are in.
pub(crate) fn parse_folders(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.strip_prefix("-\tdir\t"))
        .map(str::to_owned)
        .collect()
}

/// Every folder a backup holds: those named, and every folder above each one
/// and above each file, so nothing a restore needs is left to inference.
fn every_folder(entries: &[Entry], named: Vec<String>) -> Vec<String> {
    let mut folders: std::collections::BTreeSet<String> = named.into_iter().collect();
    let parents = entries.iter().filter_map(|entry| {
        entry
            .path
            .rsplit_once('/')
            .map(|(parent, _)| parent.to_owned())
    });
    for start in folders.clone().into_iter().chain(parents) {
        let mut path = start.as_str();
        loop {
            folders.insert(path.to_owned());
            match path.rsplit_once('/') {
                Some((parent, _)) => path = parent,
                None => break,
            }
        }
    }
    folders.into_iter().collect()
}

/// The files a manifest lists.
///
/// Every line must be a file or a folder line, and anything else stops the
/// read. A file line passed over is a file a restore never checks and never
/// puts back, while the folder it was in is still swapped for the backup's:
/// a damaged size once let a restore empty a folder on the reader and then
/// say that every file was read back.
///
/// # Errors
///
/// For a line that is neither, with its number and what it says.
pub(crate) fn parse_manifest(text: &str) -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.is_empty() || line.starts_with("-\tdir\t") {
            continue;
        }
        let mut fields = line.splitn(3, '\t');
        let sha256 = fields.next().filter(|digest| {
            digest.len() == 64
                && digest
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        });
        let size = fields
            .next()
            .filter(|size| size.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|size| size.parse::<u64>().ok());
        let path = fields.next().filter(|path| !path.is_empty());
        let (Some(sha256), Some(size), Some(path)) = (sha256, size, path) else {
            return Err(format!("line {} cannot be read: {line:?}", index + 1));
        };
        entries.push(Entry {
            path: path.to_owned(),
            size,
            sha256: sha256.to_owned(),
        });
    }
    Ok(entries)
}

/// A path inside the backup, accepted only when every part of it is a plain
/// name and the first is an owner folder. Anything else a reader sent is
/// refused rather than written somewhere it was never meant to go.
pub(crate) fn owner_path(path: &str) -> Option<PathBuf> {
    let trimmed = path.trim_start_matches("./").trim_end_matches('/');
    let relative = Path::new(trimmed);
    let mut parts = relative.components();
    let first = match parts.next()? {
        Component::Normal(name) => name.to_str()?,
        _ => return None,
    };
    if !OWNER_FOLDERS.contains(&first) {
        return None;
    }
    parts
        .all(|part| matches!(part, Component::Normal(_)))
        .then(|| relative.to_owned())
}

/// Writes `from` to a new file at `to`, returning its size and digest.
fn write_new(
    to: &Path,
    from: &mut impl Read,
    progress: &mut Progress,
) -> io::Result<(u64, String)> {
    if let Some(parent) = to.parent() {
        private_folders(parent)?;
    }
    let mut file = private_file(to)?;
    let mut context = digest::Context::new(&digest::SHA256);
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut size = 0_u64;
    loop {
        let read = from.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        context.update(&buffer[..read]);
        file.write_all(&buffer[..read])?;
        size += read as u64;
        progress.add(read as u64);
    }
    file.sync_all()?;
    Ok((size, hex(context.finish().as_ref())))
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

pub(crate) fn digest_of(path: &Path) -> io::Result<(u64, String)> {
    let mut file = fs::File::open(path)?;
    let mut context = digest::Context::new(&digest::SHA256);
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut size = 0_u64;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        context.update(&buffer[..read]);
        size += read as u64;
    }
    Ok((size, hex(context.finish().as_ref())))
}

/// Publish the manifest only after every folder and file has been checked.
/// Its presence tells `latest` that this copy is complete.
fn seal(
    folder: &Path,
    mut entries: Vec<Entry>,
    named: Vec<String>,
    notes: Vec<String>,
) -> Result<Backup, String> {
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    let folders = every_folder(&entries, named);
    for listed in &folders {
        let path = folder.join(listed);
        if !fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
            return Err(format!(
                "{} is missing from the copy, so this backup cannot be trusted. \
                 Check the disk and run kobo backup again.",
                path.display()
            ));
        }
    }
    for entry in &entries {
        let path = folder.join(&entry.path);
        let (size, sha256) =
            digest_of(&path).map_err(|error| format!("read back {}: {error}", path.display()))?;
        if size != entry.size || sha256 != entry.sha256 {
            return Err(format!(
                "{} did not read back as it was written, so this backup cannot be trusted. \
                 Check the disk and run kobo backup again.",
                path.display()
            ));
        }
    }
    // The folder is new for this backup. A partial write or a failed sync
    // must leave even a concurrent reader looking at the last good backup.
    let pending = folder.join("manifest.tsv.partial");
    let manifest = folder.join(MANIFEST);
    write_private(&pending, manifest_text(&entries, &folders).as_bytes())
        .and_then(|()| fs::rename(&pending, &manifest))
        .map_err(|error| format!("write {}: {error}", manifest.display()))?;
    Ok(Backup {
        folder: folder.to_owned(),
        files: entries.len(),
        bytes: entries.iter().map(|entry| entry.size).sum(),
        notes,
    })
}

/// Makes `path`, and any folder above it that is missing, readable by this
/// computer's user alone. A backup holds the keys and accounts the owner
/// gave their apps, and another account on this computer has no business
/// reading them.
fn private_folders(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

/// A new file readable and writable by this computer's user alone, for the
/// same reason as [`private_folders`]. It must not exist yet: a backup never
/// writes over a file.
fn private_file(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = private_file(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Makes the backup's own folder, which must not exist yet, readable by this
/// computer's user alone.
pub(crate) fn new_folder(folder: &Path) -> Result<(), String> {
    new_folder_kept_private(folder, keep_private)
}

/// [`new_folder`] with the step that makes the folder private named, so a
/// test can show what happens when that step fails on any computer.
fn new_folder_kept_private(
    folder: &Path,
    private: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    if let Some(parent) = folder.parent() {
        private_folders(parent).map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            format!(
                "{} already exists, and a backup never writes over another one",
                folder.display()
            )
        } else {
            format!("create {}: {error}", folder.display())
        }
    })?;
    // The folder is still empty here, so taking it away again loses nothing,
    // and a backup that cannot be kept private is not made at all: it would
    // hold the keys and accounts the owner gave their apps.
    private(folder).map_err(|why| {
        let _ = fs::remove_dir(folder);
        format!(
            "{} could not be made readable only by you ({why}), so nothing was copied. Put \
             the backup on a disk that keeps file permissions.",
            folder.display()
        )
    })
}

/// On Unix the folder was made with mode 0700, so there is nothing more to do.
#[cfg(not(windows))]
#[allow(clippy::unnecessary_wraps)]
fn keep_private(_folder: &Path) -> Result<(), String> {
    Ok(())
}

/// On Windows a new folder takes its permissions from the one it is in, so a
/// backup put in a shared folder with --out would be readable by everybody
/// who shares it. Its inherited entries are removed and this user alone is
/// given it, and everything later written inside takes that from it.
#[cfg(windows)]
fn keep_private(folder: &Path) -> Result<(), String> {
    let account = windows_account(
        std::env::var("USERDOMAIN").ok().as_deref(),
        std::env::var("USERNAME").ok().as_deref(),
    )
    .ok_or("USERNAME is not set")?;
    // Named by its full path, so a program called icacls in the folder kobo
    // was started from is never the one run.
    let program = std::env::var_os("SystemRoot").map_or_else(
        || PathBuf::from("icacls.exe"),
        |root| PathBuf::from(root).join("System32").join("icacls.exe"),
    );
    let output = std::process::Command::new(&program)
        .args(private_acl_arguments(folder, &account))
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("run {}: {error}", program.display()))?;
    if output.status.success() {
        Ok(())
    } else {
        let said = String::from_utf8_lossy(&output.stdout);
        let said = said.trim();
        Err(if said.is_empty() {
            format!("icacls ended with {}", output.status)
        } else {
            said.to_owned()
        })
    }
}

/// The account a Windows backup folder is given to, as icacls names it:
/// `DOMAIN\user`, or the bare user name when no domain is set.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_account(domain: Option<&str>, user: Option<&str>) -> Option<String> {
    let user = user.filter(|user| !user.trim().is_empty())?;
    Some(match domain.filter(|domain| !domain.trim().is_empty()) {
        Some(domain) => format!("{domain}\\{user}"),
        None => user.to_owned(),
    })
}

/// What icacls is given to make `folder` private to `account`: the entries
/// it took from the folder above are removed, and the account is given full
/// control, passed on to every file and folder made inside it later.
#[cfg_attr(not(windows), allow(dead_code))]
fn private_acl_arguments(folder: &Path, account: &str) -> Vec<std::ffi::OsString> {
    vec![
        folder.as_os_str().to_owned(),
        "/inheritance:r".into(),
        "/grant:r".into(),
        format!("{account}:(OI)(CI)F").into(),
    ]
}

/// Copies the owner folders of a reader plugged in over USB into `folder`.
///
/// # Errors
///
/// When the reader has no Cobalt data, a file cannot be read or written, or
/// the copy does not read back as written.
pub fn from_volume(volume: &Path, folder: &Path) -> Result<Backup, String> {
    from_volume_using(volume, folder, &crate::apps::usb::release_key()?)
}

/// [`from_volume`] with the key the reader's catalogs are checked against
/// named, so a test can sign its own.
pub(crate) fn from_volume_using(
    volume: &Path,
    folder: &Path,
    key: &Ed25519PublicKey,
) -> Result<Backup, String> {
    if !volume_has_owner_data(volume) {
        return Err(format!(
            "{} has no Cobalt data to back up",
            volume.join(setup::INSTALL_FOLDER).display()
        ));
    }
    new_folder(folder)?;
    let installation = volume.join(setup::INSTALL_FOLDER);
    let listing = list_apps_on_volume(&installation);
    let choices = choose_apps(&listing, key);
    let skip = left_out(&listing, &choices);
    let mut progress = Progress::new(Arc::new(AtomicU64::new(owner_bytes(&installation, &skip))));
    let mut entries = Vec::new();
    let mut folders = Vec::new();
    let mut links = Vec::new();
    for owner in OWNER_FOLDERS {
        let start = installation.join(owner);
        if !fs::symlink_metadata(&start).is_ok_and(|meta| meta.is_dir()) {
            continue;
        }
        let mut pending = vec![PathBuf::from(owner)];
        while let Some(relative) = pending.pop() {
            let here = installation.join(&relative);
            let listing =
                fs::read_dir(&here).map_err(|error| format!("read {}: {error}", here.display()))?;
            private_folders(&folder.join(&relative))
                .map_err(|error| format!("create {}: {error}", relative.display()))?;
            folders.push(slashed(&relative));
            for item in listing {
                let item = item.map_err(|error| format!("read {}: {error}", here.display()))?;
                let inner = relative.join(item.file_name());
                if skip.contains(&slashed(&inner)) || kobo_policy::private::is_mark(&inner) {
                    continue;
                }
                let kind = item
                    .file_type()
                    .map_err(|error| format!("inspect {}: {error}", inner.display()))?;
                if kind.is_symlink() {
                    links.push(inner.to_string_lossy().into_owned());
                } else if kind.is_dir() {
                    pending.push(inner);
                } else if kind.is_file() {
                    let source = installation.join(&inner);
                    let mut reader = fs::File::open(&source)
                        .map_err(|error| format!("read {}: {error}", source.display()))?;
                    let (size, sha256) =
                        write_new(&folder.join(&inner), &mut reader, &mut progress)
                            .map_err(|error| format!("copy {}: {error}", inner.display()))?;
                    entries.push(Entry {
                        path: slashed(&inner),
                        size,
                        sha256,
                    });
                }
            }
        }
    }
    write_apps_list(folder, &choices)?;
    let mut notes = links_note(&links);
    notes.extend(programs_note(&choices));
    seal(folder, entries, folders, notes)
}

/// How many bytes the owner folders of an installation hold, less what
/// `skip` leaves out, for the progress total. Read from file sizes alone,
/// which is quick next to the copy; anything unreadable counts as nothing
/// and the copy says why.
fn owner_bytes(installation: &Path, skip: &BTreeSet<String>) -> u64 {
    let mut total = 0;
    let mut pending: Vec<PathBuf> = OWNER_FOLDERS.iter().map(PathBuf::from).collect();
    while let Some(relative) = pending.pop() {
        let Ok(listing) = fs::read_dir(installation.join(&relative)) else {
            continue;
        };
        for item in listing.flatten() {
            let inner = relative.join(item.file_name());
            if skip.contains(&slashed(&inner)) || kobo_policy::private::is_mark(&inner) {
                continue;
            }
            match item.file_type() {
                Ok(kind) if kind.is_dir() => pending.push(inner),
                Ok(kind) if kind.is_file() => {
                    total += item.metadata().map_or(0, |meta| meta.len());
                }
                _ => {}
            }
        }
    }
    total
}

/// The app folders on a reader, as far as deciding what to copy needs:
/// every entry under `apps`, what each folder holds, each folder's
/// manifest, and the catalogs the reader's Store has cached.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct AppsListing {
    /// Folders under `apps`, each with the names inside it.
    folders: BTreeMap<String, Vec<String>>,
    /// Anything else under `apps`, files and links, which is copied as it is.
    others: Vec<String>,
    /// Each folder's `manifest.json`, by folder name.
    manifests: BTreeMap<String, Vec<u8>>,
    /// Each cached catalog with its detached signature.
    catalogs: Vec<(Vec<u8>, Vec<u8>)>,
}

/// The largest manifest or catalog read to decide. A catalog is tens of
/// kilobytes; anything bigger is not one, and only costs its app a whole copy.
const LISTED_FILE_LIMIT: u64 = 4 * 1024 * 1024;

fn read_listed(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(LISTED_FILE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= LISTED_FILE_LIMIT).then_some(bytes)
}

fn list_apps_on_volume(installation: &Path) -> AppsListing {
    let mut listing = AppsListing::default();
    if let Ok(items) = fs::read_dir(installation.join("apps")) {
        for item in items.flatten() {
            // A name that is not text is never decided on, and so is copied
            // whole like anything else nothing vouches for.
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            if item.file_type().is_ok_and(|kind| kind.is_dir()) {
                let mut inside: Vec<String> = fs::read_dir(item.path())
                    .map(|inner| {
                        inner
                            .flatten()
                            .filter_map(|entry| entry.file_name().into_string().ok())
                            .collect()
                    })
                    .unwrap_or_default();
                inside.sort();
                if let Some(bytes) = read_listed(&item.path().join("manifest.json")) {
                    listing.manifests.insert(name.clone(), bytes);
                }
                listing.folders.insert(name, inside);
            } else {
                listing.others.push(name);
            }
        }
    }
    listing.others.sort();
    if let Ok(items) = fs::read_dir(installation.join("store")) {
        let mut caches: Vec<PathBuf> = items.flatten().map(|item| item.path()).collect();
        caches.sort();
        for cache in caches {
            if let (Some(json), Some(signature)) = (
                read_listed(&cache.join("catalog.json")),
                read_listed(&cache.join("catalog.json.sig")),
            ) {
                listing.catalogs.push((json, signature));
            }
        }
    }
    listing
}

/// Every `(id, binary digest)` a catalog signed with `key` publishes.
///
/// A catalog whose signature does not verify vouches for nothing, so an app
/// it lists is copied whole. The reader's Store checked these catalogs before
/// caching them; checking again here means a file changed on the reader can
/// never talk a backup into leaving a program out.
fn published_builds(
    catalogs: &[(Vec<u8>, Vec<u8>)],
    key: &Ed25519PublicKey,
) -> BTreeSet<(String, String)> {
    let mut builds = BTreeSet::new();
    for (json, signature) in catalogs {
        let Some(signature) = std::str::from_utf8(signature)
            .ok()
            .and_then(|text| DetachedSignature::from_hex(text.trim_end_matches(['\r', '\n'])).ok())
        else {
            continue;
        };
        if kobo_app_store::verify(json, &signature, key).is_err() {
            continue;
        }
        let Ok(catalog) = serde_json::from_slice::<Value>(json) else {
            continue;
        };
        for entry in catalog
            .get("entries")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let manifest = entry.get("manifest");
            let field = |name: &str| manifest.and_then(|m| m.get(name)).and_then(Value::as_str);
            if let (Some(id), Some(binary)) = (field("id"), field("binary_sha256")) {
                builds.insert((id.to_owned(), binary.to_owned()));
            }
        }
    }
    builds
}

/// The copy an app keeps from before its last update, which a restore never
/// needs: the Store has that build too, or the owner has the newer one.
pub(crate) fn is_previous(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|extension| extension == "prev")
}

/// A manifest field fit for one column of [`APPS_LIST`], or `-`.
fn column(value: Option<&str>) -> String {
    value
        .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
        .map_or_else(|| "-".to_owned(), str::to_owned)
}

/// What to do with each app folder: leave its program to the Store when a
/// verified catalog publishes exactly the build installed, and otherwise
/// copy it whole.
fn choose_apps(listing: &AppsListing, key: &Ed25519PublicKey) -> Vec<AppChoice> {
    let published = published_builds(&listing.catalogs, key);
    listing
        .folders
        .keys()
        .filter(|name| !is_previous(name))
        .map(|name| {
            let manifest = listing
                .manifests
                .get(name)
                .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok());
            let field = |wanted: &str| {
                manifest
                    .as_ref()
                    .and_then(|m| m.get(wanted))
                    .and_then(Value::as_str)
            };
            let store = match (field("id"), field("binary_sha256")) {
                (Some(id), Some(binary)) => {
                    id == name.as_str() && published.contains(&(id.to_owned(), binary.to_owned()))
                }
                _ => false,
            };
            AppChoice {
                name: name.clone(),
                version: column(field("version")),
                binary_sha256: column(field("binary_sha256")),
                store,
            }
        })
        .collect()
}

/// The paths under the installation a backup leaves out: every app's copy
/// from before its last update, and the program folder of each app the
/// Store will send again. Everything else in a Store app's folder is kept.
fn left_out(listing: &AppsListing, choices: &[AppChoice]) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = listing
        .folders
        .keys()
        .filter(|name| is_previous(name))
        .map(|name| format!("apps/{name}"))
        .collect();
    for choice in choices.iter().filter(|choice| choice.store) {
        if listing
            .folders
            .get(&choice.name)
            .is_some_and(|inside| inside.iter().any(|name| name == "bin"))
        {
            out.insert(format!("apps/{}/bin", choice.name));
        }
    }
    out
}

/// What the reader is asked to send: every owner folder but `apps` whole,
/// and `apps` named piece by piece around what [`left_out`] leaves out.
fn copy_paths(listing: &AppsListing, skip: &BTreeSet<String>) -> Vec<String> {
    let mut paths: Vec<String> = OWNER_FOLDERS
        .iter()
        .filter(|folder| **folder != "apps")
        .map(|folder| (*folder).to_owned())
        .collect();
    paths.extend(listing.others.iter().map(|other| format!("apps/{other}")));
    for (name, inside) in &listing.folders {
        let folder = format!("apps/{name}");
        if skip.contains(&folder) {
            continue;
        }
        if inside
            .iter()
            .any(|item| skip.contains(&format!("{folder}/{item}")))
        {
            paths.extend(
                inside
                    .iter()
                    .map(|item| format!("{folder}/{item}"))
                    .filter(|path| !skip.contains(path)),
            );
        } else {
            paths.push(folder);
        }
    }
    paths
}

fn apps_text(choices: &[AppChoice]) -> String {
    let mut text = String::new();
    for choice in choices {
        let _ = writeln!(
            text,
            "{}\t{}\t{}\t{}",
            choice.name,
            choice.version,
            choice.binary_sha256,
            if choice.store { "store" } else { "kept" }
        );
    }
    text
}

/// Reads [`APPS_LIST`] back.
///
/// # Errors
///
/// For a line that is not four columns ending in `store` or `kept`, or names
/// a folder that is not a plain name: a list that cannot be read is not one
/// a restore should act on.
pub(crate) fn parse_apps(text: &str) -> Result<Vec<AppChoice>, String> {
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            let plain =
                |name: &str| !name.is_empty() && name != "." && name != ".." && !name.contains('/');
            match fields.as_slice() {
                [name, version, binary, kind @ ("store" | "kept")] if plain(name) => {
                    Ok(AppChoice {
                        name: (*name).to_owned(),
                        version: (*version).to_owned(),
                        binary_sha256: (*binary).to_owned(),
                        store: *kind == "store",
                    })
                }
                _ => Err(format!(
                    "{APPS_LIST} has a line that cannot be read: {line:?}"
                )),
            }
        })
        .collect()
}

fn write_apps_list(folder: &Path, choices: &[AppChoice]) -> Result<(), String> {
    let path = folder.join(APPS_LIST);
    write_private(&path, apps_text(choices).as_bytes())
        .map_err(|error| format!("write {}: {error}", path.display()))
}

/// Says how many programs were left for the Store, so the size of a backup
/// next to the reader's own never reads as something missed.
fn programs_note(choices: &[AppChoice]) -> Option<String> {
    let left = choices.iter().filter(|choice| choice.store).count();
    (left > 0).then(|| {
        format!(
            "The programs of {left} Store {} were not copied, because the Store publishes \
             them; kobo restore installs them again.",
            if left == 1 { "app" } else { "apps" }
        )
    })
}

/// A relative path with forward slashes, the same on every system.
pub(crate) fn slashed(path: &Path) -> String {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn links_note(links: &[String]) -> Vec<String> {
    if links.is_empty() {
        return Vec::new();
    }
    vec![format!(
        "{} {} not copied, because a link can point anywhere on the reader: {}",
        links.len(),
        if links.len() == 1 {
            "link was"
        } else {
            "links were"
        },
        links.join(", ")
    )]
}

/// Only the backup shell and its children yield to foreground apps. Older
/// readers may lack either utility, and stdout belongs to the archive.
const BACKUP_PRIORITY: &str = "renice 10 -p \"$$\" >/dev/null 2>&1 || :\n\
                               ionice -c 3 -p \"$$\" >/dev/null 2>&1 || :\n";

/// The script that tells this computer what is under the reader's `apps`
/// and what its Store has cached, so the copy can be decided here.
///
/// The reader's `BusyBox` has no JSON reader worth trusting with the
/// decision, so the manifests and catalogs come here as they are: a
/// `file<TAB>path<TAB>size` line, then exactly that many bytes, then a
/// newline. Folders and what is in them are one line each.
fn listing_script() -> String {
    format!(
        "{BACKUP_PRIORITY}cd /mnt/onboard/{} 2>/dev/null || {{ echo 'kobo-backup: no-cobalt' >&2; exit 3; }}\n\
         send() {{ printf 'file\\t%s\\t%s\\n' \"$1\" \"$(wc -c < \"$1\" | tr -d ' ')\"; cat \"$1\"; printf '\\n'; }}\n\
         if [ -d apps ] && [ ! -L apps ]; then\n\
         ls -A apps | while IFS= read -r entry; do\n\
         if [ -d \"apps/$entry\" ] && [ ! -L \"apps/$entry\" ]; then\n\
         printf 'dir\\t%s\\n' \"$entry\"\n\
         ls -A \"apps/$entry\" | while IFS= read -r inner; do printf 'in\\t%s\\t%s\\n' \"$entry\" \"$inner\"; done\n\
         [ -f \"apps/$entry/manifest.json\" ] && send \"apps/$entry/manifest.json\"\n\
         else printf 'other\\t%s\\n' \"$entry\"; fi\n\
         done\n\
         fi\n\
         for catalog in store/*/catalog.json; do\n\
         [ -f \"$catalog\" ] && [ -f \"$catalog.sig\" ] || continue\n\
         send \"$catalog\"; send \"$catalog.sig\"\n\
         done\n\
         exit 0\n",
        setup::INSTALL_FOLDER
    )
}

/// A catalog and its signature from one cache folder, either of which may
/// not have arrived.
type CachedCatalog = (Option<Vec<u8>>, Option<Vec<u8>>);

/// Reads what [`listing_script`] printed. Anything it cannot follow ends the
/// reading there, and an app it never heard about is copied whole.
fn parse_listing(output: &[u8]) -> AppsListing {
    let mut listing = AppsListing::default();
    // Each cache folder's catalog and signature, as they arrive.
    let mut catalogs: BTreeMap<String, CachedCatalog> = BTreeMap::new();
    let mut rest = output;
    while !rest.is_empty() {
        let end = rest
            .iter()
            .position(|&byte| byte == b'\n')
            .unwrap_or(rest.len());
        let line = String::from_utf8_lossy(&rest[..end]).into_owned();
        rest = rest.get(end + 1..).unwrap_or_default();
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            ["dir", name] => {
                listing.folders.entry((*name).to_owned()).or_default();
            }
            ["in", name, inner] => listing
                .folders
                .entry((*name).to_owned())
                .or_default()
                .push((*inner).to_owned()),
            ["other", name] => listing.others.push((*name).to_owned()),
            ["file", path, size] => {
                let Some(size) = size
                    .parse::<usize>()
                    .ok()
                    .filter(|size| *size <= rest.len())
                else {
                    break;
                };
                let (body, after) = rest.split_at(size);
                rest = after.strip_prefix(b"\n").unwrap_or(after);
                let body = body.to_vec();
                if let Some(name) = path
                    .strip_prefix("apps/")
                    .and_then(|inner| inner.strip_suffix("/manifest.json"))
                {
                    listing.manifests.insert(name.to_owned(), body);
                } else if let Some(cache) = path.strip_suffix("/catalog.json.sig") {
                    catalogs.entry(cache.to_owned()).or_default().1 = Some(body);
                } else if let Some(cache) = path.strip_suffix("/catalog.json") {
                    catalogs.entry(cache.to_owned()).or_default().0 = Some(body);
                }
            }
            _ => {}
        }
    }
    for inside in listing.folders.values_mut() {
        inside.sort();
    }
    listing.others.sort();
    listing.catalogs = catalogs
        .into_values()
        .filter_map(|(json, signature)| Some((json?, signature?)))
        .collect();
    listing
}

/// Quoted for the reader's shell, whatever the name holds.
pub(crate) fn shell_word(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The script that sends `paths`: those that exist, as one tar stream on
/// standard output, with how many files they hold and how many bytes on
/// standard error first.
///
/// The bytes are summed from `ls -ln` sizes, which are exact. A `BusyBox`
/// built without `find -exec ... {} +` gives nothing there, and then `du`
/// stands in, rounded up to whole blocks, which is close enough for a
/// progress bar.
fn copy_script(paths: &[String]) -> String {
    let words: Vec<String> = paths.iter().map(|path| shell_word(path)).collect();
    format!(
        "{BACKUP_PRIORITY}cd /mnt/onboard/{} 2>/dev/null || {{ echo 'kobo-backup: no-cobalt' >&2; exit 3; }}\n\
         set --\n\
         for path in {}; do [ -e \"$path\" ] && [ ! -L \"$path\" ] && set -- \"$@\" \"$path\"; done\n\
         [ $# -gt 0 ] || {{ echo 'kobo-backup: no-owner-data' >&2; exit 4; }}\n\
         echo \"kobo-backup: files=$(find \"$@\" -type f | wc -l)\" >&2\n\
         bytes=$(find \"$@\" -type f -exec ls -ln {{}} + 2>/dev/null | awk '{{s+=$5}} END {{printf \"%d\", s}}')\n\
         [ \"${{bytes:-0}}\" -gt 0 ] 2>/dev/null || bytes=$(du -sk \"$@\" 2>/dev/null | awk '{{s+=$1}} END {{printf \"%d\", s*1024}}')\n\
         echo \"kobo-backup: bytes=${{bytes:-0}}\" >&2\n\
         exec tar -cf - \"$@\"\n",
        setup::INSTALL_FOLDER,
        words.join(" ")
    )
}

/// How long the reader may take to say what is under `apps`.
const LISTING_TIMEOUT: Duration = Duration::from_secs(60);

/// Copies the owner folders of a reader on Wi-Fi into `folder`, over SSH.
///
/// The reader first says what apps it has and which catalogs vouch for them,
/// and this computer decides what to leave out. Then it streams the rest as
/// one tar archive, which is unpacked here as it arrives, only into owner
/// folders, and hashed on the way to disk.
///
/// # Errors
///
/// When the reader cannot be reached, has no Cobalt data, sends something
/// that is not a tar archive of owner folders, or the copy does not read
/// back as written.
pub fn over_ssh(remote: &str, folder: &Path) -> Result<Backup, String> {
    let key = crate::apps::usb::release_key()?;
    let listed = crate::run_remote_shell(remote, &listing_script(), LISTING_TIMEOUT)?;
    if String::from_utf8_lossy(&listed.stderr).contains("kobo-backup: no-cobalt") {
        return Err(
            "Cobalt is not installed on that reader, so there is nothing to back up".into(),
        );
    }
    if !listed.status.success() {
        return Err(format!(
            "the reader could not say what apps it has ({}): {}",
            listed.status,
            String::from_utf8_lossy(&listed.stderr).trim()
        ));
    }
    let listing = parse_listing(&listed.stdout);
    let choices = choose_apps(&listing, &key);
    let paths = copy_paths(&listing, &left_out(&listing, &choices));
    let mut command = crate::remote_shell_command(remote);
    // A reader that falls asleep mid-copy would otherwise leave this waiting
    // on a connection that is never coming back.
    command.args([
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=4",
    ]);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("start ssh: {error}"))?;
    let script = copy_script(&paths);
    let mut stdin = child.stdin.take().ok_or("ssh gave no input")?;
    let writer = thread::spawn(move || stdin.write_all(script.as_bytes()));
    let stderr = child.stderr.take().ok_or("ssh gave no error output")?;
    let total = Arc::new(AtomicU64::new(0));
    let told = Arc::clone(&total);
    let errors = thread::spawn(move || {
        let mut text = String::new();
        for line in io::BufRead::lines(io::BufReader::new(stderr)).map_while(Result::ok) {
            if let Some(bytes) = line
                .strip_prefix("kobo-backup: bytes=")
                .and_then(|bytes| bytes.trim().parse::<u64>().ok())
            {
                told.store(bytes, Ordering::Relaxed);
            }
            text.push_str(&line);
            text.push('\n');
        }
        text
    });
    let stdout = child.stdout.take().ok_or("ssh gave no output")?;
    new_folder(folder)?;
    let unpacked = unpack(stdout, folder, &mut Progress::new(total));
    let status = child
        .wait()
        .map_err(|error| format!("wait for ssh: {error}"))?;
    let _ = writer.join();
    let said = errors.join().unwrap_or_default();
    if said.contains("kobo-backup: no-cobalt") {
        return Err(
            "Cobalt is not installed on that reader, so there is nothing to back up".into(),
        );
    }
    if said.contains("kobo-backup: no-owner-data") {
        return Err("That reader has no Cobalt data to back up yet".into());
    }
    let Unpacked {
        entries,
        folders,
        links,
        left_out,
    } = unpacked?;
    if !status.success() {
        return Err(format!(
            "the reader stopped sending before the end ({status}): {}",
            said.trim()
        ));
    }
    write_apps_list(folder, &choices)?;
    let mut notes = links_note(&links);
    notes.extend(programs_note(&choices));
    if let Some(counted) = said
        .lines()
        .find_map(|line| line.strip_prefix("kobo-backup: files="))
        .and_then(|count| count.trim().parse::<usize>().ok())
    {
        if counted != entries.len() + left_out {
            notes.push(format!(
                "The reader had {counted} files when the copy began and {} arrived, so \
                 something on it was writing at the time. Run kobo backup again with Cobalt \
                 closed for an exact copy.",
                entries.len()
            ));
        }
    }
    seal(folder, entries, folders, notes)
}

/// What a reader's tar stream held: the files written, the folders made,
/// the links skipped, and how many files are kept out of every backup.
struct Unpacked {
    entries: Vec<Entry>,
    folders: Vec<String>,
    links: Vec<String>,
    left_out: usize,
}

/// Unpacks a tar stream of owner folders into `folder`.
///
/// Regular files and folders are written; links are listed and skipped; any
/// path outside the owner folders stops the copy. Plain ustar with the GNU
/// long-name extension is what the reader's tar writes, and that is what is
/// read.
fn unpack(
    mut stream: impl Read,
    folder: &Path,
    progress: &mut Progress,
) -> Result<Unpacked, String> {
    let mut entries = Vec::new();
    let mut folders = Vec::new();
    let mut links = Vec::new();
    let mut left_out = 0;
    let mut long_name: Option<String> = None;
    let mut header = [0_u8; 512];
    loop {
        if !read_block(&mut stream, &mut header)? {
            break;
        }
        if header.iter().all(|&byte| byte == 0) {
            break;
        }
        let size = field_size(&header[124..136])
            .ok_or("the reader sent a tar header with an unreadable size")?;
        let kind = header[156];
        let name = match long_name.take() {
            Some(name) => name,
            None => header_name(&header),
        };
        match kind {
            b'L' => {
                let mut bytes = Vec::new();
                (&mut stream)
                    .take(size)
                    .read_to_end(&mut bytes)
                    .map_err(|error| format!("read from the reader: {error}"))?;
                skip_padding(&mut stream, size)?;
                let end = bytes
                    .iter()
                    .position(|&byte| byte == 0)
                    .unwrap_or(bytes.len());
                long_name = Some(String::from_utf8_lossy(&bytes[..end]).into_owned());
                continue;
            }
            b'0' | 0 | b'7' => {
                let relative = owner_path(&name).ok_or_else(|| {
                    format!("the reader sent {name}, which is not in an owner folder")
                })?;
                // Left out here and not on the reader, whose tar may not know
                // how to leave a file out.
                if kobo_policy::private::is_mark(&relative) {
                    skip(&mut stream, size)?;
                    skip_padding(&mut stream, size)?;
                    left_out += 1;
                    continue;
                }
                let mut body = (&mut stream).take(size);
                let (written, sha256) = write_new(&folder.join(&relative), &mut body, progress)
                    .map_err(|error| format!("write {name}: {error}"))?;
                if written != size {
                    return Err(format!("the reader stopped partway through {name}"));
                }
                skip_padding(&mut stream, size)?;
                entries.push(Entry {
                    path: slashed(&relative),
                    size,
                    sha256,
                });
                continue;
            }
            b'5' => {
                let relative = owner_path(&name).ok_or_else(|| {
                    format!("the reader sent {name}, which is not in an owner folder")
                })?;
                private_folders(&folder.join(&relative))
                    .map_err(|error| format!("create {name}: {error}"))?;
                folders.push(slashed(&relative));
            }
            b'1' | b'2' => links.push(name.trim_end_matches('/').to_owned()),
            _ => {}
        }
        skip(&mut stream, size)?;
        skip_padding(&mut stream, size)?;
    }
    Ok(Unpacked {
        entries,
        folders,
        links,
        left_out,
    })
}

/// Reads one 512-byte block, or answers false at a clean end of stream.
fn read_block(stream: &mut impl Read, block: &mut [u8; 512]) -> Result<bool, String> {
    let mut filled = 0;
    while filled < block.len() {
        match stream.read(&mut block[filled..]) {
            Ok(0) if filled == 0 => return Ok(false),
            Ok(0) => return Err("the reader stopped in the middle of a tar header".into()),
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(format!("read from the reader: {error}")),
        }
    }
    Ok(true)
}

fn skip(stream: &mut impl Read, bytes: u64) -> Result<(), String> {
    let copied = io::copy(&mut stream.take(bytes), &mut io::sink())
        .map_err(|error| format!("read from the reader: {error}"))?;
    if copied == bytes {
        Ok(())
    } else {
        Err("the reader stopped partway through the archive".into())
    }
}

fn skip_padding(stream: &mut impl Read, size: u64) -> Result<(), String> {
    skip(stream, (512 - size % 512) % 512)
}

/// The name in a header: ustar's prefix and name, joined.
fn header_name(header: &[u8; 512]) -> String {
    let text = |bytes: &[u8]| {
        let end = bytes
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    };
    let name = text(&header[0..100]);
    if &header[257..262] == b"ustar" {
        let prefix = text(&header[345..500]);
        if !prefix.is_empty() {
            return format!("{prefix}/{name}");
        }
    }
    name
}

/// A size field: octal digits, or base-256 when the top bit is set.
fn field_size(field: &[u8]) -> Option<u64> {
    if field.first().is_some_and(|&byte| byte & 0x80 != 0) {
        let mut value = u64::from(field[0] & 0x7f);
        for &byte in &field[1..] {
            value = value.checked_mul(256)?.checked_add(u64::from(byte))?;
        }
        return Some(value);
    }
    let digits: String = field
        .iter()
        .take_while(|&&byte| byte != 0)
        .map(|&byte| char::from(byte))
        .collect();
    let digits = digits.trim();
    if digits.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(digits, 8).ok()
}

/// Which reader a backup is of, and how to reach it.
pub(crate) enum Source {
    Volume(setup::Mounted),
    Remote { address: String, serial: String },
}

/// `kobo backup`.
///
/// # Errors
///
/// For a command line it cannot read, a reader it cannot find, or a backup
/// that did not complete.
pub fn command(arguments: &[String]) -> Result<(), String> {
    if crate::wants_help(arguments) {
        return crate::print_command_help(USAGE);
    }
    if arguments.first().is_some_and(|word| word == "last") {
        return last_command(&arguments[1..]);
    }
    let (target, rest) = crate::targets::TargetArgs::parse(arguments)?;
    let mut volume = None;
    let mut out = None;
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--volume" if volume.is_none() => {
                volume =
                    Some(PathBuf::from(words.next().ok_or_else(|| {
                        crate::console::usage("--volume takes a path")
                    })?));
            }
            "--out" if out.is_none() => {
                out =
                    Some(PathBuf::from(words.next().ok_or_else(|| {
                        crate::console::usage("--out takes a folder")
                    })?));
            }
            _ => return Err(crate::console::usage(USAGE)),
        }
    }
    let source = connect(
        select_reader(&target, volume.as_deref())?,
        crate::targets::resolve_backup,
    )?;
    let seconds = now();
    let (serial, place) = match &source {
        Source::Volume(reader) => (reader.serial.clone(), reader.volume.display().to_string()),
        Source::Remote { address, serial } => (serial.clone(), address.clone()),
    };
    let folder = match out {
        Some(out) => out.join(stamp(seconds)),
        None => destination(&root()?, &serial, seconds),
    };
    crate::console::Console::progress(&format!("copying Cobalt data from {place}"));
    let backup = match &source {
        Source::Volume(reader) => from_volume(&reader.volume, &folder)?,
        Source::Remote { address, .. } => over_ssh(&format!("root@{address}"), &folder)?,
    };
    for note in &backup.notes {
        println!("note: {note}");
    }
    println!("The Books and Articles folders on your Kobo drive are outside this backup. Copy them separately.");
    // Said before the result line, which the window reads as the last word.
    if let Err(error) = announce(&source, &backup) {
        println!("note: the reader could not be told about this backup: {error}");
    }
    println!("{}", backup.describe());
    Ok(())
}

/// Where the runtime reads notice records from, inside the installation.
const NOTICE_INBOX: &str = "state/notices/inbox";

/// The notice that tells the owner, on the reader, that a backup was made
/// and where it went. Its kind is one the runtime does not word itself, so
/// the heading comes from here. It names no file, so a tap on it opens
/// nothing; the Settings mark only says it is about the reader itself.
#[allow(clippy::cast_precision_loss)]
fn notice_record(bytes: u64, computer: &str, seconds: u64) -> String {
    kobo_json::ObjectBuilder::new()
        .set("kind", "backup")
        .set("heading", "Backed up")
        .set(
            "title",
            format!("{} copied to {computer}", size_text(bytes)).as_str(),
        )
        .set("app", "settings")
        .set("time", seconds as f64)
        .build()
        .to_json()
}

/// This computer's name as its owner knows it: the name in System Settings
/// on a Mac, the host name elsewhere.
fn computer_name() -> String {
    let asked = |program: &str, arguments: &[&str]| {
        std::process::Command::new(program)
            .args(arguments)
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
            .filter(|name| !name.is_empty())
    };
    let named = if cfg!(target_os = "macos") {
        asked("scutil", &["--get", "ComputerName"])
    } else {
        None
    };
    let name: String = named
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| asked("hostname", &[]))
        .unwrap_or_default()
        .trim()
        .trim_end_matches(".local")
        .chars()
        .filter(|character| !character.is_control())
        .collect();
    if name.is_empty() {
        "your computer".to_owned()
    } else {
        name
    }
}

/// Drops `record` into the inbox on a reader plugged in over USB. Written
/// under a hidden name and moved, because the runtime takes any finished
/// `.json` it finds there.
fn announce_on_volume(volume: &Path, record: &str) -> Result<(), String> {
    let inbox = volume.join(setup::INSTALL_FOLDER).join(NOTICE_INBOX);
    fs::create_dir_all(&inbox).map_err(|error| format!("create {}: {error}", inbox.display()))?;
    let waiting = inbox.join(format!(".backup-{}.writing", std::process::id()));
    fs::write(&waiting, record)
        .and_then(|()| fs::rename(&waiting, inbox.join(format!("backup-{}.json", now()))))
        .map_err(|error| {
            let _ = fs::remove_file(&waiting);
            format!("write the notice: {error}")
        })
}

/// The same over SSH: the record travels as base64, so nothing in it can be
/// read by the reader's shell.
fn notice_script(record: &str) -> String {
    format!(
        "inbox=/mnt/onboard/{}/{NOTICE_INBOX}\n\
         mkdir -p \"$inbox\" || exit 1\n\
         record=\"$inbox/.backup-$$.writing\"\n\
         printf '%s' '{}' | base64 -d > \"$record\" && mv \"$record\" \"$inbox/backup-$(date +%s)-$$.json\" && sync\n",
        setup::INSTALL_FOLDER,
        crate::base64_encode(record.as_bytes())
    )
}

/// Leaves a notice on the reader saying the backup was made, so the owner
/// sees it there the next time they look, whichever way it was taken.
///
/// # Errors
///
/// When the notice cannot be written. The backup itself is complete either
/// way, so this is said and nothing more.
fn announce(source: &Source, backup: &Backup) -> Result<(), String> {
    let record = notice_record(backup.bytes, &computer_name(), now());
    match source {
        Source::Volume(reader) => announce_on_volume(&reader.volume, &record),
        Source::Remote { address, .. } => {
            let output = crate::run_remote_shell(
                &format!("root@{address}"),
                &notice_script(&record),
                Duration::from_secs(30),
            )?;
            if output.status.success() {
                Ok(())
            } else {
                Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
            }
        }
    }
}

/// `kobo backup last`: the newest backup of a reader, from this computer's
/// backup folders. A saved reader is known by the serial saved with it, so
/// nothing is asked of the reader.
fn last_command(arguments: &[String]) -> Result<(), String> {
    let (as_json, rest) = crate::take_json(arguments);
    let (target, rest) = crate::targets::TargetArgs::parse(&rest)?;
    let volume = match rest.as_slice() {
        [] => None,
        [flag, path] if flag == "--volume" => Some(PathBuf::from(path)),
        _ => return Err(crate::console::usage(USAGE)),
    };
    let serial = match select_reader(&target, volume.as_deref())? {
        Selection::Remote(crate::targets::Target::Nickname(name)) => saved_serial(&name)?,
        other => match connect(other, crate::targets::resolve_nickname)? {
            Source::Volume(reader) => reader.serial,
            Source::Remote { serial, .. } => serial,
        },
    };
    let found = latest(&root()?, &serial);
    if as_json {
        crate::console::Console::print_json(
            "backup last",
            &serde_json::json!({
                "taken": found.as_ref().map(|backup| backup.taken.clone()),
                "bytes": found.as_ref().map_or(0, |backup| backup.bytes),
                "folder": found.as_ref().map(|backup| backup.folder.display().to_string()),
            }),
        );
    } else {
        match found {
            Some(backup) => println!(
                "The newest backup was taken {}, {}, in {}",
                backup.taken,
                size_text(backup.bytes),
                backup.folder.display()
            ),
            None => println!("This reader has not been backed up to this computer."),
        }
    }
    Ok(())
}

enum Selection {
    Volume(setup::Mounted),
    Remote(crate::targets::Target),
}

fn saved_serial(name: &str) -> Result<String, String> {
    crate::readers::Store::load(&crate::readers::store_path())?
        .find(name)
        .map(|reader| reader.serial.clone())
        .ok_or_else(|| crate::console::target(format!("No reader is saved as \"{name}\".")))
}

/// Picks the reader from the command line: a volume, a target, the one
/// plugged in, or the saved one, in that order. Repair picks the same way.
fn select_reader(
    target: &crate::targets::TargetArgs,
    volume: Option<&Path>,
) -> Result<Selection, String> {
    use crate::targets::{DefaultReader, Target};
    if let Some(volume) = volume {
        if !target.is_empty() {
            return Err(crate::console::usage(
                "name the reader once: --volume, or --device or --reader",
            ));
        }
        return setup::read_reader(volume)
            .map(Selection::Volume)
            .ok_or_else(|| {
                format!(
                    "{} is not a mounted reader: no {}/version naming a Kobo serial",
                    volume.display(),
                    setup::SYSTEM_FOLDER
                )
            });
    }
    let named = if target.is_empty() {
        let mut mounted = setup::mounted_readers();
        match mounted.len() {
            1 => return Ok(Selection::Volume(mounted.remove(0))),
            0 => match crate::targets::configured()? {
                DefaultReader::Address(address) => Target::Address(address),
                DefaultReader::Nickname(name) => Target::Nickname(name),
            },
            _ => {
                return Err(
                    "More than one reader is plugged in. Name one with --volume PATH.".to_owned(),
                )
            }
        }
    } else {
        target.resolve()?
    };
    Ok(Selection::Remote(named))
}

pub(crate) fn reader_source(
    target: &crate::targets::TargetArgs,
    volume: Option<&Path>,
) -> Result<Source, String> {
    connect(
        select_reader(target, volume)?,
        crate::targets::resolve_nickname,
    )
}

fn connect(
    selection: Selection,
    resolve: fn(&str) -> Result<String, String>,
) -> Result<Source, String> {
    use crate::targets::Target;
    let named = match selection {
        Selection::Volume(reader) => return Ok(Source::Volume(reader)),
        Selection::Remote(named) => named,
    };
    let (address, saved) = match named {
        Target::Simulator => {
            return Err(crate::console::usage(
                "the simulator keeps no owner data; kobo backup is for a reader",
            ))
        }
        Target::Address(address) => (address, None),
        Target::Nickname(name) => (resolve(&name)?, Some(name)),
    };
    if !crate::valid_device_host(&address) {
        return Err("device host contains unsupported characters".to_owned());
    }
    let serial = saved
        .and_then(|name| saved_serial(&name).ok())
        .or_else(|| crate::identify_device(&address).map(|identity| identity.serial))
        .filter(|serial| !serial.is_empty())
        .unwrap_or_else(|| address.clone());
    Ok(Source::Remote { address, serial })
}

#[cfg(test)]
mod tests {
    use super::{
        choose_apps, civil, copy_paths, destination, every_folder, field_size, from_volume, label,
        latest, left_out, new_folder_kept_private, owner_path, parse_apps, parse_folders,
        parse_manifest, private_acl_arguments, progress_line, seal, size_text, stamp, taken,
        unpack, volume_has_owner_data, windows_account, AppChoice, AppsListing, Entry, Progress,
        MANIFEST,
    };
    use kobo_app_store::{derive_public_key, sign, Ed25519PublicKey};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicU64;
    use std::sync::Arc;

    fn quiet() -> Progress {
        Progress::new(Arc::new(AtomicU64::new(0)))
    }

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("kobo-backup-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("scratch");
        path
    }

    #[test]
    fn the_owner_folders_are_the_ones_kobod_carries_through_an_update() {
        // Two copies of one list, because kobod is a program and its list is
        // private to it. They drifted once already, and an owner folder this
        // side does not know about is one a backup silently leaves behind.
        let source = include_str!("../../kobod/src/update.rs");
        let start = source
            .find("const OWNER_FOLDERS: [&str; ")
            .expect("kobod names its owner folders");
        let block = &source[start..];
        let block = &block[block.find('[').expect("list") + 1..];
        let block = &block[block.find('[').expect("list") + 1..block.find("];").expect("end")];
        let kobod: Vec<&str> = block
            .split(',')
            .map(|item| item.trim().trim_matches('"'))
            .filter(|item| !item.is_empty())
            .collect();
        assert_eq!(kobod, crate::setup::OWNER_FOLDERS);
    }

    #[test]
    fn a_backup_folder_is_named_for_the_serial_and_the_moment_in_utc() {
        assert_eq!(stamp(0), "19700101T000000Z");
        // 2026-12-03 09:15:07 UTC.
        assert_eq!(stamp(1_796_289_307), "20261203T091507Z");
        assert_eq!(civil(951_782_400), (2000, 2, 29, 0, 0, 0));
        assert_eq!(
            destination(Path::new("/b"), "N4181A0001234", 0),
            Path::new("/b/N4181A0001234/19700101T000000Z")
        );
        assert_eq!(
            taken("20261203T091507Z").as_deref(),
            Some("2026-12-03T09:15:07Z")
        );
        assert_eq!(taken("notes"), None);
    }

    #[test]
    fn a_serial_can_never_name_a_folder_outside_the_backups() {
        assert_eq!(label("../../etc"), "-..-etc");
        assert_eq!(label("a/b"), "a-b");
        assert_eq!(label(""), "reader");
        assert_eq!(label(".."), "reader");
    }

    #[test]
    fn only_plain_paths_inside_an_owner_folder_are_accepted_from_a_reader() {
        assert_eq!(
            owner_path("apps/feeds/state"),
            Some(PathBuf::from("apps/feeds/state"))
        );
        assert_eq!(owner_path("./sync/"), Some(PathBuf::from("sync")));
        assert_eq!(owner_path("bin/kobod"), None);
        assert_eq!(owner_path("/apps/x"), None);
        assert_eq!(owner_path("apps/../../x"), None);
        assert_eq!(owner_path(""), None);
    }

    #[test]
    fn sizes_read_the_way_a_person_says_them() {
        assert_eq!(size_text(12), "12 bytes");
        assert_eq!(size_text(1_500), "2 kB");
        assert_eq!(size_text(245_300_000), "245.3 MB");
    }

    #[test]
    fn size_fields_are_read_in_octal_and_in_base_256() {
        assert_eq!(field_size(b"00000001750\0"), Some(1000));
        assert_eq!(field_size(b"           \0"), Some(0));
        let mut big = [0_u8; 12];
        big[0] = 0x80;
        big[11] = 2;
        assert_eq!(field_size(&big), Some(2));
    }

    fn tar_entry(archive: &mut Vec<u8>, name: &str, kind: u8, body: &[u8]) {
        let mut header = [0_u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..108].copy_from_slice(b"0000644\0");
        let size = format!("{:011o}\0", body.len());
        header[124..136].copy_from_slice(size.as_bytes());
        header[156] = kind;
        header[257..263].copy_from_slice(b"ustar\0");
        archive.extend_from_slice(&header);
        archive.extend_from_slice(body);
        archive.resize(archive.len().div_ceil(512) * 512, 0);
    }

    #[test]
    fn a_reader_stream_unpacks_files_and_long_names_and_lists_links() {
        let mut archive = Vec::new();
        tar_entry(&mut archive, "apps/", b'5', b"");
        tar_entry(&mut archive, "apps/feeds/state.json", b'0', b"{\"read\":3}");
        let long = format!("dictionaries/{}.dict", "d".repeat(120));
        tar_entry(
            &mut archive,
            "././@LongLink",
            b'L',
            format!("{long}\0").as_bytes(),
        );
        tar_entry(&mut archive, "ignored", b'0', b"words");
        tar_entry(&mut archive, "sync/latest", b'2', b"");
        archive.extend_from_slice(&[0_u8; 1024]);
        let folder = scratch("unpack");
        let super::Unpacked {
            entries,
            folders,
            links,
            left_out: _,
        } = unpack(&archive[..], &folder, &mut quiet()).expect("unpacked");
        assert_eq!(entries.len(), 2);
        assert_eq!(folders, vec!["apps".to_owned()]);
        assert_eq!(
            fs::read(folder.join("apps/feeds/state.json")).expect("file"),
            b"{\"read\":3}"
        );
        assert_eq!(fs::read(folder.join(&long)).expect("long"), b"words");
        assert_eq!(links, vec!["sync/latest".to_owned()]);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_reader_stream_that_names_anything_outside_the_owner_folders_stops_the_copy() {
        let mut archive = Vec::new();
        tar_entry(&mut archive, "bin/kobod", b'0', b"x");
        let folder = scratch("outside");
        assert!(unpack(&archive[..], &folder, &mut quiet()).is_err());
        assert!(!folder.join("bin").exists());
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_usb_backup_copies_every_owner_file_checks_it_and_is_the_latest_one() {
        let base = scratch("usb");
        let volume = base.join("volume");
        let installation = volume.join(".adds/cobalt");
        fs::create_dir_all(installation.join("apps/feeds")).expect("apps");
        fs::create_dir_all(installation.join("bin")).expect("bin");
        for folder in ["Books", "Articles"] {
            fs::create_dir_all(volume.join(folder)).expect("reading folder");
            fs::write(volume.join(folder).join("reader.epub"), b"book").expect("reading file");
        }
        fs::write(installation.join("apps/feeds/state.json"), b"kept").expect("state");
        fs::create_dir_all(installation.join("sync")).expect("sync");
        fs::write(installation.join("sync/out.epub"), vec![7_u8; 3000]).expect("sync file");
        fs::create_dir_all(installation.join("dictionaries")).expect("dictionaries");
        fs::write(installation.join("bin/kobod"), b"program").expect("program");
        assert!(volume_has_owner_data(&volume));

        let root = base.join("backups");
        let folder = super::destination(&root, "N418", 1_796_289_307);
        let backup = from_volume(&volume, &folder).expect("backup");
        assert_eq!(backup.files, 2);
        assert_eq!(backup.bytes, 3004);
        assert!(!folder.join("Books").exists());
        assert!(!folder.join("Articles").exists());
        assert!(
            !folder.join("bin").exists(),
            "program files are not the owner's"
        );
        let manifest =
            parse_manifest(&fs::read_to_string(folder.join(MANIFEST)).expect("manifest"))
                .expect("a manifest kobo wrote reads back");
        assert_eq!(manifest.len(), 2);
        assert_eq!(manifest[0].path, "apps/feeds/state.json");
        assert_eq!(
            parse_folders(&fs::read_to_string(folder.join(MANIFEST)).expect("manifest")),
            ["apps", "apps/feeds", "dictionaries", "sync"],
            "the empty dictionaries folder is listed so a restore can make it again"
        );
        assert!(folder.join("dictionaries").is_dir());

        let newest = latest(&root, "N418").expect("latest");
        assert_eq!(newest.folder, folder);
        assert_eq!(newest.taken, "2026-12-03T09:15:07Z");
        assert_eq!(newest.bytes, 3004);
        assert!(
            from_volume(&volume, &folder).is_err(),
            "a backup never writes over another"
        );
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn a_reader_without_cobalt_data_has_nothing_to_back_up() {
        let base = scratch("empty");
        fs::create_dir_all(base.join(".adds/cobalt/bin")).expect("bin");
        assert!(!volume_has_owner_data(&base));
        assert!(from_volume(&base, &base.join("out")).is_err());
        assert_eq!(latest(&base, "N418"), None);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn progress_says_what_is_copied_and_of_how_much_once_the_total_is_known() {
        assert_eq!(progress_line(12_300_000, 0), "copied 12.3 MB");
        assert_eq!(
            progress_line(12_300_000, 246_000_000),
            "copied 12.3 MB of 246.0 MB"
        );
        // A total rounded to whole blocks can fall short near the end; the
        // copied size stops at it instead of reading as more than all.
        assert_eq!(
            progress_line(250_000_000, 246_000_000),
            "copied 246.0 MB of 246.0 MB"
        );
    }

    #[test]
    fn every_folder_above_a_file_or_a_named_folder_is_listed_once() {
        let entries = vec![Entry {
            path: "apps/feeds/cache/a.json".to_owned(),
            size: 1,
            sha256: String::new(),
        }];
        assert_eq!(
            every_folder(&entries, vec!["sync/books".to_owned(), "apps".to_owned()]),
            [
                "apps",
                "apps/feeds",
                "apps/feeds/cache",
                "sync",
                "sync/books"
            ]
        );
    }

    #[test]
    fn a_manifest_from_before_folders_were_listed_still_reads_and_lists_none() {
        let digest = "0123456789abcdef".repeat(4);
        let old = format!("{digest}\t4\tapps/feeds/state.json\n");
        assert_eq!(parse_manifest(&old).expect("old manifest").len(), 1);
        assert!(parse_folders(&old).is_empty());
        // And a folder line is no file to a kobo that reads only files.
        let new = format!("{digest}\t4\tapps/feeds/state.json\n-\tdir\tapps\n");
        assert_eq!(parse_manifest(&new).expect("new manifest").len(), 1);
        assert_eq!(parse_folders(&new), ["apps"]);
        // An empty backup, and an empty line, are nothing to refuse.
        assert_eq!(parse_manifest(""), Ok(Vec::new()));
        assert_eq!(parse_manifest("-\tdir\tsync\n\n"), Ok(Vec::new()));
    }

    #[test]
    fn a_backup_folder_that_cannot_be_made_private_is_taken_away_and_nothing_is_copied() {
        let base = scratch("not-private");
        let folder = base.join("shared/20261203T091507Z");
        let refused = new_folder_kept_private(&folder, |_| Err("access is denied".to_owned()))
            .expect_err("refused");
        assert!(
            refused.contains("could not be made readable only by you (access is denied)")
                && refused.contains("nothing was copied"),
            "{refused}"
        );
        assert!(!folder.exists(), "no empty folder is left behind");
        new_folder_kept_private(&folder, |_| Ok(())).expect("made once it can be private");
        assert!(folder.is_dir());
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn a_windows_backup_folder_is_given_to_the_owner_alone_and_inherits_nothing() {
        assert_eq!(
            windows_account(Some("DESK"), Some("ada")).as_deref(),
            Some("DESK\\ada")
        );
        assert_eq!(windows_account(None, Some("ada")).as_deref(), Some("ada"));
        assert_eq!(
            windows_account(Some(""), Some("ada")).as_deref(),
            Some("ada")
        );
        assert_eq!(windows_account(Some("DESK"), None), None);
        assert_eq!(windows_account(Some("DESK"), Some(" ")), None);
        let folder = Path::new("shared").join("20261203T091507Z");
        assert_eq!(
            private_acl_arguments(&folder, "DESK\\ada"),
            [
                folder.as_os_str().to_owned(),
                "/inheritance:r".into(),
                "/grant:r".into(),
                "DESK\\ada:(OI)(CI)F".into(),
            ]
        );
    }

    #[test]
    fn a_manifest_line_that_is_neither_a_file_nor_a_folder_stops_the_read() {
        let digest = "0123456789abcdef".repeat(4);
        for broken in [
            format!("{digest}\t4x\tsecrets/feeds.token"),
            format!("{digest}\t-4\tsecrets/feeds.token"),
            format!("{digest}\t+4\tsecrets/feeds.token"),
            format!("{digest}\t4"),
            format!("{digest}\t4\t"),
            format!("{}\t4\tsecrets/feeds.token", digest.to_uppercase()),
            format!("{}\t4\tsecrets/feeds.token", &digest[1..]),
            "-\tfolder\tsync".to_owned(),
            "a note somebody added".to_owned(),
        ] {
            let text = format!("{digest}\t4\tapps/feeds/state.json\n{broken}\n");
            let refused = parse_manifest(&text).expect_err(&broken);
            assert!(refused.starts_with("line 2 cannot be read"), "{refused}");
        }
    }

    #[test]
    fn a_copy_missing_a_listed_folder_is_not_called_a_backup() {
        let folder = scratch("missing-folder");
        let sealed = seal(&folder, Vec::new(), vec!["sync".to_owned()], Vec::new());
        assert!(sealed.is_err());
        assert!(!folder.join(MANIFEST).exists());
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_failed_read_back_does_not_displace_the_last_good_backup() {
        let root = scratch("failed-read-back");
        let good = destination(&root, "N418", 1);
        let bad = destination(&root, "N418", 2);
        for folder in [&good, &bad] {
            fs::create_dir_all(folder.join("sync")).expect("sync");
        }
        seal(&good, Vec::new(), vec!["sync".to_owned()], Vec::new()).expect("good backup");
        fs::write(bad.join("sync/book"), b"wrong").expect("book");
        let entry = Entry {
            path: "sync/book".to_owned(),
            size: 5,
            sha256: "0".repeat(64),
        };
        assert!(seal(&bad, vec![entry], Vec::new(), Vec::new()).is_err());
        assert_eq!(latest(&root, "N418").expect("latest").folder, good);
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn the_reader_script_says_the_file_count_and_exact_bytes_before_the_archive() {
        let base = scratch("remote-script");
        let installation = base.join(".adds/cobalt");
        fs::create_dir_all(installation.join("apps/feeds")).expect("apps");
        fs::write(installation.join("apps/feeds/state.json"), vec![1_u8; 1234]).expect("a");
        fs::create_dir_all(installation.join("sync")).expect("sync");
        fs::write(installation.join("sync/book one.epub"), vec![2_u8; 4321]).expect("b");
        let script = super::copy_script(&["apps".to_owned(), "sync".to_owned(), "data".to_owned()])
            .replace("/mnt/onboard/", &format!("{}/", base.to_string_lossy()));
        // macOS tar would add AppleDouble `._` entries, which the reader's
        // tar never writes and the unpacker rightly refuses.
        let output = std::process::Command::new("/bin/sh")
            .env("COPYFILE_DISABLE", "1")
            .arg("-c")
            .arg(script)
            .output()
            .expect("sh");
        assert!(output.status.success());
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(
            said.contains("kobo-backup: files=") && said.contains('2'),
            "{said}"
        );
        assert!(said.contains("kobo-backup: bytes=5555"), "{said}");
        let super::Unpacked { entries, .. } =
            unpack(&output.stdout[..], &base.join("copy"), &mut quiet()).expect("archive");
        assert_eq!(entries.len(), 2);
        let _ = fs::remove_dir_all(base);
    }

    /// A reader somebody is signed in to sites on: the sealed sign-ins on its
    /// own partition and the key to them on the card.
    fn signed_in(name: &str) -> PathBuf {
        let base = scratch(name);
        let state = base.join("mnt/onboard/.adds/cobalt/state/browser");
        fs::create_dir_all(&state).expect("state");
        fs::write(state.join("history"), b"pages").expect("history");
        for mark in [".private-browser", ".private-browser-development"] {
            fs::write(state.join(mark), b"needle").expect("mark");
        }
        let private = base.join("usr/local/cobalt/private/browser");
        fs::create_dir_all(&private).expect("private");
        fs::write(private.join("cookies"), b"needle").expect("cookies");
        base
    }

    /// Neither half is in the backup: not the sign-ins, and not their key,
    /// which would open them for whoever has the backup and the reader.
    fn holds_only_the_history(folder: &Path, entries: &[super::Entry]) {
        let paths: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
        assert_eq!(paths, ["state/browser/history"]);
        let mut pending = vec![folder.to_owned()];
        while let Some(here) = pending.pop() {
            for entry in fs::read_dir(here).expect("folder").flatten() {
                if entry.path().is_dir() {
                    pending.push(entry.path());
                    continue;
                }
                let name = entry.file_name().into_string().expect("name");
                assert!(!name.contains("private"), "{name}");
                let bytes = fs::read(entry.path()).expect("file");
                assert!(!bytes.windows(6).any(|part| part == b"needle"), "{name}");
                let text = String::from_utf8_lossy(&bytes);
                assert!(!text.contains("private"), "{name} names the key");
            }
        }
    }

    #[test]
    fn a_backup_over_usb_leaves_out_what_keeps_somebody_signed_in() {
        let base = signed_in("private-usb");
        let folder = base.join("copy");
        super::from_volume_using(&base.join("mnt/onboard"), &folder, &key()).expect("backup");
        let manifest = fs::read_to_string(folder.join(MANIFEST)).expect("manifest");
        holds_only_the_history(&folder, &parse_manifest(&manifest).expect("entries"));
        let _ = fs::remove_dir_all(base);
    }

    #[cfg(unix)]
    #[test]
    fn a_backup_over_wifi_leaves_out_what_keeps_somebody_signed_in() {
        let base = signed_in("private-wifi");
        let folders: Vec<String> = crate::setup::OWNER_FOLDERS
            .iter()
            .map(|folder| (*folder).to_owned())
            .collect();
        let script = super::copy_script(&folders);
        assert!(!script.contains("/usr/"), "{script}");
        let output = std::process::Command::new("/bin/sh")
            .env("COPYFILE_DISABLE", "1")
            .arg("-c")
            .arg(script.replace("/mnt/", &format!("{}/mnt/", base.to_string_lossy())))
            .output()
            .expect("sh");
        assert!(output.status.success());
        let folder = base.join("copy");
        let super::Unpacked {
            entries, left_out, ..
        } = unpack(&output.stdout[..], &folder, &mut quiet()).expect("archive");
        // Said by the reader too, or the owner is told the copy is short.
        assert_eq!(left_out, 2);
        let said = String::from_utf8_lossy(&output.stderr);
        let counted = said
            .lines()
            .find_map(|line| line.strip_prefix("kobo-backup: files="));
        assert_eq!(counted.map(str::trim), Some("3"));
        holds_only_the_history(&folder, &entries);
        let _ = fs::remove_dir_all(base);
    }

    const SEED: [u8; 32] = [5; 32];

    fn key() -> Ed25519PublicKey {
        derive_public_key(&SEED).expect("fixture key")
    }

    /// A catalog cache entry publishing `builds`, signed by `seed`.
    fn catalog(builds: &[(&str, &str)], seed: &[u8; 32]) -> (Vec<u8>, Vec<u8>) {
        let entries: Vec<String> = builds
            .iter()
            .map(|(id, binary)| {
                format!(r#"{{"manifest":{{"id":"{id}","binary_sha256":"{binary}"}}}}"#)
            })
            .collect();
        let json = format!(
            r#"{{"format_version":1,"entries":[{}]}}"#,
            entries.join(",")
        )
        .into_bytes();
        let signature = format!("{}\n", sign(&json, seed).expect("signature")).into_bytes();
        (json, signature)
    }

    fn listing() -> AppsListing {
        let mut listing = AppsListing::default();
        for (name, inside) in [
            ("feeds", vec!["bin", "manifest.json", "manifest.json.sig"]),
            ("feeds.prev", vec!["bin", "manifest.json"]),
            ("mine", vec!["bin", "manifest.json"]),
            ("stale", vec!["bin", "manifest.json"]),
        ] {
            listing.folders.insert(
                name.to_owned(),
                inside.into_iter().map(str::to_owned).collect(),
            );
        }
        listing.others.push("._feeds".to_owned());
        listing.manifests.insert(
            "feeds".to_owned(),
            br#"{"id":"feeds","version":"1.2.0","binary_sha256":"aa"}"#.to_vec(),
        );
        listing.manifests.insert(
            "mine".to_owned(),
            br#"{"id":"mine","version":"0.1.0","binary_sha256":"bb"}"#.to_vec(),
        );
        listing.manifests.insert(
            "stale".to_owned(),
            br#"{"id":"stale","version":"0.9.0","binary_sha256":"old"}"#.to_vec(),
        );
        listing
    }

    #[test]
    fn only_a_build_a_verified_catalog_publishes_has_its_program_left_out() {
        let mut listing = listing();
        listing
            .catalogs
            .push(catalog(&[("feeds", "aa"), ("stale", "new")], &SEED));
        // A catalog that does not verify vouches for nothing, whatever it says.
        listing.catalogs.push(catalog(&[("mine", "bb")], &[6; 32]));
        let choices = choose_apps(&listing, &key());
        let stored: Vec<(&str, bool)> = choices
            .iter()
            .map(|choice| (choice.name.as_str(), choice.store))
            .collect();
        assert_eq!(
            stored,
            [("feeds", true), ("mine", false), ("stale", false)],
            "an older build than the Store has is kept whole, as is anything unsigned"
        );
        let skip = left_out(&listing, &choices);
        assert_eq!(
            skip.into_iter().collect::<Vec<_>>(),
            ["apps/feeds.prev", "apps/feeds/bin"]
        );
        let paths = copy_paths(&listing, &left_out(&listing, &choices));
        assert_eq!(
            paths,
            [
                "secrets",
                "trust",
                "state",
                "data",
                "store",
                "dictionaries",
                "sync",
                "apps/._feeds",
                "apps/feeds/manifest.json",
                "apps/feeds/manifest.json.sig",
                "apps/mine",
                "apps/stale",
            ]
        );
    }

    #[test]
    fn the_apps_list_reads_back_as_written_and_refuses_what_it_cannot_read() {
        let choices = vec![
            AppChoice {
                name: "feeds".to_owned(),
                version: "1.2.0".to_owned(),
                binary_sha256: "aa".to_owned(),
                store: true,
            },
            AppChoice {
                name: "mine".to_owned(),
                version: "-".to_owned(),
                binary_sha256: "-".to_owned(),
                store: false,
            },
        ];
        assert_eq!(
            parse_apps(&super::apps_text(&choices)).expect("read"),
            choices
        );
        assert!(parse_apps("feeds\t1\taa\tmaybe\n").is_err());
        assert!(parse_apps("../x\t1\taa\tkept\n").is_err());
    }

    #[test]
    fn what_the_reader_says_about_its_apps_is_read_back_whole() {
        let mut said = Vec::new();
        said.extend_from_slice(b"dir\tfeeds\nin\tfeeds\tbin\nin\tfeeds\tmanifest.json\n");
        let manifest = br#"{"id":"feeds","binary_sha256":"aa"}"#;
        said.extend_from_slice(
            format!("file\tapps/feeds/manifest.json\t{}\n", manifest.len()).as_bytes(),
        );
        said.extend_from_slice(manifest);
        said.extend_from_slice(b"\nother\t._feeds\n");
        let (json, signature) = catalog(&[("feeds", "aa")], &SEED);
        for (path, body) in [
            ("store/catalog/catalog.json", &json),
            ("store/catalog/catalog.json.sig", &signature),
        ] {
            said.extend_from_slice(format!("file\t{path}\t{}\n", body.len()).as_bytes());
            said.extend_from_slice(body);
            said.push(b'\n');
        }
        let listing = super::parse_listing(&said);
        assert_eq!(listing.folders["feeds"], ["bin", "manifest.json"]);
        assert_eq!(listing.manifests["feeds"], manifest);
        assert_eq!(listing.others, ["._feeds"]);
        assert_eq!(listing.catalogs, [(json, signature)]);
        assert!(choose_apps(&listing, &key())[0].store);
    }

    #[cfg(unix)]
    #[test]
    fn every_folder_and_file_of_a_backup_is_readable_by_this_user_alone() {
        use std::os::unix::fs::PermissionsExt;
        let base = scratch("private");
        let installation = base.join("volume/.adds/cobalt");
        fs::create_dir_all(installation.join("secrets")).expect("secrets");
        fs::write(installation.join("secrets/feeds.token"), b"token").expect("token");
        fs::create_dir_all(installation.join("state/feeds")).expect("state");
        fs::write(installation.join("state/feeds/read.json"), b"{}").expect("state");
        let folder = base.join("elsewhere/N418/20261203T091507Z");
        super::from_volume_using(&base.join("volume"), &folder, &key()).expect("backup");
        let mut pending = vec![base.join("elsewhere")];
        let mut seen = 0;
        while let Some(here) = pending.pop() {
            let mode = fs::metadata(&here).expect("folder").permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "{}", here.display());
            for item in fs::read_dir(&here).expect("list").flatten() {
                if item.file_type().expect("kind").is_dir() {
                    pending.push(item.path());
                } else {
                    let mode = item.metadata().expect("file").permissions().mode() & 0o777;
                    assert_eq!(mode, 0o600, "{}", item.path().display());
                    seen += 1;
                }
            }
        }
        assert_eq!(seen, 4, "two files, the manifest and the apps list");
        let _ = fs::remove_dir_all(base);
    }

    #[cfg(unix)]
    #[test]
    fn the_reader_lists_its_apps_and_sends_all_but_the_programs_the_store_has() {
        let base = scratch("listing-script");
        let installation = base.join(".adds/cobalt");
        let manifest = br#"{"id":"feeds","version":"1.2.0","binary_sha256":"aa"}"#;
        let files: [(&str, &[u8]); 5] = [
            ("apps/feeds/manifest.json", &manifest[..]),
            ("apps/feeds/bin/kobo-feeds", b"program"),
            ("apps/feeds.prev/bin/kobo-feeds", b"older program"),
            ("apps/mine/bin/kobo-mine", b"mine"),
            ("state/feeds/read.json", b"{}"),
        ];
        for (path, body) in files {
            let path = installation.join(path);
            fs::create_dir_all(path.parent().expect("parent")).expect("folders");
            fs::write(path, body).expect("file");
        }
        let (json, signature) = catalog(&[("feeds", "aa")], &SEED);
        fs::create_dir_all(installation.join("store/catalog")).expect("store");
        fs::write(installation.join("store/catalog/catalog.json"), &json).expect("catalog");
        fs::write(
            installation.join("store/catalog/catalog.json.sig"),
            &signature,
        )
        .expect("signature");
        let here = |script: String| {
            script.replace("/mnt/onboard/", &format!("{}/", base.to_string_lossy()))
        };
        let listed = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(here(super::listing_script()))
            .output()
            .expect("sh");
        assert!(listed.status.success());
        let listing = super::parse_listing(&listed.stdout);
        let choices = choose_apps(&listing, &key());
        let paths = copy_paths(&listing, &left_out(&listing, &choices));
        let sent = std::process::Command::new("/bin/sh")
            .env("COPYFILE_DISABLE", "1")
            .arg("-c")
            .arg(here(super::copy_script(&paths)))
            .output()
            .expect("sh");
        assert!(sent.status.success());
        let super::Unpacked { entries, .. } =
            unpack(&sent.stdout[..], &base.join("copy"), &mut quiet()).expect("archive");
        let mut copied: Vec<String> = entries.into_iter().map(|entry| entry.path).collect();
        copied.sort();
        assert_eq!(
            copied,
            [
                "apps/feeds/manifest.json",
                "apps/mine/bin/kobo-mine",
                "state/feeds/read.json",
                "store/catalog/catalog.json",
                "store/catalog/catalog.json.sig",
            ]
        );
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn the_reader_shows_a_backup_notice_that_says_how_much_went_where() {
        let base = scratch("notice");
        super::announce_on_volume(&base, &super::notice_record(246_000_000, "Studio", 1_000))
            .expect("announced");
        let notices = base.join(".adds/cobalt/state/notices");
        let mut kept = kobod::notices::Notices::open(&notices);
        assert_eq!(
            kept.collect(2_000_000),
            (1, 0),
            "the runtime takes it as a notice"
        );
        let list = kept.list(&base, false, kobod::notices::builtin_mark);
        assert_eq!(list.entries.len(), 1);
        assert_eq!(list.entries[0].heading, "Backed up");
        assert_eq!(list.entries[0].title, "246.0 MB copied to Studio");
        assert_eq!(list.entries[0].glyph, kobo_ui::Glyph::Settings);
        assert_eq!(
            list.entries[0].target,
            kobo_protocol::NoticeTarget::Nothing,
            "a tap on it opens nothing"
        );
        assert_eq!(
            list.entries[0].at, 1_000_000,
            "it says when the backup was made"
        );
        let _ = fs::remove_dir_all(base);
    }
}
