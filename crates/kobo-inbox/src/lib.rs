//! The files `kobo send FILE --to APP` has put on an application's shelf.
//!
//! Each file is kept under a name made from its content, and one list carries
//! the title and type it was sent with. The computer writes the list. The
//! application only reads it, and deletes a file once its own copy is safe.
//! `kobo-comic` has the same idea for Panels, whose list also counts pages.

use kobo_json::{ObjectBuilder, Value};

/// The list's name on the application's shelf.
pub const MANIFEST: &str = "inbox.v1";
pub const MAX_MANIFEST: usize = 64 * 1024;
/// How many files may wait at once.
pub const MAX_WAITING: usize = 64;
const FORMAT: &str = "app-inbox";
const MAX_TITLE_BYTES: usize = 256;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Sent {
    /// The file on the shelf, from [`file_name`].
    pub file: String,
    /// The name it had on the computer, without its folder or extension.
    pub title: String,
    /// Its lowercase extension, such as `pgn`.
    pub kind: String,
    pub bytes: u64,
    pub sha256: String,
}

/// The shelf file content with this digest and extension is sent as.
#[must_use]
pub fn file_name(sha256: &str, kind: &str) -> String {
    format!("sent-{}.{kind}", &sha256[..16.min(sha256.len())])
}

fn valid(sent: &Sent) -> bool {
    sent.sha256.len() == 64
        && sent
            .sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && (1..=16).contains(&sent.kind.len())
        && sent
            .kind
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte.is_ascii_lowercase())
        && sent.file == file_name(&sent.sha256, &sent.kind)
        && !sent.title.trim().is_empty()
        && sent.title.len() <= MAX_TITLE_BYTES
        && !sent.title.chars().any(char::is_control)
}

#[must_use]
pub fn encode(files: &[Sent]) -> Vec<u8> {
    let files: Vec<Value> = files
        .iter()
        .map(|sent| {
            ObjectBuilder::new()
                .set("file", sent.file.as_str())
                .set("title", sent.title.as_str())
                .set("kind", sent.kind.as_str())
                .set("bytes", sent.bytes.to_string())
                .set("sha256", sent.sha256.as_str())
                .build()
        })
        .collect();
    ObjectBuilder::new()
        .set("format", FORMAT)
        .set("version", "1")
        .set("files", files)
        .build()
        .to_json()
        .into_bytes()
}

/// Reads the list back.
///
/// # Errors
///
/// Refuses a list that is too large, is not this format, or names a file the
/// computer could not have written.
pub fn decode(bytes: &[u8]) -> Result<Vec<Sent>, String> {
    const DAMAGED: &str = "The list of sent files is damaged. Send them again.";
    if bytes.len() > MAX_MANIFEST {
        return Err("The list of sent files is too large.".to_owned());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| DAMAGED.to_owned())?;
    let root = kobo_json::parse(text).map_err(|_| DAMAGED.to_owned())?;
    if root.get("format").and_then(Value::as_str) != Some(FORMAT)
        || root.get("version").and_then(Value::as_str) != Some("1")
    {
        return Err("These files came from a newer version of kobo. Update this app.".to_owned());
    }
    root.get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| DAMAGED.to_owned())?
        .iter()
        .take(MAX_WAITING)
        .map(|entry| {
            let text = |key: &str| {
                entry
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            let sent = Sent {
                file: text("file"),
                title: text("title"),
                kind: text("kind"),
                bytes: text("bytes").parse().map_err(|_| DAMAGED.to_owned())?,
                sha256: text("sha256"),
            };
            if valid(&sent) {
                Ok(sent)
            } else {
                Err(DAMAGED.to_owned())
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(title: &str, digit: char) -> Sent {
        let sha256 = digit.to_string().repeat(64);
        Sent {
            file: file_name(&sha256, "pgn"),
            title: title.to_owned(),
            kind: "pgn".to_owned(),
            bytes: 12,
            sha256,
        }
    }

    #[test]
    fn sent_files_keep_their_titles_through_the_list() {
        let files = vec![sent("Hastings 1895", 'a'), sent("My games", 'b')];
        assert_eq!(decode(&encode(&files)), Ok(files));
    }

    #[test]
    fn a_list_naming_a_file_the_computer_could_not_have_written_is_refused() {
        let mut outside = sent("Escape", 'c');
        outside.file = "../state".to_owned();
        assert!(decode(&encode(&[outside])).is_err());
        let mut kind = sent("Fine", 'd');
        kind.kind = "p/n".to_owned();
        assert!(decode(&encode(&[kind])).is_err());
        assert!(decode(b"{}").is_err());
    }
}
