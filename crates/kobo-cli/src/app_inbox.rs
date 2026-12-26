//! Putting files on the shelf of any app that says in its manifest which
//! files it takes.
//!
//! The older companions each learned to send on their own: Panels has a list
//! of comics, Frame asks the reader for its screen, Vault compares notes. An
//! app that only wants a file, a set of chess games or a walking route, needs
//! none of that, and writing the same transfer again for each would be the
//! same mistakes again for each. So there is one here for all of them.
//!
//! What it writes is what `kobo_inbox` describes: each file under a name made
//! from its content, and one list carrying the titles. The files go first and
//! the list last, so an app that opens half way through a send finds only
//! files that are whole. The app deletes a file once its own copy is safe,
//! which is how this side knows that a file on the list has been taken.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use kobo_catalog::App;
use kobo_inbox::{self as inbox, Sent};

use super::books::{needed, patience_for, size_words};
use super::clip_delivery::{Missed, Reader};
use super::console;

/// The size past which a copy takes long enough to say that it has begun.
const WORTH_A_LINE: u64 = 1024 * 1024;

/// One file read, checked and named, ready to go.
#[derive(Clone, Debug)]
pub(crate) struct Sending {
    pub sent: Sent,
    pub bytes: Arc<Vec<u8>>,
    /// The kinds this one takes the place of, for an app that keeps a single
    /// file of them. Empty for an app that keeps every file.
    pub instead_of: Vec<String>,
}

impl Sending {
    /// `bytes` as a file of `kind` under `title`.
    pub(crate) fn new(title: &str, kind: &str, bytes: Vec<u8>, instead_of: Vec<String>) -> Self {
        let sha256 = kobo_net::sha256::hex_digest(&bytes);
        Self {
            sent: Sent {
                file: inbox::file_name(&sha256, kind),
                title: title_for_the_list(title),
                kind: kind.to_owned(),
                bytes: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
                sha256,
            },
            bytes: Arc::new(bytes),
            instead_of,
        }
    }
}

/// A title the list accepts: no control characters, never blank, and cut to
/// what the app reads rather than refused for being long.
fn title_for_the_list(title: &str) -> String {
    let mut title: String = title
        .chars()
        .filter(|character| !character.is_control())
        .collect::<String>()
        .trim()
        .to_owned();
    while title.len() > 256 {
        title.pop();
    }
    if title.trim().is_empty() {
        "Untitled".clone_into(&mut title);
    }
    title
}

/// What is on the app's shelf from earlier sends.
#[derive(Clone, Debug, Default)]
pub(crate) struct Shelf {
    /// The sent files that are really there.
    files: Vec<String>,
    /// The list as it was read, or why it could not be.
    list: Option<Result<Vec<Sent>, String>>,
}

/// What a send did.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Landed {
    pub new: Vec<Sent>,
    /// Those that were already waiting in the app, byte for byte.
    pub already: Vec<Sent>,
}

/// What a send will leave waiting, and what it has to do to get there.
#[derive(Debug, Default, Eq, PartialEq)]
struct Merged {
    list: Vec<Sent>,
    /// The new files that have to be copied, by their place in the send.
    copies: Vec<usize>,
    /// The files that are no longer on the list.
    dropped: Vec<String>,
}

/// Joins what is being sent to what already waits.
///
/// A file the app has taken is gone from the shelf, so it leaves the list. A
/// file waiting with these exact bytes is not copied again. One of the same
/// title and kind with other bytes is an older copy, and the new one takes
/// its place, as one of a kind the app keeps singly always does.
fn merge(waiting: Vec<Sent>, present: &[String], sending: &[Sending]) -> Merged {
    let is_there = |file: &str| present.iter().any(|name| name == file);
    let mut merged = Merged::default();
    for old in waiting {
        if !is_there(&old.file) {
            continue;
        }
        let taken_over = sending.iter().any(|new| {
            new.sent.file == old.file
                || new.instead_of.contains(&old.kind)
                || (new.sent.kind == old.kind && new.sent.title == old.title)
        });
        if !taken_over {
            merged.list.push(old);
        } else if !sending.iter().any(|new| new.sent.file == old.file) {
            merged.dropped.push(old.file);
        }
    }
    for (index, new) in sending.iter().enumerate() {
        if merged.list.iter().any(|kept| kept.file == new.sent.file) {
            continue;
        }
        merged.list.push(new.sent.clone());
        if !is_there(&new.sent.file) {
            merged.copies.push(index);
        }
    }
    merged
}

/// Works out what a send will do, or why it cannot.
///
/// A list this command cannot read is not thrown away unasked, because it
/// may name files a newer kobo sent. `--replace` is the owner saying to
/// start again.
fn plan(app: &App, shelf: Shelf, sending: &[Sending], replace: bool) -> Result<Merged, String> {
    let waiting = match shelf.list {
        None => Vec::new(),
        Some(Ok(waiting)) => waiting,
        Some(Err(_)) if replace => {
            let mut merged = merge(Vec::new(), &shelf.files, sending);
            merged.dropped = shelf
                .files
                .into_iter()
                .filter(|file| !merged.list.iter().any(|kept| kept.file == *file))
                .collect();
            return Ok(merged);
        }
        Some(Err(_)) => {
            return Err(format!(
                "The list of files already sent to {title} cannot be read, so nothing was \
                 changed. Update this command with kobo update, or add --replace to put \
                 these files in place of the ones waiting there.",
                title = app.title
            ))
        }
    };
    let merged = merge(waiting, &shelf.files, sending);
    if merged.list.len() > inbox::MAX_WAITING {
        return Err(format!(
            "{title} can have {} files waiting to be opened, and this would make {}. Open \
             {title} on your Kobo to take in the ones already there, then send these again.",
            inbox::MAX_WAITING,
            merged.list.len(),
            title = app.title
        ));
    }
    Ok(merged)
}

/// Whether `app` is on the reader, and what waits on its shelf.
pub(crate) fn look(reader: &Reader, app: &App) -> Result<Shelf, Missed> {
    match reader {
        Reader::Simulator => {
            look_in_folder(&kobo_sim::simulated_data_root(&app.id)).map_err(|error| {
                Missed::Refused(format!("read {} in the simulator: {error}", app.title))
            })
        }
        Reader::Device(host) => {
            let output = remote(
                host,
                &looking_script(&app.id),
                super::REMOTE_COMMAND_TIMEOUT,
            )?;
            seen_on_reader(&output, app, host).map_err(Missed::Refused)
        }
    }
}

fn look_in_folder(root: &Path) -> std::io::Result<Shelf> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Shelf::default()),
        Err(error) => return Err(error),
    };
    let files = entries
        .flatten()
        .filter(|entry| entry.path().is_file())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with("sent-"))
        .collect();
    let list = match fs::read(root.join(inbox::MANIFEST)) {
        Ok(bytes) => Some(inbox::decode(&bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    Ok(Shelf { files, list })
}

/// Asks the reader whether the app is there, and for what it has waiting.
///
/// An app that came with Cobalt runs from Cobalt's own folder until the
/// owner removes it, which leaves a mark. One from the store has a folder of
/// its own. Files for an app that is on neither shelf would sit in a folder
/// nothing reads, so that is said and nothing is written.
fn looking_script(id: &str) -> String {
    format!(
        "set -eu\n\
         home='{home}'\n\
         if [ ! -f \"$home/apps/{id}/bin/kobo-{id}\" ]; then\n\
         if [ ! -f \"$home/bin/kobo-{id}\" ] || [ -e \"$home/apps/{id}.uninstalled\" ]; then\n\
         echo absent\n\
         exit 0\n\
         fi\n\
         fi\n\
         dir=\"$home/data/{id}\"\n\
         mkdir -p \"$dir\"\n\
         for file in \"$dir\"/sent-*; do\n\
         if [ -f \"$file\" ]; then echo \"file ${{file##*/}}\"; fi\n\
         done\n\
         if [ -f \"$dir/{list}\" ]; then\n\
         printf 'list '\n\
         base64 < \"$dir/{list}\" | tr -d '\\n'\n\
         echo\n\
         fi\n\
         echo looked\n",
        home = super::connect::INSTALL_DIRECTORY,
        list = inbox::MANIFEST,
    )
}

fn seen_on_reader(output: &str, app: &App, host: &str) -> Result<Shelf, String> {
    if output.lines().any(|line| line.trim() == "absent") {
        return Err(console::unsupported(format!(
            "{title} is not installed on the reader at {host}. Install it from the Store on \
             your Kobo, or with: kobo apps install {id}",
            title = app.title,
            id = app.id
        )));
    }
    // The last line is written only once everything before it has been, so an
    // answer cut short is never taken for an empty shelf.
    if !output.lines().any(|line| line.trim() == "looked") {
        return Err(format!(
            "The reader at {host} did not say what {} has waiting. Send it again.",
            app.title
        ));
    }
    let list = output
        .lines()
        .find_map(|line| line.strip_prefix("list "))
        .map(|encoded| {
            super::frame::base64_decode(encoded.trim()).and_then(|bytes| inbox::decode(&bytes))
        });
    Ok(Shelf {
        files: output
            .lines()
            .filter_map(|line| line.strip_prefix("file "))
            .map(|name| name.trim().to_owned())
            .collect(),
        list,
    })
}

/// Copies `sending` to the app's shelf and adds it to the list.
pub(crate) fn send(
    reader: &Reader,
    app: &App,
    shelf: Shelf,
    sending: &[Sending],
    replace: bool,
) -> Result<Landed, Missed> {
    let merged = plan(app, shelf, sending, replace).map_err(Missed::Refused)?;
    for index in &merged.copies {
        let item = &sending[*index];
        if item.sent.bytes >= WORTH_A_LINE {
            console::Console::progress(&format!(
                "sending {} ({})",
                shown(&item.sent),
                size_words(item.sent.bytes)
            ));
        }
        match reader {
            Reader::Simulator => copy_to_folder(&kobo_sim::simulated_data_root(&app.id), item)
                .map_err(Missed::Refused)?,
            Reader::Device(host) => copy_to_reader(host, &app.id, item)?,
        }
    }
    let list = inbox::encode(&merged.list);
    match reader {
        Reader::Simulator => {
            let root = kobo_sim::simulated_data_root(&app.id);
            list_in_folder(&root, &list, &merged.dropped).map_err(Missed::Refused)?;
        }
        Reader::Device(host) => {
            let output = remote(
                host,
                &listing_script(&app.id, &list, &merged.dropped),
                super::REMOTE_COMMAND_TIMEOUT,
            )?;
            confirmed(&output, host, "the list of sent files").map_err(Missed::Refused)?;
        }
    }
    let (new, already): (Vec<_>, Vec<_>) = sending
        .iter()
        .enumerate()
        .partition(|(index, _)| merged.copies.contains(index));
    let named = |items: Vec<(usize, &Sending)>| {
        items
            .into_iter()
            .map(|(_, item)| item.sent.clone())
            .collect()
    };
    Ok(Landed {
        new: named(new),
        already: named(already),
    })
}

/// The name an owner knows a sent file by.
pub(crate) fn shown(sent: &Sent) -> String {
    format!("{}.{}", sent.title, sent.kind)
}

/// Writes one file whole: under a hidden name first, then moved into place.
fn whole(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let folder = path.parent().ok_or("the file has no folder")?;
    fs::create_dir_all(folder).map_err(|error| format!("create {}: {error}", folder.display()))?;
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let partial: PathBuf = folder.join(format!(".{name}.writing"));
    fs::write(&partial, bytes)
        .and_then(|()| fs::rename(&partial, path))
        .map_err(|error| {
            let _ = fs::remove_file(&partial);
            format!("write {}: {error}", path.display())
        })
}

fn copy_to_folder(root: &Path, item: &Sending) -> Result<(), String> {
    whole(&root.join(&item.sent.file), &item.bytes)
}

fn list_in_folder(root: &Path, list: &[u8], dropped: &[String]) -> Result<(), String> {
    whole(&root.join(inbox::MANIFEST), list)?;
    for file in dropped {
        let _ = fs::remove_file(root.join(file));
    }
    Ok(())
}

/// Runs a short script on the reader and returns what it printed.
fn remote(host: &str, script: &str, patience: std::time::Duration) -> Result<String, Missed> {
    let output =
        super::run_remote_shell(&format!("root@{host}"), script, patience).map_err(Missed::Away)?;
    answered(host, &output)
}

/// What a reader's script printed, when the script ran to its end.
fn answered(host: &str, output: &super::RemoteShellOutput) -> Result<String, Missed> {
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let error = super::remote_shell_error(
        format!("the reader at {host} did not take the files"),
        &output.stdout,
        &output.stderr,
    );
    // ssh keeps 255 for its own failures: nothing on the reader ran.
    Err(if output.status.code() == Some(255) {
        Missed::Away(error)
    } else {
        Missed::Refused(error)
    })
}

/// Checks that a script said `kept`, which each prints as its last word.
fn confirmed(output: &str, host: &str, what: &str) -> Result<(), String> {
    if output.lines().any(|line| line.trim() == "kept") {
        return Ok(());
    }
    Err(format!(
        "The reader at {host} did not say that it kept {what}. Send it again."
    ))
}

fn copy_to_reader(host: &str, id: &str, item: &Sending) -> Result<(), Missed> {
    let head = copying_script(id, &item.sent);
    let bytes = Arc::clone(&item.bytes);
    let output = super::run_remote_shell_fed(
        &format!("root@{host}"),
        move |shell| {
            shell.write_all(head.as_bytes())?;
            super::append_in_slices(shell, &bytes)?;
            shell.write_all(b"finish\n")
        },
        patience_for(item.sent.bytes),
    )
    .map_err(Missed::Away)?;
    let said = answered(host, &output)?;
    let name = shown(&item.sent);
    if let Some(free) = said.lines().find_map(|line| line.strip_prefix("full=")) {
        let free = free.trim().parse::<u64>().unwrap_or(0).saturating_mul(1024);
        return Err(Missed::Refused(format!(
            "The card on the reader at {host} has {} free. {name} is {}, and a send leaves \
             {} for the Kobo's own library, so it was not sent. Make room on the card and \
             send it again.",
            size_words(free),
            size_words(item.sent.bytes),
            size_words(kobo_protocol::SHELF_RESERVE)
        )));
    }
    if said.lines().any(|line| line.trim() == "damaged") {
        return Err(Missed::Refused(format!(
            "The copy of {name} that reached the reader at {host} was not the file that was \
             sent, so it was removed. Send it again."
        )));
    }
    confirmed(&said, host, &name).map_err(Missed::Refused)
}

/// The part of a copy's script that comes before the file itself.
///
/// The card is asked for room before anything is written, the size and the
/// digest are checked before the file is given its name, and all of that is
/// a function defined ahead of the file, so a connection that drops near the
/// end runs either the whole of the ending or none of it.
fn copying_script(id: &str, sent: &Sent) -> String {
    format!(
        "set -eu\n\
         dir='{home}/data/{id}'\n\
         {room}\
         partial=\"$dir/.{file}.$$.writing\"\n\
         trap 'rm -f \"$partial\"' EXIT\n\
         trap 'exit 1' HUP INT TERM\n\
         finish() {{\n\
         count=$(wc -c < \"$partial\")\n\
         set -- $(sha256sum \"$partial\")\n\
         if [ $count -ne {bytes} ] || [ \"$1\" != '{digest}' ]; then echo damaged; exit 0; fi\n\
         chmod 600 \"$partial\"\n\
         mv -f \"$partial\" \"$dir/{file}\"\n\
         sync\n\
         echo kept\n\
         }}\n\
         : > \"$partial\"\n",
        home = super::connect::INSTALL_DIRECTORY,
        room = super::room_script(needed(sent.bytes).div_ceil(1024)),
        file = sent.file,
        bytes = sent.bytes,
        digest = sent.sha256,
    )
}

/// Writes the list, and only then removes the files it no longer names.
fn listing_script(id: &str, list: &[u8], dropped: &[String]) -> String {
    use std::fmt::Write as _;
    let mut encoded = super::base64_encode(list);
    if !encoded.ends_with('\n') {
        encoded.push('\n');
    }
    let mut script = format!(
        "set -eu\n\
         dir='{home}/data/{id}'\n\
         partial=\"$dir/.{name}.$$.writing\"\n\
         trap 'rm -f \"$partial\"' EXIT\n\
         base64 -d > \"$partial\" <<'KOBO_LIST'\n\
         {encoded}KOBO_LIST\n\
         chmod 600 \"$partial\"\n\
         mv -f \"$partial\" \"$dir/{name}\"\n",
        home = super::connect::INSTALL_DIRECTORY,
        name = inbox::MANIFEST,
    );
    for file in dropped.iter().filter(|file| is_a_sent_name(file)) {
        let _ = writeln!(script, "rm -f \"$dir/{file}\"");
    }
    script.push_str("sync\necho kept\n");
    script
}

/// Whether a name the reader gave is one this command could have written.
/// It goes into a script that removes files, so nothing else is let in.
fn is_a_sent_name(name: &str) -> bool {
    name.strip_prefix("sent-").is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'.')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chess() -> App {
        App::parse(
            r#"{"id": "chessbooks", "display_name": "Chess Books", "short_label": "Chess",
                "summary": "Plays through games.", "version": "1.0.0", "glyph": "book",
                "capabilities": [], "companion": {"receives": [{"types": ["pgn"],
                "one": "game file", "many": "game files", "max_kb": 4096, "keep": "many"}]}}"#,
        )
        .expect("a manifest")
    }

    fn game(title: &str, moves: &str) -> Sending {
        Sending::new(title, "pgn", moves.as_bytes().to_vec(), Vec::new())
    }

    fn scratch(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("kobo-app-inbox-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a scratch folder");
        folder
    }

    #[test]
    fn a_second_send_is_added_to_the_first_and_only_the_new_file_is_copied() {
        let first = game("Hastings", "1. e4 e5");
        let second = game("Vienna", "1. d4 d5");
        let merged = merge(
            vec![first.sent.clone()],
            &[first.sent.file.clone()],
            &[first.clone(), second.clone()],
        );
        assert_eq!(merged.list, [first.sent, second.sent]);
        assert_eq!(merged.copies, [1]);
        assert!(merged.dropped.is_empty());
    }

    #[test]
    fn a_file_the_app_has_taken_leaves_the_list() {
        let taken = game("Hastings", "1. e4 e5");
        let next = game("Vienna", "1. d4 d5");
        let merged = merge(vec![taken.sent.clone()], &[], &[next.clone()]);
        assert_eq!(merged.list, [next.sent]);
        // The same file sent once more after that is a new send, because the
        // owner may have deleted it in the app and want it back.
        let again = merge(vec![taken.sent.clone()], &[], &[taken.clone()]);
        assert_eq!(again.copies, [0]);
    }

    #[test]
    fn a_newer_copy_of_a_waiting_file_takes_its_place() {
        let old = game("Hastings", "1. e4 e5");
        let new = game("Hastings", "1. e4 e5 2. Nf3");
        let merged = merge(
            vec![old.sent.clone()],
            &[old.sent.file.clone()],
            &[new.clone()],
        );
        assert_eq!(merged.list, [new.sent]);
        assert_eq!(merged.dropped, [old.sent.file]);
    }

    #[test]
    fn an_app_that_keeps_one_has_only_the_last_one_waiting() {
        let old = game("First", "a");
        let mut new = Sending::new("Second", "zip", b"b".to_vec(), Vec::new());
        new.instead_of = vec!["pgn".to_owned(), "zip".to_owned()];
        let other = Sending::new("Notes", "txt", b"notes".to_vec(), Vec::new());
        let merged = merge(
            vec![old.sent.clone(), other.sent.clone()],
            &[old.sent.file.clone(), other.sent.file.clone()],
            &[new.clone()],
        );
        assert_eq!(merged.list, [other.sent, new.sent]);
        assert_eq!(merged.dropped, [old.sent.file]);
    }

    #[test]
    fn a_full_shelf_is_refused_with_the_step_that_empties_it() {
        let sent: Vec<Sending> = (0..inbox::MAX_WAITING)
            .map(|number| game(&format!("Game {number}"), &number.to_string()))
            .collect();
        let shelf = Shelf {
            files: sent.iter().map(|item| item.sent.file.clone()).collect(),
            list: Some(Ok(sent.iter().map(|item| item.sent.clone()).collect())),
        };
        let error = plan(&chess(), shelf, &[game("One more", "x")], false).unwrap_err();
        assert!(error.contains("64 files waiting"), "{error}");
        assert!(error.contains("Open Chess Books on your Kobo"), "{error}");
    }

    #[test]
    fn a_list_that_cannot_be_read_is_replaced_only_when_asked() {
        let shelf = Shelf {
            files: vec!["sent-0123456789abcdef.pgn".to_owned()],
            list: Some(Err("newer".to_owned())),
        };
        let new = game("Vienna", "1. d4 d5");
        let error = plan(&chess(), shelf.clone(), &[new.clone()], false).unwrap_err();
        assert!(error.contains("--replace"), "{error}");
        let merged = plan(&chess(), shelf, &[new.clone()], true).expect("started again");
        assert_eq!(merged.list, [new.sent]);
        assert_eq!(merged.dropped, ["sent-0123456789abcdef.pgn"]);
    }

    #[test]
    fn the_app_reads_back_exactly_what_was_put_in_its_folder() {
        let root = scratch("folder");
        let item = game("Hastings 1895", "1. e4 e5");
        let merged = merge(Vec::new(), &[], &[item.clone()]);
        copy_to_folder(&root, &item).expect("copied");
        list_in_folder(&root, &inbox::encode(&merged.list), &merged.dropped).expect("listed");
        let shelf = look_in_folder(&root).expect("read");
        assert_eq!(shelf.files, [item.sent.file.clone()]);
        assert_eq!(shelf.list, Some(Ok(vec![item.sent.clone()])));
        assert_eq!(
            fs::read(root.join(&item.sent.file)).expect("the file"),
            b"1. e4 e5"
        );
        let names: Vec<String> = fs::read_dir(&root)
            .expect("folder")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().all(|name| !name.starts_with('.')), "{names:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_app_that_is_not_on_the_reader_is_named_with_the_way_to_install_it() {
        let error = seen_on_reader("absent\n", &chess(), "192.0.2.4").unwrap_err();
        assert!(error.contains("Chess Books is not installed"), "{error}");
        assert!(error.contains("kobo apps install chessbooks"), "{error}");
    }

    #[test]
    fn an_answer_cut_short_is_not_taken_for_an_empty_shelf() {
        assert!(seen_on_reader("file sent-1.pgn\n", &chess(), "192.0.2.4").is_err());
        let shelf = seen_on_reader("looked\n", &chess(), "192.0.2.4").expect("an empty shelf");
        assert!(shelf.files.is_empty() && shelf.list.is_none());
    }

    #[test]
    fn a_title_is_cut_to_what_the_app_reads_and_is_never_blank() {
        assert_eq!(title_for_the_list(" A\ngame "), "Agame");
        assert_eq!(title_for_the_list("\t"), "Untitled");
        let long = title_for_the_list(&"\u{e9}".repeat(400));
        assert!(long.len() <= 256);
        let item = Sending::new(&"x".repeat(900), "pgn", b"1".to_vec(), Vec::new());
        assert!(inbox::decode(&inbox::encode(&[item.sent])).is_ok());
    }

    #[test]
    fn only_a_name_a_send_could_have_made_is_ever_removed_on_the_reader() {
        let script = listing_script(
            "chessbooks",
            b"list",
            &[
                "sent-0123456789abcdef.pgn".to_owned(),
                "sent-$(reboot).pgn".to_owned(),
                "../state".to_owned(),
            ],
        );
        assert!(script.contains("rm -f \"$dir/sent-0123456789abcdef.pgn\""));
        assert!(!script.contains("reboot"));
        assert!(!script.contains("../state"));
    }

    /// Runs a reader's script in this computer's shell, with the reader's
    /// folder replaced by one made for the test.
    #[cfg(unix)]
    fn run_here(root: &Path, script: &str) -> String {
        use std::io::Write as _;
        use std::process::{Command, Stdio};
        let script = script.replace(
            crate::connect::INSTALL_DIRECTORY,
            &root.display().to_string(),
        );
        let mut child = Command::new("sh")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("a shell");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(script.as_bytes())
            .expect("the script");
        let output = child.wait_with_output().expect("finished");
        assert!(output.status.success());
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    #[cfg(unix)]
    #[test]
    fn the_readers_scripts_find_the_app_and_keep_the_list_they_are_given() {
        let root = scratch("scripts");
        assert_eq!(
            run_here(&root, &looking_script("chessbooks")).trim(),
            "absent"
        );
        let bin = root.join("apps/chessbooks/bin");
        fs::create_dir_all(&bin).expect("app folder");
        fs::write(bin.join("kobo-chessbooks"), b"app").expect("app");
        assert_eq!(
            run_here(&root, &looking_script("chessbooks")).trim(),
            "looked"
        );
        let item = game("Hastings", "1. e4 e5");
        let shelf = root.join("data/chessbooks");
        fs::write(shelf.join(&item.sent.file), item.bytes.as_slice()).expect("a sent file");
        let list = inbox::encode(std::slice::from_ref(&item.sent));
        let old = "sent-0123456789abcdef.pgn".to_owned();
        fs::write(shelf.join(&old), b"old").expect("an older file");
        let said = run_here(&root, &listing_script("chessbooks", &list, &[old.clone()]));
        assert!(confirmed(&said, "here", "it").is_ok(), "{said}");
        let seen = seen_on_reader(
            &run_here(&root, &looking_script("chessbooks")),
            &chess(),
            "here",
        )
        .expect("read back");
        assert_eq!(seen.files, [item.sent.file.clone()]);
        assert_eq!(seen.list, Some(Ok(vec![item.sent])));
        assert!(!shelf.join(old).exists());
        let _ = fs::remove_dir_all(&root);
    }
}
