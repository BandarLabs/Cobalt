//! The stock reader's settings file, and putting back what setup once changed
//! in it.
//!
//! Until December 2026 `kobo setup` turned on the reader's `ForceWifiOn`
//! developer setting and raised its sleep timer to ninety minutes, so that a
//! reader put down after setup was still on the network when the computer
//! next looked for it. Neither is needed any more: Cobalt sleeps in place and
//! wakes back into itself, and whatever the computer sends waits in a queue
//! until the reader answers. Keeping Wi-Fi up and the reader awake only cost
//! the owner battery they had not asked to spend.
//!
//! Setup kept the owner's original values in a record on the reader before
//! changing anything. Both the command line, at the next setup or undo, and
//! the runtime, at the next session, use that record to put the originals
//! back, so this is the one place that reads it and the one place that edits
//! the settings file for it. An owner who wants the reader always reachable
//! turns it on again with `kobo session --wifi-always-on on`, which deletes
//! the record, so that choice is never undone here.

use std::fs;
use std::io::{Read, Write};
use std::path::Path;

/// The stock reader's settings file, in Qt's INI dialect, relative to the
/// book partition.
pub const SETTINGS: &str = ".kobo/Kobo/Kobo eReader.conf";

/// Where setup kept the owner's values from before it changed them, relative
/// to the book partition.
pub const SETUP_RECORD: &str = ".adds/cobalt/state/setup-settings-v1.json";

/// Left once a reader's settings have been looked at for what older setups
/// forced, so the look happens once and a later choice of the owner's, made
/// from the computer, is never taken for one of setup's.
pub const SETUP_CHECKED: &str = ".adds/cobalt/state/setup-settings-checked";

/// The settings older versions of `kobo setup` applied, as section, key and
/// value, in the order the record lists them.
///
/// `ForceWifiOn` kept the radio up while the reader was awake, and
/// `AutoSleepMinutes` was the reader's own suspend timer, raised so the
/// reader stayed awake long enough to install and test on. The record has to
/// match this list row for row before anything is put back, so a record from
/// some other version is refused rather than half applied.
pub const SETUP_APPLIED: &[(&str, &str, &str)] = &[
    ("DeveloperSettings", "ForceWifiOn", "true"),
    ("PowerOptions", "AutoSleepMinutes", "90"),
];

/// The largest settings file this will read. The reader's own file is a few
/// tens of kilobytes; a megabyte means something else is there.
const MAX_SETTINGS: u64 = 1024 * 1024;

/// The largest setup record this will read. A genuine one is a few hundred
/// bytes.
const MAX_RECORD: u64 = 16 * 1024;

/// The longest original value the record may carry. Setup refused to record
/// anything longer, so a longer one did not come from setup.
const MAX_PREVIOUS: usize = 2048;

/// Sets one key in one section of a Qt INI file, preserving everything else.
///
/// The reader's settings file holds several hundred keys it wrote itself, and
/// an edit that reformats them is an edit that loses one. So this is a line
/// editor, not a parser: every line it does not recognise comes out exactly
/// as it went in, in the same order.
#[must_use]
pub fn set_setting(text: &str, section: &str, key: &str, value: &str) -> String {
    let header = format!("[{section}]");
    let assignment = format!("{key}={value}");
    let mut out: Vec<String> = Vec::new();
    let mut inside = false;
    let mut written = false;

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if inside && !written {
                push_into_section(&mut out, assignment.clone());
                written = true;
            }
            inside = trimmed == header;
            out.push(line.to_owned());
            continue;
        }
        if inside && !written && names_key(line, key) {
            out.push(assignment.clone());
            written = true;
            continue;
        }
        out.push(line.to_owned());
    }

    if !written {
        if inside {
            push_into_section(&mut out, assignment);
        } else {
            if !out.last().is_none_or(|last| last.trim().is_empty()) {
                out.push(String::new());
            }
            out.push(header);
            out.push(assignment);
        }
    }

    let mut joined = out.join("\n");
    joined.push('\n');
    joined
}

/// Removes one key from one section, leaving everything else alone.
#[must_use]
pub fn clear_setting(text: &str, section: &str, key: &str) -> String {
    let header = format!("[{section}]");
    let mut out: Vec<String> = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            inside = trimmed == header;
        } else if inside && names_key(line, key) {
            continue;
        }
        out.push(line.to_owned());
    }
    let mut joined = out.join("\n");
    joined.push('\n');
    joined
}

/// The value one key holds in one section, exactly as written after the
/// equals sign.
///
/// # Errors
///
/// When the key appears more than once in the section. The reader would use
/// one of them and this cannot know which, so it is safer to change neither.
pub fn setting_value(text: &str, section: &str, key: &str) -> Result<Option<String>, String> {
    let header = format!("[{section}]");
    let mut inside = false;
    let mut found = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            inside = trimmed == header;
        } else if inside && names_key(line, key) {
            if found.is_some() {
                return Err(format!("{section}/{key} appears more than once"));
            }
            found = line.split_once('=').map(|(_, value)| value.to_owned());
        }
    }
    Ok(found)
}

/// True when a line assigns the named key.
fn names_key(line: &str, key: &str) -> bool {
    line.split_once('=')
        .is_some_and(|(name, _)| name.trim() == key)
}

/// Appends to a section that has just ended, above any blank lines closing it.
fn push_into_section(out: &mut Vec<String>, assignment: String) {
    let mut blanks = 0;
    while out
        .last()
        .is_some_and(|last| last.trim().is_empty() && blanks < out.len())
    {
        out.pop();
        blanks += 1;
    }
    out.push(assignment);
    for _ in 0..blanks {
        out.push(String::new());
    }
}

/// The original value of each setting in [`SETUP_APPLIED`], from a setup
/// record, where `None` means the key was absent before setup.
///
/// # Errors
///
/// When the record is not one setup wrote for exactly this list.
pub fn decode_record(text: &str) -> Result<Vec<Option<String>>, String> {
    let invalid = || "the setup record could not be read".to_owned();
    let data = kobo_json::parse(text).map_err(|_| invalid())?;
    if data.get("version").and_then(kobo_json::Value::as_i64) != Some(1) {
        return Err(invalid());
    }
    let rows = data
        .get("settings")
        .and_then(kobo_json::Value::as_array)
        .ok_or_else(invalid)?;
    if rows.len() != SETUP_APPLIED.len() {
        return Err(invalid());
    }
    rows.iter()
        .zip(SETUP_APPLIED)
        .map(|(row, (section, key, applied))| {
            let field = |name| row.get(name).and_then(kobo_json::Value::as_str);
            if field("section") != Some(section)
                || field("key") != Some(key)
                || field("applied") != Some(applied)
            {
                return Err(invalid());
            }
            match row.get("previous") {
                Some(kobo_json::Value::Null) => Ok(None),
                Some(kobo_json::Value::String(value))
                    if value.len() <= MAX_PREVIOUS && !value.contains(['\r', '\n']) =>
                {
                    Ok(Some(value.clone()))
                }
                _ => Err(invalid()),
            }
        })
        .collect()
}

/// The settings text with each setting setup applied put back to its
/// original, and the names of the ones that changed.
///
/// Only a key still holding the value setup wrote is put back. Any other
/// value is one the owner chose since, on the reader or from the computer,
/// and that choice is theirs to keep.
///
/// # Errors
///
/// When the record cannot be read or a key appears twice. Nothing is changed
/// then, not even the keys that could have been.
pub fn put_back(settings: &str, record: &str) -> Result<(String, Vec<String>), String> {
    let previous = decode_record(record)?;
    let current = SETUP_APPLIED
        .iter()
        .map(|(section, key, _)| setting_value(settings, section, key))
        .collect::<Result<Vec<_>, _>>()?;
    let mut edited = settings.to_owned();
    let mut changed = Vec::new();
    for (((section, key, applied), current), previous) in
        SETUP_APPLIED.iter().zip(current).zip(previous)
    {
        if current.as_deref() != Some(applied) {
            continue;
        }
        // A setup run over an earlier one recorded what the earlier one had
        // forced as the owner's own value, so a record that says the value
        // was already the applied one is no evidence the owner chose it. The
        // key goes back to the reader's own default.
        let previous = previous.filter(|value| value != applied);
        let next = match previous {
            Some(previous) => set_setting(&edited, section, key, &previous),
            None => clear_setting(&edited, section, key),
        };
        if next != edited {
            changed.push(format!("{section}/{key}"));
            edited = next;
        }
    }
    Ok((edited, changed))
}

/// Puts back the settings an earlier setup changed on the reader whose book
/// partition is at `volume`, then deletes the record.
///
/// Answers `None` when there is no record, which is every reader set up
/// since setup stopped changing these settings and every reader already put
/// back. Otherwise answers the keys that changed, which may be none when the
/// owner had changed both since.
///
/// The settings file is written beside and renamed over, and the record is
/// deleted only once that rename is on disk. A power cut at any point leaves
/// either the old file with the record, which the next attempt finishes, or
/// the new file, which a second attempt leaves alone because nothing in it is
/// still at the applied value.
///
/// # Errors
///
/// When either file cannot be read safely, the record is not one setup wrote,
/// a key appears twice, or a write fails. Nothing is changed and the record
/// is kept for whoever looks next.
pub fn restore_after_setup(volume: &Path) -> Result<Option<Vec<String>>, String> {
    let record_path = volume.join(SETUP_RECORD);
    let Some(record) = read_limited(&record_path, MAX_RECORD)? else {
        return clear_setup_fingerprint(volume);
    };
    let settings_path = volume.join(SETTINGS);
    let settings = read_limited(&settings_path, MAX_SETTINGS)?.unwrap_or_default();
    let (edited, changed) = put_back(&settings, &record)?;
    if edited != settings {
        write_durably(&settings_path, &settings, &edited)?;
    }
    fs::remove_file(&record_path).map_err(|error| format!("remove the setup record: {error}"))?;
    if let Some(folder) = record_path.parent() {
        flush(folder)?;
    }
    mark_checked(volume)?;
    Ok(Some(changed))
}

/// Puts the reader's defaults back on a reader that has no record but still
/// carries exactly what older setups wrote, once.
///
/// Setups before the record existed changed both keys and kept nothing. Both
/// at once, at exactly those values, is setup's mark rather than a choice:
/// the reader's own screens never offer a ninety minute sleep, and an owner
/// who keeps Wi-Fi on from the computer changes only that one key. Either
/// alone is left as it is. The marker makes this a single look per reader.
fn clear_setup_fingerprint(volume: &Path) -> Result<Option<Vec<String>>, String> {
    if volume.join(SETUP_CHECKED).exists() {
        return Ok(None);
    }
    let settings_path = volume.join(SETTINGS);
    let Some(settings) = read_limited(&settings_path, MAX_SETTINGS)? else {
        return Ok(None);
    };
    let forced = holds_both_forced_values(&settings)?;
    let mut changed = Vec::new();
    if forced {
        let mut edited = settings.clone();
        for (section, key, _) in SETUP_APPLIED {
            edited = clear_setting(&edited, section, key);
            changed.push(format!("{section}/{key}"));
        }
        write_durably(&settings_path, &settings, &edited)?;
    }
    mark_checked(volume)?;
    Ok(forced.then_some(changed))
}

/// Whether both settings hold the values an earlier setup forced.
fn holds_both_forced_values(settings: &str) -> Result<bool, String> {
    Ok(SETUP_APPLIED
        .iter()
        .map(|(section, key, applied)| {
            setting_value(settings, section, key).map(|value| value.as_deref() == Some(*applied))
        })
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .all(|forced| forced))
}

/// Whether [`restore_after_setup`] would change anything on the reader whose
/// book partition is at `volume`, for a dry run to say so without writing.
///
/// True when a record is waiting, and when a reader with no record and never
/// checked still holds both forced values, which is the reader the cleanup
/// without a record exists for.
///
/// # Errors
///
/// When the settings file cannot be read safely or a key appears twice.
pub fn restore_pending(volume: &Path) -> Result<bool, String> {
    if volume.join(SETUP_RECORD).exists() {
        return Ok(true);
    }
    if volume.join(SETUP_CHECKED).exists() {
        return Ok(false);
    }
    match read_limited(&volume.join(SETTINGS), MAX_SETTINGS)? {
        Some(settings) => holds_both_forced_values(&settings),
        None => Ok(false),
    }
}

/// Leaves the marker that says this reader has been looked at.
fn mark_checked(volume: &Path) -> Result<(), String> {
    let marker = volume.join(SETUP_CHECKED);
    let folder = marker.parent().ok_or("the marker has no folder")?;
    fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    fs::write(&marker, b"").map_err(|error| format!("{}: {error}", marker.display()))?;
    flush(folder)
}

/// Reads a whole regular file of at most `maximum` bytes as text, or `None`
/// when there is no file.
fn read_limited(path: &Path, maximum: u64) -> Result<Option<String>, String> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(metadata) if metadata.file_type().is_file() && metadata.len() <= maximum => {}
        _ => return Err(format!("{} cannot be read safely", path.display())),
    }
    let file = fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(maximum + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if bytes.len() as u64 > maximum {
        return Err(format!("{} is too large", path.display()));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| format!("{} is not text", path.display()))
}

/// Flushes a folder, so a name just renamed or removed in it survives a
/// power cut.
fn flush(folder: &Path) -> Result<(), String> {
    kobo_protocol::durability::sync_directory(folder)
        .map_err(|error| format!("could not finish saving {}: {error}", folder.display()))
}

/// Writes `text` to a file beside `path`, flushes it, and renames it over.
/// Writes `text` beside `path` and renames it over, provided the file still
/// reads as `read_as`.
///
/// The owner can change these settings from the command line or the Mac app
/// while this runs, and a rename made from what was read before their change
/// would quietly undo it. So the file is read again just before the rename,
/// and a file that moved is left alone, with the record kept, for the next
/// look to decide from what is there then.
fn write_durably(path: &Path, read_as: &str, text: &str) -> Result<(), String> {
    let parent = path.parent().ok_or("the settings file has no folder")?;
    let temporary = path.with_extension("cobalt-settings-new");
    match fs::symlink_metadata(&temporary) {
        Ok(metadata) if metadata.file_type().is_file() => {
            fs::remove_file(&temporary).map_err(|error| error.to_string())?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        _ => return Err(format!("{} is in the way", temporary.display())),
    }
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)
        .map_err(|error| format!("{}: {error}", temporary.display()))?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("{}: {error}", temporary.display()))?;
    if read_limited(path, MAX_SETTINGS)?.unwrap_or_default() != read_as {
        let _ignored = fs::remove_file(&temporary);
        return Err(format!(
            "{} changed while its settings were being put back; left as it is",
            path.display()
        ));
    }
    fs::rename(&temporary, path).map_err(|error| format!("{}: {error}", path.display()))?;
    flush(parent)
}

#[cfg(test)]
#[path = "reader_settings_tests.rs"]
mod tests;
