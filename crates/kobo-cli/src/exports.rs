//! Receive an owner-prepared export through the existing paired SSH connection.
use kobo_sdk::exports::{Offer, MAX_OFFER_BYTES, OFFER_KEY};
use std::fs;
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

const USAGE: &str = concat!(
    "Receive the copy you prepared with Export in a reader app.\n\nusage: kobo export --app APP ",
    crate::targets::target_choice!(),
    " --out FOLDER\n\nThe reader keeps its copy. Existing computer files are never replaced.\nFor a reader, use the SSH connection enabled during kobo setup.\n",
    crate::targets::saved_reader_note!(),
);

pub fn command(arguments: &[String]) -> Result<(), String> {
    if super::wants_help(arguments) {
        return super::print_command_help(USAGE);
    }
    let (mut app, mut device, mut output) = (None, None, None);
    let mut simulated = false;
    let mut args = arguments.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--app" if app.is_none() => app = Some(args.next().ok_or(USAGE)?.as_str()),
            "--device" if device.is_none() => device = Some(args.next().ok_or(USAGE)?.as_str()),
            "--out" if output.is_none() => output = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
            "--sim" if !simulated => simulated = true,
            _ => return Err(USAGE.into()),
        }
    }
    let app = app
        .filter(|app| kobo_protocol::valid_app_id(app))
        .ok_or(USAGE)?;
    let output = output.ok_or(USAGE)?;
    if simulated == device.is_some() || device.is_some_and(|host| !super::valid_device_host(host)) {
        return Err(USAGE.into());
    }
    let read_offer = |key: &str, maximum: usize, data: bool| -> Result<Vec<u8>, String> {
        if let Some(host) = device {
            remote_read(host, app, key, maximum, data)
        } else {
            let root = if data {
                kobo_sim::simulated_data_root(app)
            } else {
                kobo_sim::simulated_state_root(app)
            };
            bounded_file(&root.join(key), maximum)
        }
    };
    let (offer, bytes) = receive(app, read_offer)?;
    if !offer.matches(&bytes) {
        return Err("The received copy is incomplete or changed. Choose Export in the app and try again. Your existing files were kept.".into());
    }
    let destination = publish(&output, app, &offer, &bytes)?;
    println!(
        "Saved {}\nThe original remains on your reader.",
        destination.display()
    );
    Ok(())
}

fn receive(
    app: &str,
    read: impl Fn(&str, usize, bool) -> Result<Vec<u8>, String>,
) -> Result<(Offer, Vec<u8>), String> {
    // Inkling predates shelf-backed offers and saves this fixed, small text
    // result in its private state. Never derive a reader path from its content.
    if app == "inkling" {
        let bytes = read("export-result.txt", 4096, false)?;
        if bytes.len() > 4096
            || !std::str::from_utf8(&bytes)
                .is_ok_and(|text| text.starts_with("Inkling, ") && text.ends_with('\n'))
        {
            return Err(
                "The Inkling result is incomplete or invalid. Choose Export in the app again."
                    .into(),
            );
        }
        let offer = Offer {
            title: "Inkling result".into(),
            format: kobo_sdk::exports::Format::Text,
            digest: kobo_net::sha256::hex_digest(&bytes),
            bytes: bytes.len(),
        };
        return Ok((offer, bytes));
    }
    let offer = Offer::restore(&read(OFFER_KEY, MAX_OFFER_BYTES, false)?)?;
    let bytes = read(&offer.digest, offer.bytes, true)?;
    Ok((offer, bytes))
}

pub(crate) fn bounded_file(path: &Path, maximum: usize) -> Result<Vec<u8>, String> {
    let before = fs::symlink_metadata(path)
        .map_err(|_| "No export is ready. Choose Export in the app first.")?;
    if !before.file_type().is_file() || before.len() > maximum as u64 {
        return Err("The export file is not a supported size or file type.".into());
    }
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let opened = file.metadata().map_err(|error| error.to_string())?;
    // The guard catches the file being swapped between the check and the
    // open. Windows std offers no stable file index, so size plus
    // modification time stand in there; a same-size rewrite within one
    // timestamp tick is not detected on Windows.
    let same = same_file(&before, &opened);
    if !same {
        return Err("The export file changed. Try again.".into());
    }
    let mut bytes = Vec::new();
    file.take(maximum as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > maximum {
        return Err("The export file changed. Try again.".into());
    }
    Ok(bytes)
}

fn remote_script(app: &str, key: &str, maximum: usize, data: bool) -> String {
    // Both path components have been validated; no owner text enters shell code.
    let folder = if data { "data" } else { "state" };
    let root = format!("/mnt/onboard/.adds/cobalt/{folder}");
    let app_root = if data && app == "audiobook" {
        "/mnt/onboard/Audiobooks".to_owned()
    } else {
        format!("{root}/{app}")
    };
    let parents = if data && app == "audiobook" {
        "/mnt/onboard".to_owned()
    } else {
        format!("/mnt/onboard/.adds /mnt/onboard/.adds/cobalt {root}")
    };
    format!("set -e\nfor p in {parents} {app_root}; do test -d \"$p\" && test ! -L \"$p\" || exit 1; done\ntest -f '{app_root}/{key}' && test ! -L '{app_root}/{key}' || exit 1\nhead -c {} '{app_root}/{key}'\n", maximum + 1)
}

fn remote_read(
    host: &str,
    app: &str,
    key: &str,
    maximum: usize,
    data: bool,
) -> Result<Vec<u8>, String> {
    let script = remote_script(app, key, maximum, data);
    receive_script(host, script, maximum)
}

pub(crate) fn receive_script(
    host: &str,
    script: String,
    maximum: usize,
) -> Result<Vec<u8>, String> {
    let mut command = super::remote_shell_command(&format!("root@{host}"));
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not connect to the reader: {error}"))?;
    let stdin = child.stdin.take();
    let mut stdin = super::take_remote_pipe(&mut child, stdin, "stdin")?;
    let stdout = child.stdout.take();
    let stdout = super::take_remote_pipe(&mut child, stdout, "stdout")?;
    let stderr = child.stderr.take();
    let stderr = super::take_remote_pipe(&mut child, stderr, "stderr")?;
    let writer = std::thread::spawn(move || stdin.write_all(script.as_bytes()));
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout
            .take(maximum as u64 + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes)
    });
    let errors = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stderr.take(4096).read_to_end(&mut bytes).map(|_| bytes)
    });
    let status =
        super::wait_for_remote_child(&mut child, "receive export", Duration::from_secs(60));
    let sent = writer
        .join()
        .map_err(|_| "The connection stopped while requesting the copy.")?;
    let bytes = reader
        .join()
        .map_err(|_| "The connection stopped while receiving the copy.")?
        .map_err(|error| error.to_string())?;
    let _diagnostics = errors.join().map_err(|_| "The connection stopped.")?;
    if status.is_err() || status.is_ok_and(|status| !status.success()) || sent.is_err() {
        return Err("Could not receive this copy. Wake the reader, check its paired connection, and choose Export in the app again.".into());
    }
    if bytes.len() > maximum {
        return Err(
            "The reader returned more data than expected. Existing files were kept.".into(),
        );
    }
    Ok(bytes)
}

pub(crate) fn filename(title: &str, app: &str) -> String {
    let mut name = String::new();
    for character in title.chars().take(80) {
        let character = if character.is_alphanumeric() || matches!(character, '-' | '_' | ' ') {
            character
        } else {
            '_'
        };
        if name.len() + character.len_utf8() > 160 {
            break;
        }
        name.push(character);
    }
    let name = name.trim_matches([' ', '_', '-']);
    if name.is_empty() {
        app.into()
    } else {
        name.into()
    }
}

fn publish(folder: &Path, app: &str, offer: &Offer, bytes: &[u8]) -> Result<PathBuf, String> {
    if !offer.matches(bytes) {
        return Err("The export did not pass its file check.".into());
    }
    fs::create_dir_all(folder)
        .map_err(|error| format!("Could not open the receiving folder: {error}"))?;
    let folder = folder.canonicalize().map_err(|error| error.to_string())?;
    let base = filename(&offer.title, app);
    let temporary = folder.join(format!(
        ".cobalt-export-{}-{}.part",
        std::process::id(),
        offer.digest
    ));
    #[allow(unused_mut)] // Windows has no mode bits to set.
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(&temporary)
        .map_err(|_| "A previous transfer may still be running. Choose another receiving folder or remove its unfinished .part file after checking it.")?;
    let result = (|| {
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|error| format!("The computer could not save this copy: {error}"))?;
        // Publish with a no-replace link. A concurrent export can never overwrite
        // a file that appeared after the existence check.
        for index in 0..100 {
            let suffix = if index == 0 {
                String::new()
            } else {
                format!(" ({})", index + 1)
            };
            let target = folder.join(format!("{base}{suffix}.{}", offer.format.extension()));
            match fs::hard_link(&temporary, &target) {
                Ok(()) => {
                    kobo_protocol::durability::sync_directory(&folder).map_err(|error| format!("The copy was written but its save could not be confirmed: {error}"))?;
                    return Ok(target);
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    if bounded_file(&target, offer.bytes).is_ok_and(|bytes| offer.matches(&bytes)) {
                        // Confirming the copy must not need write access to
                        // it on macOS or Linux, where an owner may have made it
                        // read-only; the shared helper asks for that only on
                        // Windows, whose flush call requires it.
                        kobo_protocol::durability::sync_file(&target)
                            .and_then(|()| kobo_protocol::durability::sync_directory(&folder))
                            .map_err(|error| format!("The copy is present, but its save could not be confirmed: {error}"))?;
                        return Ok(target);
                    }
                }
                Err(error) => return Err(format!("The copy could not be completed in this folder: {error}. Try a folder on your computer's local disk.")),
            }
        }
        Err("This folder already has many files with that title. Choose another folder.".into())
    })();
    drop(file);
    let _cleanup = fs::remove_file(&temporary);
    result
}

#[cfg(unix)]
fn same_file(before: &fs::Metadata, opened: &fs::Metadata) -> bool {
    before.dev() == opened.dev() && before.ino() == opened.ino()
}

/// See the call site: Windows substitutes size and modification time for the
/// device/inode pair, a weaker same-file guard.
#[cfg(not(unix))]
fn same_file(before: &fs::Metadata, opened: &fs::Metadata) -> bool {
    before.len() == opened.len() && before.modified().ok() == opened.modified().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::exports::Format;

    #[test]
    fn inkling_receives_the_apps_plain_state_export_without_an_offer() {
        // Fixture matches Game::export_text for the pinned 2026-09-01 puzzle.
        let bytes = "Inkling, September 1, 2026\nSolved in 2 of 6.\n[G] [R] [A] P× E×\n[G] [R] [A] [V] [Y]\n\nPlayed 1. Won 1.\nSolved in 2: 1\n";
        let (offer, received) = receive("inkling", |key, maximum, data| {
            assert_eq!(key, "export-result.txt");
            assert_eq!(maximum, 4096);
            assert!(!data, "Inkling exports to state, not its data shelf");
            Ok(bytes.as_bytes().to_vec())
        })
        .unwrap();
        assert_eq!(offer.title, "Inkling result");
        assert_eq!(offer.format, Format::Text);
        assert!(offer.matches(bytes.as_bytes()));
        assert_eq!(received, bytes.as_bytes());
    }

    #[test]
    fn inkling_refuses_missing_invalid_and_oversized_result_fixtures() {
        assert!(receive("inkling", |_, _, _| Err("No export is ready".into())).is_err());
        for bytes in [
            Vec::new(),
            b"not an Inkling result\n".to_vec(),
            b"Inkling, September 1, 2026".to_vec(),
            b"Inkling, \xff\n".to_vec(),
            format!("Inkling, {}\n", "x".repeat(4096)).into_bytes(),
        ] {
            assert!(receive("inkling", |_, _, _| Ok(bytes.clone())).is_err());
        }
    }

    #[test]
    fn other_apps_still_require_a_verified_offer() {
        assert!(receive("todo", |key, maximum, data| {
            assert_eq!(key, OFFER_KEY);
            assert_eq!(maximum, MAX_OFFER_BYTES);
            assert!(!data);
            Ok(b"Inkling, September 1, 2026\n".to_vec())
        })
        .is_err());
        let script = remote_script("inkling", "export-result.txt", 4096, false);
        assert!(script.contains("/state/inkling/export-result.txt"));
        assert!(script.contains("test ! -L"));
        assert!(script.contains("head -c 4097"));
        assert!(!script.contains("/data/inkling"));
    }

    #[test]
    fn receive_keeps_existing_files_and_reuses_a_complete_identical_copy() {
        let root =
            std::env::temp_dir().join(format!("cobalt-export-publish-{}", std::process::id()));
        let _ignored = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let bytes = b"A quiet place to read.\n";
        let offer = Offer {
            title: "../../Reading notes".into(),
            format: Format::Text,
            digest: kobo_net::sha256::hex_digest(bytes),
            bytes: bytes.len(),
        };
        fs::write(root.join("Reading notes.txt"), b"Keep my original").unwrap();
        let received = publish(&root, "fieldbook", &offer, bytes).unwrap();
        assert_eq!(received.file_name().unwrap(), "Reading notes (2).txt");
        assert_eq!(fs::read(&received).unwrap(), bytes);
        assert_eq!(
            fs::read(root.join("Reading notes.txt")).unwrap(),
            b"Keep my original"
        );
        assert_eq!(
            publish(&root, "fieldbook", &offer, bytes).unwrap(),
            received
        );
        assert!(publish(
            &root.join("should-not-exist"),
            "fieldbook",
            &offer,
            b"wrong"
        )
        .is_err());
        assert!(!root.join("should-not-exist").exists());
        assert!(!fs::read_dir(&root).unwrap().any(|entry| entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".part")));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn symlinks_and_overlong_sources_are_refused_before_receiving() {
        let root =
            std::env::temp_dir().join(format!("cobalt-export-source-{}", std::process::id()));
        let _ignored = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("original"), b"owner data").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("original"), root.join("link")).unwrap();
            assert!(bounded_file(&root.join("link"), 100).is_err());
        }
        assert!(bounded_file(&root.join("original"), 3).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn command_requires_a_single_explicit_destination_and_known_app_identity() {
        for arguments in [
            vec!["--app", "../secrets", "--sim", "--out", "/tmp"],
            vec![
                "--app",
                "todo",
                "--sim",
                "--device",
                "reader.local",
                "--out",
                "/tmp",
            ],
            vec![
                "--app",
                "todo",
                "--device",
                "reader.local;bad",
                "--out",
                "/tmp",
            ],
            vec!["--app", "todo", "--sim"],
        ] {
            assert!(
                command(&arguments.into_iter().map(str::to_owned).collect::<Vec<_>>()).is_err()
            );
        }
        let script = remote_script("todo", OFFER_KEY, MAX_OFFER_BYTES, false);
        assert!(script.contains("head -c 4097"));
        assert!(script.contains("test ! -L"));
        assert!(script.contains("/state/todo/cobalt-export"));
        assert!(!script.contains("rm "));
    }
}
