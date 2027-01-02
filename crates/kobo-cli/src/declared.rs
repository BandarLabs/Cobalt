//! `kobo send FILE... --to APP` for the apps that say in their own manifest
//! which files they take.
//!
//! Ten companions are written into this command by name, each with a way of
//! sending that is its own; `detect` knows those. Every other app says what
//! it takes in the `companion` block of its manifest, and this is the one way
//! of sending for all of them: check the file against the block, make it
//! ready where it has to be made, find the reader, and hand it to
//! `app_inbox`. A new app needs a block and nothing here.
//!
//! These apps are only ever sent to by name. A file that no older companion
//! opens is answered with the line that would send it, and where several apps
//! take the type, with all of them. Choosing one would put an owner's walking
//! route in their stitching.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use kobo_catalog::{App, Receives};

use super::app_inbox::{self, Landed, Sending};
use super::app_sends;
use super::books::size_words;
use super::clip_delivery::{self as delivery, Missed, Reader};
use super::console;
use super::detect::Companion;
use super::prepare::{self, Choices, Ready, Step, Workshop};
use super::receipts;
use super::targets;

/// The verb the queue keeps these sends under.
pub(crate) const VERB: &str = "send";

/// Every app this command was built with, read once.
///
/// A manifest that cannot be read stops the build's own tests, so here it
/// only means that no such app can be sent to.
fn all() -> &'static [App] {
    static APPS: OnceLock<Vec<App>> = OnceLock::new();
    APPS.get_or_init(|| kobo_catalog::bundled().unwrap_or_default())
}

/// The apps sent to through their manifests, by title.
///
/// One of the ten older companions is never among them, whatever its
/// manifest says: their sends know things about their apps this one does not.
pub(crate) fn apps() -> impl Iterator<Item = &'static App> {
    all()
        .iter()
        .filter(|app| !app.receives.is_empty() && Companion::named(&app.id).is_none())
}

/// Any app that says in its manifest what it takes, by its id. Music Stand is
/// an older companion with a block of its own for its chord sheets, and its
/// command reads the block from here.
pub(crate) fn by_id(id: &str) -> Option<&'static App> {
    all()
        .iter()
        .find(|app| app.id == id && !app.receives.is_empty())
}

fn squeeze(word: &str) -> String {
    word.chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The app a typed name means, written as its id or as the reader shows it.
fn named_in<'a>(apps: impl Iterator<Item = &'a App>, word: &str) -> Option<&'a App> {
    let wanted = squeeze(word);
    let mut by_title = None;
    for app in apps {
        if app.id == word || squeeze(&app.id) == wanted {
            return Some(app);
        }
        if by_title.is_none() && squeeze(&app.title) == wanted {
            by_title = Some(app);
        }
    }
    by_title
}

/// The app `word` names, when it is one that is sent to from here.
pub(crate) fn named(word: &str) -> Option<&'static App> {
    if Companion::named(word).is_some() {
        return None;
    }
    named_in(apps(), word)
}

/// Why `word` cannot be sent to: an app that takes no files, or no app.
fn not_an_app_to_send_to(word: &str) -> String {
    if let Some(app) = named_in(all().iter(), word) {
        return console::unsupported(format!("{} takes no files from this computer.", app.title));
    }
    let mut names: Vec<&str> = Companion::ALL
        .iter()
        .map(|companion| companion.name())
        .chain(apps().map(|app| app.id.as_str()))
        .collect();
    names.sort_unstable();
    console::usage(format!(
        "kobo send FILE --to APP\nNo app called {word} takes files from send. These do: {}.",
        names.join(", ")
    ))
}

/// A file name as it can be typed after `kobo send`.
fn typed(file: &str) -> String {
    let plain = !file.is_empty()
        && file.chars().all(|character| {
            character.is_alphanumeric() || matches!(character, '.' | '-' | '_' | '/' | '~')
        });
    if plain {
        file.to_owned()
    } else if cfg!(windows) {
        format!("\"{file}\"")
    } else {
        format!("'{}'", file.replace('\'', "'\\''"))
    }
}

/// The lines that would send `file`, for a type only these apps take.
///
/// Suggested and never done. `None` when no app takes it, which leaves the
/// older answer as it was. An older companion is among them when it has a
/// block: a `.pro` file is a chord sheet for some and something else for
/// others, so `detect` does not send it, and this says how to.
pub(crate) fn suggestion(file: &str) -> Option<String> {
    suggest(all().iter().filter(|app| !app.receives.is_empty()), file)
}

fn suggest<'a>(apps: impl Iterator<Item = &'a App>, file: &str) -> Option<String> {
    let extension = prepare::extension(Path::new(file));
    if extension.is_empty() {
        return None;
    }
    let takers: Vec<&App> = apps
        .filter(|app| {
            app.receiving(&extension).is_some()
                || prepare::makers(&extension).any(|maker| maker == app.id)
        })
        .collect();
    let line = |app: &App| format!("  kobo send {} --to {}", typed(file), app.id);
    match takers.as_slice() {
        [] => None,
        [only] => Some(console::unsupported(format!(
            "{} takes .{extension} files. Send it with:\n{}",
            only.title,
            line(only)
        ))),
        several => Some(console::unsupported(format!(
            "More than one app takes .{extension} files. Send it to the one you mean:\n{}",
            several
                .iter()
                .map(|app| format!("{}   {}", line(app), app.title))
                .collect::<Vec<_>>()
                .join("\n")
        ))),
    }
}

/// What an app takes, as its refusals and the help say it: "game files (.pgn)
/// up to 4 MB".
fn takes(app: &App) -> String {
    let mut kinds: Vec<String> = app
        .receives
        .iter()
        .map(|receives| {
            let types: Vec<String> = receives
                .types
                .iter()
                .map(|kind| format!(".{kind}"))
                .collect();
            format!(
                "{} ({}) up to {}",
                receives.many,
                types.join(", "),
                size_words(receives.max_kb.saturating_mul(1024))
            )
        })
        .collect();
    kinds.extend(
        prepare::MADE_HERE
            .iter()
            .filter(|(id, _, _)| *id == app.id)
            .map(|(_, words, _)| format!("{words}, made ready on this computer")),
    );
    kinds.join("; ")
}

/// The part of `kobo send --help` that lists these apps, from their manifests.
pub(crate) fn help() -> String {
    help_for(apps())
}

fn help_for<'a>(apps: impl Iterator<Item = &'a App>) -> String {
    let mut lines = String::new();
    for app in apps {
        let _ = write!(
            lines,
            "\n  --to {:<16} {}: {}",
            app.id,
            app.title,
            takes(app)
        );
    }
    if lines.is_empty() {
        return lines;
    }
    format!("\n\nApps that are sent to by name, each with what it takes:{lines}")
}

/// What a send to one of these apps was asked for.
#[derive(Debug)]
pub(crate) struct Request<'a> {
    /// The app as the owner typed it.
    pub app: &'a str,
    pub files: Vec<PathBuf>,
    pub choices: Choices,
    pub replace: bool,
    pub later: bool,
    pub target: &'a targets::TargetArgs,
    /// The target flags as they were typed, for `--retry`.
    pub target_words: &'a str,
}

/// Where a send goes.
struct Place {
    /// The reader to send to now, or `None` when it has to wait.
    reader: Option<Reader>,
    label: String,
    /// The serial of the saved reader this is, which a waiting send is kept
    /// for. Nothing for an address or the simulator, which name no reader
    /// the queue could recognise when it comes back.
    serial: Option<String>,
}

/// Finds the reader, giving somebody at a terminal the minute to wake it.
fn place(target: &targets::Target, later: bool) -> Result<Place, String> {
    let at_once = |reader: Reader| {
        if later {
            return Err(console::usage(
                "--later keeps a file for a saved reader; name one with --reader NAME",
            ));
        }
        Ok(Place {
            label: reader.label(),
            reader: Some(reader),
            serial: None,
        })
    };
    match target {
        targets::Target::Simulator => at_once(Reader::Simulator),
        targets::Target::Address(host) => {
            if !super::valid_device_host(host) {
                return Err(console::usage(format!(
                    "{host:?} is not an address this can reach"
                )));
            }
            at_once(Reader::Device(host.clone()))
        }
        targets::Target::Nickname(name) => {
            let store = super::readers::Store::load(&super::readers::store_path())?;
            let Some(saved) = store.find(name) else {
                // The resolver words the mistake, with the names there are.
                return Err(targets::resolve_nickname_now(name)
                    .err()
                    .unwrap_or_else(|| {
                        console::target(format!("No reader is saved as \"{name}\"."))
                    }));
            };
            let found = if later {
                None
            } else if targets::somebody_is_there() {
                targets::resolve_nickname(name).ok()
            } else {
                targets::resolve_nickname_now(name).ok()
            };
            Ok(Place {
                reader: found.map(Reader::Device),
                label: format!("\"{name}\""),
                serial: Some(saved.serial.clone()),
            })
        }
    }
}

/// Checks what can be known of a file before anything is made or sent.
fn checked<'a>(app: &'a App, path: &Path, from: &str) -> Result<&'a Receives, String> {
    let meta = fs::metadata(path)
        .map_err(|_| format!("Can't open {from:?}. Check the path and file permissions."))?;
    if !meta.is_file() {
        return Err(console::usage(format!("{from} is not a file.")));
    }
    let kind = prepare::extension(path);
    let Some(receives) = app.receiving(&kind) else {
        return Err(console::unsupported(format!(
            "{from} is not a file {} takes. It takes {}.",
            app.title,
            takes(app)
        )));
    };
    if meta.len() == 0 {
        return Err(format!("{from} is empty, so it was not sent."));
    }
    Ok(receives)
}

/// Refuses a file past what the app said it can hold.
fn within_its_size(app: &App, receives: &Receives, ready: &Ready) -> Result<(), String> {
    let bytes = fs::metadata(&ready.path).map_or(0, |meta| meta.len());
    let most = receives.max_kb.saturating_mul(1024);
    if bytes <= most {
        return Ok(());
    }
    Err(console::unsupported(format!(
        "{} is {}{}. {} takes {} up to {}, so it was not sent.",
        ready.from,
        size_words(bytes),
        if ready.made { " once prepared" } else { "" },
        app.title,
        receives.many,
        size_words(most)
    )))
}

/// A file that goes over as it is, checked against what the app takes and
/// read whole.
pub(crate) fn as_it_is(app: &App, path: &Path) -> Result<Sending, String> {
    let from = path.display().to_string();
    let receives = checked(app, path, &from)?;
    let title = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ready = Ready {
        path: path.to_owned(),
        title,
        from,
        made: false,
    };
    within_its_size(app, receives, &ready)?;
    read(&ready, receives)
}

/// Whether the one file an app keeps may be replaced.
///
/// This command cannot see what the app has already taken in, so it asks
/// every time, as a send to Panels does. A pipe cannot be asked and is told
/// to say `--replace`.
fn replacing_is_agreed(
    app: &App,
    receives: &Receives,
    label: &str,
    line: &str,
) -> Result<bool, String> {
    use std::io::{IsTerminal as _, Write as _};
    let warning = format!(
        "{} keeps one {} at a time, so this takes the place of any it has on {label}.",
        app.title, receives.one
    );
    if !std::io::stdin().is_terminal() {
        eprintln!("{warning} Add --replace to send it anyway.");
        return Err(console::usage(format!("{line} --replace")));
    }
    print!("{warning} Send it? [y/N] ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    std::io::stdin()
        .read_line(&mut answer)
        .map_err(|error| format!("read the answer: {error}"))?;
    let agreed = super::confirmation_answer(&answer);
    if !agreed {
        println!("Nothing was sent.");
    }
    Ok(agreed)
}

/// The entry of which this send holds more files than the app keeps.
fn too_many_of_one<'a>(kept: &[&'a Receives]) -> Option<&'a Receives> {
    kept.iter()
        .enumerate()
        .find(|(index, receives)| {
            receives.keeps_one && kept[..*index].iter().any(|other| other == *receives)
        })
        .map(|(_, receives)| *receives)
}

/// Sends files to an app through its manifest, or keeps them for a reader
/// that is not there.
pub(crate) fn send(request: &Request<'_>) -> Result<(), String> {
    let app = named(request.app).ok_or_else(|| not_an_app_to_send_to(request.app))?;
    let line = format!(
        "kobo send {} --to {}",
        request
            .files
            .iter()
            .map(|file| typed(&file.display().to_string()))
            .collect::<Vec<_>>()
            .join(" "),
        app.id
    );
    if request.files.is_empty() {
        return Err(console::usage(format!(
            "Choose a file to send: kobo send FILE --to {}",
            app.id
        )));
    }
    if request.files.len() > kobo_inbox::MAX_WAITING {
        return Err(console::usage(format!(
            "One send takes up to {} files. Send these in smaller lots.",
            kobo_inbox::MAX_WAITING
        )));
    }
    if request.choices != Choices::default() && app.id != "crossstitch" {
        return Err(console::usage(
            "--stitches and --colours belong to a picture sent with --to crossstitch",
        ));
    }
    // Everything the names and sizes can say is said before a reader is
    // looked for and before minutes are spent making a pack.
    let steps = prepare::steps(&app.id, &app.title, &request.files)?;
    let mut kept = Vec::new();
    for step in &steps {
        if let Step::AsIs(path) | Step::Photo(path) = step {
            kept.push(checked(app, path, &path.display().to_string())?);
        }
    }
    let place = place(&request.target.resolve()?, request.later)?;
    // The first entry that keeps one is the one asked about. It is asked
    // before a pack is made, so nobody waits minutes to be asked.
    if !request.replace {
        let alone = app.receives.iter().find(|receives| receives.keeps_one);
        let makes = steps.iter().any(Step::makes);
        if let Some(receives) = alone.filter(|entry| makes || kept.contains(entry)) {
            if !replacing_is_agreed(app, receives, &place.label, &line)? {
                return Ok(());
            }
        }
    }
    let pending = keep_for_a_retry(request, app);
    let outcome = carry(app, request, &steps, &place).map_err(|error| {
        if pending {
            format!("{error}\nThe selection is kept; retry with: kobo send --retry")
        } else {
            error
        }
    })?;
    if pending {
        receipts::Pending::clear(&receipts::pending_path());
    }
    println!("{outcome}");
    Ok(())
}

/// Keeps a send for `--retry`, when that is something it can repeat: one
/// file, sent by the owner. The queue's own sends come back by themselves,
/// and must not take the place of the one the owner might want to repeat.
fn keep_for_a_retry(request: &Request<'_>, app: &App) -> bool {
    let [file] = request.files.as_slice() else {
        return false;
    };
    if request.choices != Choices::default() || file.starts_with(delivery::queue_folder()) {
        return false;
    }
    receipts::Pending {
        as_epub: false,
        resend: false,
        file: file.display().to_string(),
        app: Some(app.id.clone()),
        target: request.target_words.to_owned(),
    }
    .save(&receipts::pending_path())
    .is_ok()
}

/// Makes ready, then sends or keeps. Answers with the lines that say which.
fn carry(
    app: &'static App,
    request: &Request<'_>,
    steps: &[Step],
    place: &Place,
) -> Result<String, String> {
    if let Some(reader) = place
        .reader
        .as_ref()
        .filter(|_| steps.iter().any(Step::makes))
    {
        // An app that is not there is worth knowing about before the pack
        // is made. A reader that has gone by now is found out below.
        if let Err(Missed::Refused(why)) = app_inbox::look(reader, app) {
            return Err(why);
        }
    }
    let mut workshop = Workshop::new()?;
    let mut ready = Vec::new();
    let mut kinds = Vec::new();
    for step in steps {
        let made = workshop.take(step, request.choices)?;
        let receives = checked(app, &made.path, &made.from)?;
        within_its_size(app, receives, &made)?;
        ready.push(made);
        kinds.push(receives);
    }
    if let Some(receives) = too_many_of_one(&kinds) {
        return Err(console::usage(format!(
            "{} keeps one {} at a time. Send one.",
            app.title, receives.one
        )));
    }
    let Some(reader) = &place.reader else {
        return keep(app, &ready, place, request.later);
    };
    let sending = ready
        .iter()
        .zip(&kinds)
        .map(|(ready, receives)| read(ready, receives))
        .collect::<Result<Vec<_>, _>>()?;
    let sent = app_inbox::look(reader, app)
        .and_then(|shelf| app_inbox::send(reader, app, shelf, &sending, request.replace));
    match sent {
        Ok(landed) => {
            note_sent(app, &landed);
            Ok(said(app, &landed, &place.label))
        }
        Err(Missed::Refused(why)) => Err(why),
        // A saved reader that fell asleep half way gets the send later, as
        // a book does. The files that did cross are recognised then.
        Err(Missed::Away(_)) if place.serial.is_some() => keep(app, &ready, place, false),
        Err(Missed::Away(why)) => Err(super::unreachable_device(why)),
    }
}

fn read(ready: &Ready, receives: &Receives) -> Result<Sending, String> {
    let bytes =
        fs::read(&ready.path).map_err(|error| format!("could not read {}: {error}", ready.from))?;
    let instead_of = if receives.keeps_one {
        receives.types.clone()
    } else {
        Vec::new()
    };
    Ok(Sending::new(
        &ready.title,
        &prepare::extension(&ready.path),
        bytes,
        instead_of,
    ))
}

/// Puts what is ready in the queue for its saved reader.
///
/// What was made is kept, not what it was made from: the reader may be back
/// at three in the morning, and this computer has already done the work.
fn keep(app: &'static App, ready: &[Ready], place: &Place, later: bool) -> Result<String, String> {
    let serial = place
        .serial
        .as_deref()
        .ok_or_else(|| console::target(delivery::AWAY))?;
    let replaces = app.receives.iter().any(|receives| receives.keeps_one);
    let parsed = app_sends::Parsed {
        kind: &app.id,
        verb: VERB,
        inputs: ready.iter().map(|ready| ready.path.clone()).collect(),
        names: Vec::new(),
        // Replacing was agreed to above, and nobody will be there to ask.
        options: if replaces {
            vec!["--replace".to_owned()]
        } else {
            Vec::new()
        },
        reader: None,
    };
    let kept = app_sends::keep(&delivery::queue_folder(), &parsed, serial)?;
    Ok(app_sends::kept_words(
        &kept.title,
        kept.bytes,
        if later { "" } else { delivery::AWAY },
    ))
}

/// Writes what landed into the history the queue shows.
fn note_sent(app: &App, landed: &Landed) {
    use super::sent_history::{record, Entry, Outcome};
    for sent in &landed.new {
        let title = format!("{} for {}", app_inbox::shown(sent), app.title);
        record(
            &delivery::queue_folder(),
            &Entry::now(&title, "app", Outcome::Sent),
        );
    }
}

/// The lines that end a send.
fn said(app: &App, landed: &Landed, label: &str) -> String {
    let mut lines = Vec::new();
    match landed.new.as_slice() {
        [] => {}
        [one] => lines.push(format!(
            "Sent {} to {} on {label}. {} reads it the next time it is opened.",
            app_inbox::shown(one),
            app.title,
            app.title
        )),
        several => {
            lines.push(format!(
                "Sent {} files to {} on {label}. {} reads them the next time it is opened.",
                several.len(),
                app.title,
                app.title
            ));
            lines.extend(
                several
                    .iter()
                    .map(|sent| format!("  {}", app_inbox::shown(sent))),
            );
        }
    }
    lines.extend(landed.already.iter().map(|sent| {
        format!(
            "{} was already waiting in {} on {label} and was not sent again.",
            app_inbox::shown(sent),
            app.title
        )
    }));
    lines.join("\n")
}

/// The name and the words the queue keeps an app's files under: its id, its
/// title, what one file is called and what several are.
pub(crate) fn queue_words(
) -> impl Iterator<Item = (&'static str, &'static str, &'static str, &'static str)> {
    apps().map(|app| {
        let (one, many) = match app.receives.as_slice() {
            [only] => (only.one.as_str(), only.many.as_str()),
            _ => ("file", "files"),
        };
        (app.id.as_str(), app.title.as_str(), one, many)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, title: &str, receives: &str) -> App {
        App::parse(&format!(
            r#"{{"id": "{id}", "display_name": "{title}", "short_label": "{title}",
                "summary": "An app that takes files.", "version": "1.0.0", "glyph": "book",
                "capabilities": [], "companion": {{"receives": [{receives}]}}}}"#
        ))
        .expect("a manifest")
    }

    fn entry(types: &str, one: &str, many: &str, keep: &str) -> String {
        format!(
            r#"{{"types": [{types}], "one": "{one}", "many": "{many}", "max_kb": 4,
                "keep": "{keep}"}}"#
        )
    }

    fn some_apps() -> Vec<App> {
        vec![
            app(
                "calendar",
                "Calendar",
                &entry(r#""ics""#, "calendar", "calendars", "many"),
            ),
            app(
                "chessbooks",
                "Chess Books",
                &entry(r#""pgn""#, "game file", "game files", "many"),
            ),
            app(
                "parallel",
                "Two Languages",
                &entry(r#""pair""#, "paired book", "paired books", "one"),
            ),
            app(
                "timetable",
                "Timetable",
                &entry(r#""ics", "csv""#, "timetable", "timetables", "one"),
            ),
        ]
    }

    fn scratch(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("kobo-declared-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a scratch folder");
        folder
    }

    #[test]
    fn an_app_is_found_by_its_id_or_by_the_name_on_the_reader() {
        let apps = some_apps();
        for word in ["chessbooks", "Chess Books", "chess-books", "CHESSBOOKS"] {
            assert_eq!(
                named_in(apps.iter(), word).map(|app| app.id.as_str()),
                Some("chessbooks"),
                "{word}"
            );
        }
        assert!(named_in(apps.iter(), "chess").is_none());
    }

    #[test]
    fn the_older_companions_are_never_sent_to_through_a_manifest() {
        for companion in Companion::ALL {
            assert!(named(companion.name()).is_none(), "{}", companion.name());
            assert!(apps().all(|app| app.id != companion.name()));
        }
    }

    #[test]
    fn an_unknown_app_is_answered_with_every_name_there_is() {
        let error = not_an_app_to_send_to("toaster");
        assert!(error.contains("No app called toaster"), "{error}");
        for name in ["books", "panels"] {
            assert!(error.contains(name), "{error}");
        }
        let error = not_an_app_to_send_to("sudoku");
        assert!(error.contains("takes no files"), "{error}");
    }

    #[test]
    fn a_type_only_one_new_app_takes_is_suggested_and_not_sent() {
        let apps = some_apps();
        let said = suggest(apps.iter(), "my games.pgn").expect("a suggestion");
        assert!(said.contains("Chess Books takes .pgn files"), "{said}");
        assert!(said.contains("--to chessbooks"), "{said}");
        assert!(!said.contains("send my games.pgn"), "{said}");
    }

    #[test]
    fn a_type_several_new_apps_take_is_a_choice_and_never_a_guess() {
        let apps = some_apps();
        let said = suggest(apps.iter(), "term.ICS").expect("a choice");
        assert!(said.contains("More than one app"), "{said}");
        assert!(said.contains("--to calendar"), "{said}");
        assert!(said.contains("--to timetable"), "{said}");
        assert!(suggest(apps.iter(), "notes.docx").is_none());
        assert!(suggest(apps.iter(), "README").is_none());
    }

    #[test]
    fn a_file_of_another_type_is_refused_with_what_the_app_takes() {
        let folder = scratch("types");
        let apps = some_apps();
        let picture = folder.join("board.gif");
        fs::write(&picture, b"GIF89a").expect("a picture");
        let error = checked(&apps[1], &picture, "board.gif").unwrap_err();
        assert!(
            error.contains("board.gif is not a file Chess Books takes"),
            "{error}"
        );
        assert!(error.contains("game files (.pgn) up to 4 KB"), "{error}");
        let empty = folder.join("empty.pgn");
        fs::write(&empty, b"").expect("an empty file");
        assert!(checked(&apps[1], &empty, "empty.pgn")
            .unwrap_err()
            .contains("is empty"));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_file_past_the_apps_limit_is_refused_with_both_sizes() {
        let folder = scratch("sizes");
        let apps = some_apps();
        let games = folder.join("all.PGN");
        fs::write(&games, vec![b'1'; 4096]).expect("games");
        let mut ready = Ready {
            path: games.clone(),
            title: "all".to_owned(),
            from: "all.PGN".to_owned(),
            made: false,
        };
        let receives = checked(&apps[1], &games, "all.PGN").expect("its kind");
        assert!(within_its_size(&apps[1], receives, &ready).is_ok());
        fs::write(&games, vec![b'1'; 4097]).expect("games");
        let error = within_its_size(&apps[1], receives, &ready).unwrap_err();
        assert!(error.contains("all.PGN is 5 KB."), "{error}");
        assert!(error.contains("up to 4 KB"), "{error}");
        ready.made = true;
        let error = within_its_size(&apps[1], receives, &ready).unwrap_err();
        assert!(error.contains("once prepared"), "{error}");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn two_files_for_an_app_that_keeps_one_are_refused() {
        let apps = some_apps();
        let many = &apps[1].receives[0];
        let one = &apps[3].receives[0];
        assert!(too_many_of_one(&[many, many]).is_none());
        assert!(too_many_of_one(&[one]).is_none());
        assert_eq!(too_many_of_one(&[one, one]), Some(one));
    }

    #[test]
    fn the_help_lists_each_app_with_what_it_takes() {
        let apps = some_apps();
        let help = help_for(apps.iter());
        assert!(help.contains("--to chessbooks"), "{help}");
        assert!(help.contains("Chess Books: game files (.pgn)"), "{help}");
        assert!(help.contains("two EPUB books"), "{help}");
        assert_eq!(help_for(std::iter::empty()), "");
    }

    #[test]
    fn the_last_line_says_what_went_and_what_was_there_already() {
        let apps = some_apps();
        let game =
            |title: &str| Sending::new(title, "pgn", title.as_bytes().to_vec(), Vec::new()).sent;
        let text = said(
            &apps[1],
            &Landed {
                new: vec![game("Vienna")],
                already: vec![game("Hastings")],
            },
            "\"clara\"",
        );
        assert!(
            text.contains("Sent Vienna.pgn to Chess Books on \"clara\"."),
            "{text}"
        );
        assert!(text.contains("Hastings.pgn was already waiting"), "{text}");
    }
}
