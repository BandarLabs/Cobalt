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

use std::fmt::Write as _;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::thread;

use ring::digest;

use crate::setup::{self, OWNER_FOLDERS};

/// The manifest each backup holds, one `sha256<TAB>size<TAB>path` line per
/// file, sorted by path.
pub const MANIFEST: &str = "manifest.tsv";

/// The usage, with each choice explained.
pub const USAGE: &str = concat!(
    "usage: kobo backup [--device IP | --reader NAME | --volume PATH] [--out DIR]\n",
    "\n",
    "Copies your Cobalt data off the reader to this computer: what apps saved,\n",
    "their keys and accounts, dictionaries and Sync's folders. Nothing on the\n",
    "reader is changed. Each backup gets a folder of its own with a manifest of\n",
    "every file, is checked against it after copying, and is never deleted.\n",
    "\n",
    "  --volume PATH  A reader plugged in over USB, mounted at PATH\n",
    "  --device IP    A reader on Wi-Fi at this address, over SSH\n",
    "  --reader NAME  A reader saved on this computer, over SSH\n",
    "  --out DIR      Where to put the backup folder, instead of\n",
    "                 ~/.local/share/kobo/backups/SERIAL/\n",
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
fn taken(name: &str) -> Option<String> {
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
    let bytes = fs::read_to_string(folder.join(MANIFEST))
        .ok()
        .map_or(0, |text| {
            parse_manifest(&text).iter().map(|entry| entry.size).sum()
        });
    Some(Latest {
        folder,
        taken,
        bytes,
    })
}

/// One file in a backup, as the manifest lists it.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Entry {
    path: String,
    size: u64,
    sha256: String,
}

fn manifest_text(entries: &[Entry]) -> String {
    let mut text = String::new();
    for entry in entries {
        let _ = writeln!(text, "{}\t{}\t{}", entry.sha256, entry.size, entry.path);
    }
    text
}

fn parse_manifest(text: &str) -> Vec<Entry> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            let sha256 = fields.next()?.to_owned();
            let size = fields.next()?.parse().ok()?;
            let path = fields.next()?.to_owned();
            Some(Entry { path, size, sha256 })
        })
        .collect()
}

/// A path inside the backup, accepted only when every part of it is a plain
/// name and the first is an owner folder. Anything else a reader sent is
/// refused rather than written somewhere it was never meant to go.
fn owner_path(path: &str) -> Option<PathBuf> {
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
fn write_new(to: &Path, from: &mut impl Read) -> io::Result<(u64, String)> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)?;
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

fn digest_of(path: &Path) -> io::Result<(u64, String)> {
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

/// Writes the manifest, then reads every file back against it.
fn seal(folder: &Path, mut entries: Vec<Entry>, notes: Vec<String>) -> Result<Backup, String> {
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    let manifest = folder.join(MANIFEST);
    fs::write(&manifest, manifest_text(&entries))
        .map_err(|error| format!("write {}: {error}", manifest.display()))?;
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
    Ok(Backup {
        folder: folder.to_owned(),
        files: entries.len(),
        bytes: entries.iter().map(|entry| entry.size).sum(),
        notes,
    })
}

/// Makes the backup's own folder, which must not exist yet.
fn new_folder(folder: &Path) -> Result<(), String> {
    if let Some(parent) = folder.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    fs::create_dir(folder).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            format!(
                "{} already exists, and a backup never writes over another one",
                folder.display()
            )
        } else {
            format!("create {}: {error}", folder.display())
        }
    })
}

/// Copies the owner folders of a reader plugged in over USB into `folder`.
///
/// # Errors
///
/// When the reader has no Cobalt data, a file cannot be read or written, or
/// the copy does not read back as written.
pub fn from_volume(volume: &Path, folder: &Path) -> Result<Backup, String> {
    if !volume_has_owner_data(volume) {
        return Err(format!(
            "{} has no Cobalt data to back up",
            volume.join(setup::INSTALL_FOLDER).display()
        ));
    }
    new_folder(folder)?;
    let installation = volume.join(setup::INSTALL_FOLDER);
    let mut entries = Vec::new();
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
            fs::create_dir_all(folder.join(&relative))
                .map_err(|error| format!("create {}: {error}", relative.display()))?;
            for item in listing {
                let item = item.map_err(|error| format!("read {}: {error}", here.display()))?;
                let inner = relative.join(item.file_name());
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
                    let (size, sha256) = write_new(&folder.join(&inner), &mut reader)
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
    seal(folder, entries, links_note(&links))
}

/// A relative path with forward slashes, the same on every system.
fn slashed(path: &Path) -> String {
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

/// The script the reader runs: the owner folders that exist, as one tar
/// stream on standard output, with how many files they hold on standard
/// error first.
fn remote_script() -> String {
    format!(
        "cd /mnt/onboard/{} 2>/dev/null || {{ echo 'kobo-backup: no-cobalt' >&2; exit 3; }}\n\
         set --\n\
         for folder in {}; do [ -d \"$folder\" ] && [ ! -L \"$folder\" ] && set -- \"$@\" \"$folder\"; done\n\
         [ $# -gt 0 ] || {{ echo 'kobo-backup: no-owner-data' >&2; exit 4; }}\n\
         echo \"kobo-backup: files=$(find \"$@\" -type f | wc -l)\" >&2\n\
         exec tar -cf - \"$@\"\n",
        setup::INSTALL_FOLDER,
        OWNER_FOLDERS.join(" ")
    )
}

/// Copies the owner folders of a reader on Wi-Fi into `folder`, over SSH.
///
/// The reader streams them as one tar archive, which is unpacked here as it
/// arrives, only into owner folders, and hashed on the way to disk.
///
/// # Errors
///
/// When the reader cannot be reached, has no Cobalt data, sends something
/// that is not a tar archive of owner folders, or the copy does not read
/// back as written.
pub fn over_ssh(remote: &str, folder: &Path) -> Result<Backup, String> {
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
    let script = remote_script();
    let mut stdin = child.stdin.take().ok_or("ssh gave no input")?;
    let writer = thread::spawn(move || stdin.write_all(script.as_bytes()));
    let mut stderr = child.stderr.take().ok_or("ssh gave no error output")?;
    let errors = thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let stdout = child.stdout.take().ok_or("ssh gave no output")?;
    new_folder(folder)?;
    let unpacked = unpack(stdout, folder);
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
    let (entries, links) = unpacked?;
    if !status.success() {
        return Err(format!(
            "the reader stopped sending before the end ({status}): {}",
            said.trim()
        ));
    }
    let mut notes = links_note(&links);
    if let Some(counted) = said
        .lines()
        .find_map(|line| line.strip_prefix("kobo-backup: files="))
        .and_then(|count| count.trim().parse::<usize>().ok())
    {
        if counted != entries.len() {
            notes.push(format!(
                "The reader had {counted} files when the copy began and {} arrived, so \
                 something on it was writing at the time. Run kobo backup again with Cobalt \
                 closed for an exact copy.",
                entries.len()
            ));
        }
    }
    seal(folder, entries, notes)
}

/// Unpacks a tar stream of owner folders into `folder`.
///
/// Regular files and folders are written; links are listed and skipped; any
/// path outside the owner folders stops the copy. Plain ustar with the GNU
/// long-name extension is what the reader's tar writes, and that is what is
/// read.
fn unpack(mut stream: impl Read, folder: &Path) -> Result<(Vec<Entry>, Vec<String>), String> {
    let mut entries = Vec::new();
    let mut links = Vec::new();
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
                let mut body = (&mut stream).take(size);
                let (written, sha256) = write_new(&folder.join(&relative), &mut body)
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
                fs::create_dir_all(folder.join(&relative))
                    .map_err(|error| format!("create {name}: {error}"))?;
            }
            b'1' | b'2' => links.push(name.trim_end_matches('/').to_owned()),
            _ => {}
        }
        skip(&mut stream, size)?;
        skip_padding(&mut stream, size)?;
    }
    Ok((entries, links))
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
    let source = reader_source(&target, volume.as_deref())?;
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
    println!("{}", backup.describe());
    Ok(())
}

/// Picks the reader from the command line: a volume, a target, the one
/// plugged in, or the saved one, in that order. Repair picks the same way.
pub(crate) fn reader_source(
    target: &crate::targets::TargetArgs,
    volume: Option<&Path>,
) -> Result<Source, String> {
    use crate::targets::{DefaultReader, Target};
    if let Some(volume) = volume {
        if !target.is_empty() {
            return Err(crate::console::usage(
                "name the reader once: --volume, or --device or --reader",
            ));
        }
        return setup::read_reader(volume)
            .map(Source::Volume)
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
            1 => return Ok(Source::Volume(mounted.remove(0))),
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
    let (address, saved) = match named {
        Target::Simulator => {
            return Err(crate::console::usage(
                "the simulator keeps no owner data; kobo backup is for a reader",
            ))
        }
        Target::Address(address) => (address, None),
        Target::Nickname(name) => (crate::targets::resolve_nickname(&name)?, Some(name)),
    };
    if !crate::valid_device_host(&address) {
        return Err("device host contains unsupported characters".to_owned());
    }
    let serial = saved
        .and_then(|name| {
            crate::readers::Store::load(&crate::readers::store_path())
                .ok()?
                .find(&name)
                .map(|reader| reader.serial.clone())
        })
        .or_else(|| crate::identify_device(&address).map(|identity| identity.serial))
        .filter(|serial| !serial.is_empty())
        .unwrap_or_else(|| address.clone());
    Ok(Source::Remote { address, serial })
}

#[cfg(test)]
mod tests {
    use super::{
        civil, destination, field_size, from_volume, label, latest, owner_path, parse_manifest,
        size_text, stamp, taken, unpack, volume_has_owner_data, MANIFEST,
    };
    use std::fs;
    use std::path::{Path, PathBuf};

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
        let (entries, links) = unpack(&archive[..], &folder).expect("unpacked");
        assert_eq!(entries.len(), 2);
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
        assert!(unpack(&archive[..], &folder).is_err());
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
        fs::write(installation.join("apps/feeds/state.json"), b"kept").expect("state");
        fs::create_dir_all(installation.join("sync")).expect("sync");
        fs::write(installation.join("sync/out.epub"), vec![7_u8; 3000]).expect("sync file");
        fs::write(installation.join("bin/kobod"), b"program").expect("program");
        assert!(volume_has_owner_data(&volume));

        let root = base.join("backups");
        let folder = super::destination(&root, "N418", 1_796_289_307);
        let backup = from_volume(&volume, &folder).expect("backup");
        assert_eq!(backup.files, 2);
        assert_eq!(backup.bytes, 3004);
        assert!(
            !folder.join("bin").exists(),
            "program files are not the owner's"
        );
        let manifest =
            parse_manifest(&fs::read_to_string(folder.join(MANIFEST)).expect("manifest"));
        assert_eq!(manifest.len(), 2);
        assert_eq!(manifest[0].path, "apps/feeds/state.json");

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
}
