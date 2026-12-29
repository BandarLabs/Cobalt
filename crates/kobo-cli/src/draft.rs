//! Read-only Draft sync. The reader owns the writing. Publish a fresh,
//! private revision only when saved content differs. No in-place updates.
use crate::{backup, exports};
use kobo_protocol::{durability::sync_directory, MAX_STORE_KEYS, MAX_STORE_VALUE};
use kobo_state::writing::{piece_key, piece_of, pieces_of, Books, Shelf, BOOKS_KEY, LIST_KEY};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

const USAGE: &str = concat!(
    "usage: kobo draft sync ", crate::targets::target_choice!(), " --out FOLDER [--watch]\n\n",
    "Copy saved books, chapters and loose drafts to a new numbered folder when they change.\n",
    "Existing files and the reader are never changed. --watch checks once a minute until stopped.\n",
    crate::targets::saved_reader_note!()
);
const BAD: &str = "Draft’s saved writing is incomplete or unreadable. Reopen Draft on the reader and check it before syncing. Earlier copies were kept.";
const CHANGING: &str = "Draft changed during sync. Pause typing for a moment and try again.";
type Files = BTreeMap<String, Vec<u8>>;
type Output = BTreeMap<PathBuf, Vec<u8>>;

pub fn command(arguments: &[String]) -> Result<(), String> {
    if super::wants_help(arguments) {
        return super::print_command_help(USAGE);
    }
    let mut args = arguments.iter();
    if args.next().map(String::as_str) != Some("sync") {
        return Err(USAGE.into());
    }
    let (mut device, mut out, mut simulated, mut watch) = (None, None, false, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--device" if device.is_none() => device = Some(args.next().ok_or(USAGE)?.as_str()),
            "--out" if out.is_none() => out = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
            "--sim" if !simulated => simulated = true,
            "--watch" if !watch => watch = true,
            _ => return Err(USAGE.into()),
        }
    }
    let out = out.filter(|p| !p.as_os_str().is_empty()).ok_or(USAGE)?;
    if simulated == device.is_some() || device.is_some_and(|h| !super::valid_device_host(h)) {
        return Err(USAGE.into());
    }
    loop {
        let result = sync(&out, || match device {
            Some(host) => remote(host),
            None => local(&kobo_sim::simulated_state_root("draft")),
        });
        match result {
            Ok((path, new)) => println!(
                "{} {}",
                if new { "Saved" } else { "Up to date in" },
                path.display()
            ),
            Err(reason) if watch => eprintln!("{reason} Retrying in one minute."),
            Err(reason) => return Err(reason),
        }
        if !watch {
            return Ok(());
        }
        std::thread::sleep(Duration::from_secs(60));
    }
}

fn allowed(key: &str) -> bool {
    matches!(key, LIST_KEY | BOOKS_KEY)
        || piece_of(key).is_some_and(|(id, n)| piece_key(id, n) == key && n < MAX_STORE_KEYS)
}

fn local(root: &Path) -> Result<Files, String> {
    let mut files = Files::new();
    for entry in fs::read_dir(root).map_err(|_| "Open Draft in the simulator first.")? {
        let entry = entry.map_err(|_| BAD)?;
        let key = entry.file_name().into_string().map_err(|_| BAD)?;
        if allowed(&key) {
            if files.len() >= MAX_STORE_KEYS {
                return Err(BAD.into());
            }
            files.insert(
                key,
                exports::bounded_file(&entry.path(), MAX_STORE_VALUE).map_err(|_| BAD)?,
            );
        } else if piece_of(&key).is_some() {
            return Err(BAD.into());
        }
    }
    Ok(files)
}

// No owner text, computer path or manuscript titles enter the shell.
// Only the two indexes and numbered text keys may be read.
const SCRIPT: &str = r#"set -eu
for p in /mnt/onboard/.adds /mnt/onboard/.adds/cobalt /mnt/onboard/.adds/cobalt/state /mnt/onboard/.adds/cobalt/state/draft; do
    test -d "$p" && test ! -L "$p" || exit 1
done
cd /mnt/onboard/.adds/cobalt/state/draft
for key in drafts books d[0-9]*.[0-9]*; do
    test ! -L "$key" || exit 1
    test -e "$key" || continue
    case "$key" in
        drafts|books) ;;
        *) case "${key#d}" in *[!0-9.]*|*.*.*) exit 1;; esac ;;
    esac
    test -f "$key" || exit 1
    n=$(wc -c < "$key")
    test "$n" -le 262144 || exit 1
    printf '%s %s\n' "$key" "$n"
    cat "$key"
done
printf 'end\n'
"#;

fn remote(host: &str) -> Result<Files, String> {
    let bytes = exports::receive_script(
        host,
        SCRIPT.to_owned(),
        MAX_STORE_KEYS * (MAX_STORE_VALUE + 64) + 4,
    )
    .map_err(|_| "Could not read Draft. Wake your paired reader and check its connection.")?;
    decode(&bytes)
}

fn decode(mut input: &[u8]) -> Result<Files, String> {
    let mut files = Files::new();
    while input != b"end\n" {
        let at = input.iter().take(64).position(|&b| b == b'\n').ok_or(BAD)?;
        let (key, size) = std::str::from_utf8(&input[..at])
            .map_err(|_| BAD)?
            .split_once(' ')
            .ok_or(BAD)?;
        let n = size.trim().parse::<usize>().map_err(|_| BAD)?;
        input = &input[at + 1..];
        if !allowed(key)
            || n > MAX_STORE_VALUE
            || input.len() < n
            || files.len() >= MAX_STORE_KEYS
            || files.contains_key(key)
        {
            return Err(BAD.into());
        }
        files.insert(key.to_owned(), input[..n].to_vec());
        input = &input[n..];
    }
    Ok(files)
}

fn render(files: &Files) -> Result<Output, String> {
    let mut shelf = Shelf::restore(files.get(LIST_KEY).map(Vec::as_slice)).map_err(|_| BAD)?;
    let books = Books::restore(files.get(BOOKS_KEY).map(Vec::as_slice)).map_err(|_| BAD)?;
    let keys = files.keys().cloned().collect::<Vec<_>>();
    shelf.reconcile(&keys);
    if shelf.is_empty() {
        return Err("There is no saved writing in Draft yet.".into());
    }
    let mut output = Output::new();
    let mut texts = BTreeMap::new();
    for entry in shelf.newest_first() {
        let count = pieces_of(entry.id, &keys);
        if !shelf.complete(entry.id, count) || count > MAX_STORE_KEYS {
            return Err(BAD.into());
        }
        let mut text = String::new();
        for n in 0..count {
            let piece = files.get(&piece_key(entry.id, n)).ok_or(BAD)?;
            let value = std::str::from_utf8(piece).map_err(|_| BAD)?;
            if !value.ends_with('\n') || value.contains('\0') {
                return Err(BAD.into());
            }
            text.push_str(value);
        }
        if entry.words > 0 && text.trim().is_empty() {
            return Err(BAD.into());
        }
        texts.insert(entry.id, text);
    }
    for (number, book) in books.0.iter().enumerate() {
        let folder = PathBuf::from(format!(
            "{:02} - {}",
            number + 1,
            exports::filename(&book.title, "Book")
        ));
        let mut whole = String::new();
        for (i, &id) in book.chapters.iter().enumerate() {
            let entry = shelf.get(id).ok_or(BAD)?;
            let title = book.chapter_title(i, entry);
            let words = texts.remove(&id).ok_or(BAD)?;
            if i > 0 {
                whole.push('\n');
            }
            whole.push_str(&title);
            whole.push_str("\n\n");
            whole.push_str(&words);
            let name = exports::filename(entry.name.as_deref().unwrap_or("Chapter"), "Chapter");
            output.insert(
                folder.join(format!("{:03} - {name}.txt", i + 1)),
                words.into_bytes(),
            );
        }
        output.insert(folder.join("Manuscript.txt"), whole.into_bytes());
    }
    for (number, (id, words)) in texts.into_iter().enumerate() {
        let title = exports::filename(shelf.get(id).ok_or(BAD)?.shown(), "Draft");
        output.insert(
            PathBuf::from(format!("{:03} - {title}.txt", number + 1)),
            words.into_bytes(),
        );
    }
    // Preserve the exact original bytes, including whitespace and metadata,
    // alongside the human-readable copies for recovery.
    for (key, bytes) in files {
        output.insert(Path::new(".source").join(key), bytes.clone());
    }
    Ok(output)
}

fn matches(folder: &Path, expected: &Output) -> bool {
    let directory = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
    directory(folder)
        && exports::bounded_file(&folder.join(".complete"), 3).is_ok_and(|v| v == b"ok\n")
        && expected.iter().all(|(name, bytes)| {
            let file = folder.join(name);
            file.parent().is_some_and(directory)
                && exports::bounded_file(&file, bytes.len()).is_ok_and(|data| data == *bytes)
        })
        && fs::read_dir(folder.join(".source")).is_ok_and(|entries| {
            entries.count() == expected.keys().filter(|p| p.starts_with(".source")).count()
        })
}

fn sync(
    folder: &Path,
    mut read: impl FnMut() -> Result<Files, String>,
) -> Result<(PathBuf, bool), String> {
    let files = read()?;
    // A save may span several files. Never accept a changing set or a
    // truncated stream. The next run can retry without touching a prior copy.
    if read()? != files {
        return Err(CHANGING.into());
    }
    let output = render(&files)?;
    let mut revision = 0u64;
    if folder.try_exists().map_err(|e| e.to_string())? {
        for entry in fs::read_dir(folder).map_err(|e| e.to_string())? {
            let name = entry.map_err(|e| e.to_string())?.file_name();
            if let Some(n) = name
                .to_str()
                .and_then(|s| s.strip_prefix("Draft "))
                .and_then(|s| s.parse::<u64>().ok())
            {
                revision = revision.max(n);
            }
        }
    }
    let previous = folder.join(format!("Draft {revision:04}"));
    if revision > 0 && matches(&previous, &output) {
        return Ok((previous, false));
    }
    let next = revision
        .checked_add(1)
        .ok_or("Choose a different folder.")?;
    let dest = folder.join(format!("Draft {next:04}"));
    // Exclusive create, including concurrent syncs from the Mac and CLI.
    backup::new_folder(&dest)?;
    publish(&dest, &output).map_err(|e| {
        format!(
            "Incomplete copy in {}. Earlier copies are safe. {e}",
            dest.display()
        )
    })?;
    Ok((dest, true))
}

fn publish(dest: &Path, output: &Output) -> Result<(), String> {
    let mut folders = std::collections::BTreeSet::new();
    for (name, bytes) in output {
        let path = dest.join(name);
        let parent = path.parent().ok_or(BAD)?;
        if parent != dest && folders.insert(parent.to_owned()) {
            backup::new_folder(parent)?;
        }
        backup::write_private(&path, bytes).map_err(|e| e.to_string())?;
        if exports::bounded_file(&path, bytes.len())? != *bytes {
            return Err("Copy verification failed.".into());
        }
    }
    for folder in folders {
        sync_directory(&folder).map_err(|e| e.to_string())?;
    }
    sync_directory(dest).map_err(|e| e.to_string())?;
    backup::write_private(&dest.join(".complete"), b"ok\n").map_err(|e| e.to_string())?;
    sync_directory(dest)
        .and_then(|()| sync_directory(dest.parent().unwrap_or(Path::new("."))))
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_state::writing::Book;
    fn sample() -> Files {
        let mut shelf = Shelf::default();
        for name in ["Daylight", "Night", "Loose"] {
            let id = shelf.add(1);
            shelf.describe(id, name.into(), 1, 2);
            shelf.note_pieces(id, 1);
        }
        shelf.note_pieces(0, 2);
        let books = Books(vec![Book {
            title: "Rain".into(),
            chapters: vec![1, 0],
        }]);
        Files::from([
            (LIST_KEY.to_owned(), shelf.encode().unwrap()),
            (BOOKS_KEY.to_owned(), books.encode().unwrap()),
            ("d0.0".into(), b"Daylight. \n".to_vec()),
            ("d0.1".into(), b"Snow.\n".to_vec()),
            ("d1.0".into(), "夜\n".as_bytes().to_vec()),
            ("d2.0".into(), b"A note.\n".to_vec()),
        ])
    }

    #[test]
    fn sync_is_idempotent_and_keeps_every_reader_and_local_version() {
        let dir = std::env::temp_dir().join(format!(
            "draft-sync-{}-{}",
            std::process::id(),
            backup::now()
        ));
        let mut files = sample();
        let (first, new) = sync(&dir, || Ok(files.clone())).unwrap();
        assert!(new);
        assert_eq!(
            fs::read_to_string(first.join("01 - Rain/Manuscript.txt")).unwrap(),
            "Chapter 1\n\n夜\n\nChapter 2\n\nDaylight. \nSnow.\n"
        );
        assert_eq!(
            fs::read(first.join("001 - Loose.txt")).unwrap(),
            b"A note.\n"
        );
        assert_eq!(local(&first.join(".source")).unwrap(), files);
        assert_eq!(
            sync(&dir, || Ok(files.clone())).unwrap(),
            (first.clone(), false)
        );
        let edited = first.join("01 - Rain/001 - Chapter.txt");
        fs::write(&edited, "Revised locally").unwrap();
        let (second, new) = sync(&dir, || Ok(files.clone())).unwrap();
        assert!(new && first != second);
        assert_eq!(fs::read_to_string(edited).unwrap(), "Revised locally");
        files.insert("d1.0".into(), b"On the Kobo.\n".to_vec());
        let (third, new) = sync(&dir, || Ok(files.clone())).unwrap();
        assert!(new && third != second);
        assert_eq!(
            fs::read_to_string(second.join("01 - Rain/001 - Chapter.txt")).unwrap(),
            "夜\n"
        );
        let mut moving = [files.clone(), sample()].into_iter();
        assert_eq!(
            sync(&dir, || Ok(moving.next().unwrap())).unwrap_err(),
            CHANGING
        );
        files.remove("d0.1");
        assert!(sync(&dir, || Ok(files.clone())).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        assert!(third.join(".complete").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn partial_damaged_and_unsafe_records_are_refused() {
        let mut files = sample();
        files.remove("d0.0");
        assert!(render(&files).is_err());
        for (key, bytes) in [
            ("d1.0", vec![0xff]),
            ("d0.1", b"partial".to_vec()),
            (BOOKS_KEY, b"bad".to_vec()),
            (LIST_KEY, b"bad".to_vec()),
        ] {
            let mut files = sample();
            files.insert(key.into(), bytes);
            assert!(render(&files).is_err());
        }
        for broken in [
            "",
            "../x 1\nxend\n",
            "settings 0\nend\n",
            "d0.0 2\nx",
            "d0.0 1\nxd0.0 1\nyend\n",
            "d0.1 2\ny\n",
        ] {
            assert!(decode(broken.as_bytes()).is_err());
        }
        assert_eq!(decode(b"d1.0 4\nabc\nend\n").unwrap()["d1.0"], b"abc\n");
    }

    #[test]
    fn a_legacy_list_without_books_or_counts_and_orphan_pieces_still_sync() {
        let old=br#"{"schema":"draft.list","version":1,"payload":{"next":"1","drafts":[{"id":"0","title":"Old","words":"1","updated":"1"}]}}"#;
        let files = Files::from([
            (LIST_KEY.into(), old.to_vec()),
            ("d0.0".into(), b"Old\n".to_vec()),
            ("d3.0".into(), b"Rescued\n".to_vec()),
        ]);
        let output = render(&files).unwrap();
        assert_eq!(output[Path::new("001 - Old.txt")], b"Old\n");
        assert_eq!(output[Path::new("002 - Untitled.txt")], b"Rescued\n");
    }

    #[cfg(unix)]
    #[test]
    fn reader_stream_preserves_utf8_and_omits_other_state() {
        let dir = std::env::temp_dir().join(format!("draft-shell-{}", std::process::id()));
        backup::new_folder(&dir).unwrap();
        let files = sample();
        for (key, value) in &files {
            fs::write(dir.join(key), value).unwrap();
        }
        fs::write(dir.join("settings"), "ignored").unwrap();
        let script = SCRIPT.split_once("for key in").unwrap().1;
        let result = std::process::Command::new("sh")
            .args(["-ec", &format!("for key in{script}")])
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(result.status.success());
        assert_eq!(decode(&result.stdout).unwrap(), files);
        fs::remove_dir_all(dir).unwrap();
    }
}
