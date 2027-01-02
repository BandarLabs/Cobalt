//! Chord sheets and setlists for Music Stand.
//!
//! A score is turned into pictures on this computer, because the reader
//! cannot draw a PDF. A chord sheet is words, which the reader sets itself at
//! the size and in the key its owner wants, so the file goes over as it is.
//! The app says in its manifest which files those are and how large they may
//! be, and they travel the way every such app's files do, through
//! `app_inbox`.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use kobo_catalog::App;

use super::Target;
use crate::app_inbox::{self, Landed, Sending};
use crate::clip_delivery::{Missed, Reader};
use crate::{declared, prepare};

/// The types that are other things as often as they are chord sheets. One is
/// sent when it is named, and never picked out of a folder.
const ONLY_BY_NAME: [&str; 2] = ["txt", "pro"];

fn app() -> Result<&'static App, String> {
    declared::by_id("musicstand")
        .ok_or_else(|| "this command was built without Music Stand's list of files".to_owned())
}

/// Whether Music Stand takes `path` as a chord sheet or a setlist.
pub(crate) fn is_song(path: &Path) -> bool {
    declared::by_id("musicstand")
        .is_some_and(|app| app.receiving(&prepare::extension(path)).is_some())
}

/// The chord sheets and setlists directly in a folder, in name order.
pub(super) fn in_folder(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let error = |error| format!("read {}: {error}", folder.display());
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).map_err(error)? {
        let path = entry.map_err(error)?.path();
        let plain = ONLY_BY_NAME.contains(&prepare::extension(&path).as_str());
        if is_song(&path) && !plain && path.is_file() {
            found.push(path);
        }
    }
    found.sort();
    Ok(found)
}

/// Reads every file and checks it against what the app takes, so that one
/// that cannot go is said before anything has gone.
pub(super) fn read(files: &[PathBuf]) -> Result<Vec<Sending>, String> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let app = app()?;
    files
        .iter()
        .map(|file| declared::as_it_is(app, file))
        .collect()
}

pub(super) fn send(target: &Target, songs: &[Sending]) -> Result<(), String> {
    let app = app()?;
    let reader = match target {
        Target::Device(host) => Reader::Device(host.clone()),
        Target::Sim => Reader::Simulator,
    };
    let landed = app_inbox::look(&reader, app)
        .and_then(|shelf| app_inbox::send(&reader, app, shelf, songs, false))
        .map_err(|missed| match missed {
            Missed::Refused(why) => why,
            Missed::Away(why) => crate::unreachable_device(why),
        })?;
    print!("{}", waiting(&landed));
    Ok(())
}

/// What is waiting in the app after a push, named the way the push names the
/// scores.
fn waiting(landed: &Landed) -> String {
    let count = landed.new.len() + landed.already.len();
    let (files, them) = if count == 1 {
        ("file", "it")
    } else {
        ("files", "them")
    };
    let mut text = format!("Now waiting for Music Stand: {count} {files}.\n");
    for sent in &landed.new {
        let _ = writeln!(text, "  {}", app_inbox::shown(sent));
    }
    for sent in &landed.already {
        let _ = writeln!(
            text,
            "  {} (waiting since an earlier send)",
            app_inbox::shown(sent)
        );
    }
    let _ = writeln!(
        text,
        "Music Stand adds {them} to its library the next time you come back to it."
    );
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("kobo-songs-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a scratch folder");
        folder
    }

    #[test]
    fn every_kind_of_chord_sheet_is_a_song_and_a_score_or_a_note_is_not() {
        for name in [
            "a.cho",
            "a.CRD",
            "a.chopro",
            "a.chordpro",
            "a.pro",
            "a.txt",
            "gig.setlist",
        ] {
            assert!(is_song(Path::new(name)), "{name}");
        }
        for name in ["a.pdf", "a.png", "README.md", "generate.py", "a"] {
            assert!(!is_song(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn a_folder_gives_its_chord_sheets_and_leaves_plain_text_where_it_is() {
        let folder = scratch("folder");
        for name in ["b.cho", "a.crd", "gig.setlist", "notes.txt", "site.pro"] {
            fs::write(folder.join(name), b"[G]Words").expect("a file");
        }
        assert_eq!(
            in_folder(&folder).expect("the folder"),
            [
                folder.join("a.crd"),
                folder.join("b.cho"),
                folder.join("gig.setlist")
            ]
        );
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_file_that_cannot_go_stops_the_push_before_anything_goes() {
        let folder = scratch("refused");
        let good = folder.join("good.cho");
        fs::write(&good, b"[G]Words").expect("a song");
        let empty = folder.join("empty.txt");
        fs::write(&empty, b"").expect("an empty file");
        let error = read(&[good.clone(), empty]).expect_err("an empty file");
        assert!(error.contains("is empty"), "{error}");
        let large = folder.join("large.setlist");
        fs::write(&large, vec![b'a'; 65 * 1024]).expect("a large file");
        let error = read(&[large]).expect_err("a large file");
        assert!(
            error.contains("Music Stand takes setlists up to 64 KB"),
            "{error}"
        );
        let sending = read(&[good]).expect("one song");
        assert_eq!(sending[0].sent.title, "good");
        assert_eq!(sending[0].sent.kind, "cho");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_push_ends_by_naming_what_waits_for_the_app() {
        let song = |title: &str| Sending::new(title, "cho", b"[G]a".to_vec(), Vec::new()).sent;
        assert_eq!(
            waiting(&Landed {
                new: vec![song("One")],
                already: Vec::new(),
            }),
            "Now waiting for Music Stand: 1 file.\n  One.cho\nMusic Stand adds it to its library the next time you come back to it.\n"
        );
        let text = waiting(&Landed {
            new: vec![song("One")],
            already: vec![song("Two")],
        });
        assert!(
            text.contains("2 files") && text.contains("Two.cho (waiting"),
            "{text}"
        );
    }
}
