//! What an app offers its owner's computer when they choose Export, read by
//! the SDK that writes it, the runtime that puts a copy on the reader's disk
//! and the `kobo export` command that receives it.
use kobo_json::{ObjectBuilder, Value};

pub const OFFER_KEY: &str = "cobalt-export";
pub const MAX_OFFER_BYTES: usize = 4096;
pub const MAX_EXPORT_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Text,
    Markdown,
    Png,
    Jpeg,
}
impl Format {
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Text => "txt",
            Self::Markdown => "md",
            Self::Png => "png",
            Self::Jpeg => "jpg",
        }
    }
}

/// Metadata only. The digest is the sole shelf path a receiver may read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Offer {
    pub title: String,
    pub format: Format,
    pub digest: String,
    pub bytes: usize,
}
fn schema() -> kobo_state::record::Schema {
    kobo_state::record::Schema::new("cobalt.export", 1, MAX_OFFER_BYTES)
        .expect("fixed export schema")
}
impl Offer {
    /// The record an app saves under [`OFFER_KEY`].
    ///
    /// # Errors
    /// Refuses an offer too large for its record.
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        schema()
            .encode(
                &ObjectBuilder::new()
                    .set("title", self.title.as_str())
                    .set("format", self.format.extension())
                    .set("sha256", self.digest.as_str())
                    .set("bytes", self.bytes.to_string())
                    .build(),
            )
            .map_err(|error| error.to_string())
    }
    /// Read metadata without accepting any path or filename from the app.
    ///
    /// # Errors
    /// Refuses corrupt, newer, oversized or incomplete offers.
    pub fn restore(bytes: &[u8]) -> Result<Self, String> {
        let restored = schema()
            .restore(Some(bytes), |_, _| {
                Err(kobo_state::record::Error::MigrationUnavailable)
            })
            .map_err(|error| error.to_string())?
            .ok_or("Choose Export in the app first.")?;
        let field = |key| {
            restored
                .payload
                .get(key)
                .and_then(Value::as_str)
                .ok_or("This export offer is incomplete.")
        };
        let format = match field("format")? {
            "txt" => Format::Text,
            "md" => Format::Markdown,
            "png" => Format::Png,
            "jpg" => Format::Jpeg,
            _ => return Err("Update Cobalt to receive this file format.".into()),
        };
        let offer = Self {
            title: field("title")?.into(),
            format,
            digest: field("sha256")?.into(),
            bytes: field("bytes")?
                .parse()
                .map_err(|_| "The export size is invalid.")?,
        };
        if offer.title.is_empty()
            || offer.title.len() > 256
            || offer.title.chars().any(char::is_control)
            || offer.digest.len() != 64
            || !offer
                .digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || offer.bytes == 0
            || offer.bytes > MAX_EXPORT_BYTES
        {
            return Err("This export offer is invalid.".into());
        }
        Ok(offer)
    }
    /// A receiver must verify all bytes before publishing a completed file.
    #[must_use]
    pub fn matches(&self, bytes: &[u8]) -> bool {
        bytes.len() == self.bytes && kobo_net::sha256::hex_digest(bytes) == self.digest
    }
}

/// The folder on the reader's own disk that holds a readable copy of every
/// export, under a folder named for the app that made it.
pub const DISK_FOLDER: &str = "Cobalt";

/// Puts a copy of an offered export in `folder`, named after its title, where
/// the owner finds it when they connect the reader to a computer by USB.
///
/// The offer is the record the app saved under [`OFFER_KEY`], and the bytes
/// are read from the app's shelf by the digest that record names, then
/// checked against it, so neither a path nor a file name is ever taken from
/// the app. An existing file is never replaced: the copy is the same file
/// when the bytes are the same, and otherwise takes the next free name with
/// a number after the title. Like a shelf write, it is refused when it would
/// leave the stock reader's library less than [`kobo_protocol::SHELF_RESERVE`].
///
/// # Errors
/// Refuses an invalid offer, a shelf copy that is missing or does not match
/// it, a disk without room, and a folder that cannot be written.
pub fn copy_to_disk(
    offer: &[u8],
    shelf: &std::path::Path,
    folder: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    use std::io::Read;
    let offer = Offer::restore(offer)?;
    let source = shelf.join(&offer.digest);
    let metadata = std::fs::symlink_metadata(&source).map_err(|error| error.to_string())?;
    if !metadata.file_type().is_file() {
        return Err("The saved copy is not a file.".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&source)
        .and_then(|file| file.take(offer.bytes as u64 + 1).read_to_end(&mut bytes))
        .map_err(|error| error.to_string())?;
    if !offer.matches(&bytes) {
        return Err("The saved copy does not match what was offered.".into());
    }
    let stem = disk_name(&offer.title);
    let extension = offer.format.extension();
    for number in 1..=99 {
        let name = if number == 1 {
            format!("{stem}.{extension}")
        } else {
            format!("{stem} {number}.{extension}")
        };
        let destination = folder.join(&name);
        match same_file(&destination, &bytes) {
            Ok(true) => return Ok(destination),
            Ok(false) => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
        if !crate::shelf::room_for(folder, bytes.len() as u64) {
            return Err("The reader does not have room for another copy.".into());
        }
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        match publish(folder, &name, &bytes) {
            Ok(()) => return Ok(destination),
            // Taken since it was looked at, so the next name is tried.
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("There are too many copies with this name already.".into())
}

/// Whether the file at `path` holds exactly `bytes`, reading no more of it
/// than that: a file put there by the owner can be any size.
fn same_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<bool> {
    use std::io::Read;
    let metadata = std::fs::symlink_metadata(path)?;
    if !metadata.file_type().is_file() || metadata.len() != bytes.len() as u64 {
        return Ok(false);
    }
    let mut existing = Vec::with_capacity(bytes.len());
    std::fs::File::open(path)?
        .take(bytes.len() as u64 + 1)
        .read_to_end(&mut existing)?;
    Ok(existing == bytes)
}

/// Writes `bytes` as `name` in `folder` without ever replacing a file.
///
/// The name is claimed first with an exclusive create, which fails if
/// anything has it, and only then filled by renaming a finished copy over
/// that empty claim, so the file never shows half written. The reader's FAT
/// disk has no hard links, which would do both in one step.
fn publish(folder: &std::path::Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let destination = folder.join(name);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&destination)?;
    let part = folder.join(format!(".{name}.part"));
    let written = std::fs::File::create(&part)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&part, &destination));
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
        let _ = std::fs::remove_file(&destination);
    }
    written
}

/// Names Windows keeps for devices, which a file cannot be called whatever
/// follows them.
const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// A title as a file or folder name the reader's FAT disk and any computer
/// accept: no separators, reserved characters or control characters, not
/// hidden, no trailing dot or space, which Windows drops, and not a name
/// Windows keeps for a device.
#[must_use]
pub fn disk_name(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let visible = cleaned.trim_start_matches(['.', ' ']);
    let clipped: String = visible.chars().take(100).collect();
    let trimmed = clipped.trim_end_matches(['.', ' ']);
    if trimmed.is_empty() {
        return "Export".to_owned();
    }
    let device = trimmed.split('.').next().unwrap_or(trimmed).trim_end();
    if RESERVED
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(device))
    {
        return format!("Export {trimmed}");
    }
    trimmed.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "cobalt-policy-export-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("shelf")).expect("a shelf");
        path
    }

    fn offered(root: &std::path::Path, title: &str, bytes: &[u8]) -> Vec<u8> {
        let digest = kobo_net::sha256::hex_digest(bytes);
        std::fs::write(root.join("shelf").join(&digest), bytes).expect("the shelf copy");
        Offer {
            title: title.to_owned(),
            format: Format::Text,
            digest,
            bytes: bytes.len(),
        }
        .encode()
        .expect("an offer")
    }

    #[test]
    fn an_export_lands_on_the_disk_under_its_title() {
        let root = folder("title");
        let offer = offered(&root, "Letter to Ana", b"Dear Ana,\n");
        let disk = root.join("Cobalt").join("Draft");
        let copy = copy_to_disk(&offer, &root.join("shelf"), &disk).expect("a copy");
        assert_eq!(copy, disk.join("Letter to Ana.txt"));
        assert_eq!(std::fs::read(&copy).expect("its bytes"), b"Dear Ana,\n");
        assert_eq!(
            copy_to_disk(&offer, &root.join("shelf"), &disk).expect("the same copy"),
            copy,
            "the same bytes again are the same file"
        );
        assert_eq!(std::fs::read_dir(&disk).expect("the folder").count(), 1);
    }

    #[test]
    fn a_different_copy_with_the_same_title_never_replaces_the_first() {
        let root = folder("again");
        let disk = root.join("Cobalt").join("Draft");
        let first = offered(&root, "Notes", b"one\n");
        let second = offered(&root, "Notes", b"two\n");
        copy_to_disk(&first, &root.join("shelf"), &disk).expect("the first");
        let copy = copy_to_disk(&second, &root.join("shelf"), &disk).expect("the second");
        assert_eq!(copy, disk.join("Notes 2.txt"));
        assert_eq!(
            std::fs::read(disk.join("Notes.txt")).expect("kept"),
            b"one\n"
        );
    }

    #[test]
    fn a_shelf_copy_that_does_not_match_its_offer_is_not_copied() {
        let root = folder("changed");
        let offer = offered(&root, "Notes", b"one\n");
        let digest = kobo_net::sha256::hex_digest(b"one\n");
        std::fs::write(root.join("shelf").join(digest), b"two\n").expect("changed");
        let disk = root.join("Cobalt").join("Draft");
        assert!(copy_to_disk(&offer, &root.join("shelf"), &disk).is_err());
        assert!(!disk.exists());
    }

    #[test]
    fn a_title_becomes_a_name_every_disk_takes() {
        assert_eq!(disk_name("a/b: c?"), "a b c");
        assert_eq!(disk_name("..hidden"), "hidden");
        assert_eq!(disk_name("ends with dots..."), "ends with dots");
        assert_eq!(disk_name("  \t "), "Export");
        assert_eq!(disk_name(&"x".repeat(300)).len(), 100);
        assert_eq!(disk_name(".. .Notes"), "Notes", "never hidden");
        assert_eq!(disk_name("con"), "Export con");
        assert_eq!(disk_name("LPT1.draft"), "Export LPT1.draft");
        assert_eq!(disk_name("Console"), "Console");
    }

    #[test]
    fn a_large_file_of_the_owners_in_the_way_is_passed_by_unread() {
        let root = folder("large");
        let disk = root.join("Cobalt").join("Draft");
        std::fs::create_dir_all(&disk).expect("the folder");
        std::fs::write(disk.join("Notes.txt"), vec![b'x'; 1 << 20]).expect("the owner's file");
        let offer = offered(&root, "Notes", b"one\n");
        let copy = copy_to_disk(&offer, &root.join("shelf"), &disk).expect("a copy");
        assert_eq!(copy, disk.join("Notes 2.txt"));
        assert_eq!(
            std::fs::metadata(disk.join("Notes.txt"))
                .expect("kept")
                .len(),
            1 << 20
        );
    }

    #[test]
    fn a_name_that_is_already_taken_is_never_written_over() {
        let root = folder("claimed");
        let disk = root.join("Cobalt").join("Draft");
        std::fs::create_dir_all(&disk).expect("the folder");
        std::fs::write(disk.join("Notes.txt"), b"theirs").expect("someone else's file");
        assert_eq!(
            publish(&disk, "Notes.txt", b"mine").map_err(|error| error.kind()),
            Err(std::io::ErrorKind::AlreadyExists)
        );
        assert_eq!(
            std::fs::read(disk.join("Notes.txt")).expect("kept"),
            b"theirs"
        );
        assert_eq!(
            std::fs::read_dir(&disk).expect("the folder").count(),
            1,
            "no part left"
        );
    }
}
