//! What the window asks so it can help with an app on the reader, or change
//! one of the reader's settings, from this computer.
//!
//! Every answer here is a `kobo` command run with `--json` and read back,
//! and every change is the command a terminal would type. The page picks a
//! question or a change from a fixed list by name; nothing it sends is put
//! on a command line until it has been checked against what that one word
//! may hold: a saved reader, a number Settings offers, an id of letters and
//! digits, a time zone on the reader's list.
//!
//! Folders are the one exception to "no path from the page". Sync keeps a
//! folder on this computer in step with the reader, and Vault reads a whole
//! folder of notes; copying either into the server's scratch would defeat
//! the first and cost a second copy of the second. A folder named here has
//! to be an existing directory inside the owner's home, and it is only ever
//! read, by the same command that would read it from a terminal.

use std::fs;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};

use super::api::{bad, conflict, failed, reader_named, start_command, text};
use super::http::Response;
use super::jobs::Kind;
use super::server::{Request, Shared};
use crate::console;

/// A question the window may ask, and the command that answers it.
struct Question {
    name: &'static str,
    words: &'static [&'static str],
    /// Whether it is asked of a reader, and so takes `--reader`.
    of_reader: bool,
}

const QUESTIONS: &[Question] = &[
    Question {
        name: "sidekick",
        words: &["sidekick", "status"],
        of_reader: false,
    },
    Question {
        name: "apps",
        words: &["apps", "installed"],
        of_reader: true,
    },
    // Asking also brings the numbers over, so the picture that is drawn
    // from them next needs no second connection to the reader.
    Question {
        name: "stats",
        words: &["stats"],
        of_reader: true,
    },
    Question {
        name: "sleep",
        words: &["sleep", "status"],
        of_reader: true,
    },
    Question {
        name: "updates",
        words: &["updates", "status"],
        of_reader: true,
    },
    Question {
        name: "notes",
        words: &["updates", "notes"],
        of_reader: true,
    },
    Question {
        name: "lastbackup",
        words: &["backup", "last"],
        of_reader: true,
    },
    Question {
        name: "timezone",
        words: &["timezone", "status"],
        of_reader: true,
    },
    Question {
        name: "frame",
        words: &["frame", "ls"],
        of_reader: true,
    },
    Question {
        name: "musicstand",
        words: &["musicstand", "ls"],
        of_reader: true,
    },
    Question {
        name: "vault",
        words: &["vault", "ls"],
        of_reader: true,
    },
    Question {
        name: "zones",
        words: &["timezone", "list"],
        of_reader: false,
    },
    Question {
        name: "birds",
        words: &["birds", "status"],
        of_reader: false,
    },
    Question {
        name: "sync",
        words: &["sync", "status"],
        of_reader: false,
    },
    Question {
        name: "vaults",
        words: &["vault", "find"],
        of_reader: false,
    },
    Question {
        name: "paperterm",
        words: &["stream", "status"],
        of_reader: false,
    },
    Question {
        name: "scoremodels",
        words: &["musicstand", "models", "status"],
        of_reader: false,
    },
];

/// The command line for a question, with `--json` and the reader.
fn question_line(question: &Question, reader: Option<&str>) -> Vec<String> {
    let mut line: Vec<String> = question
        .words
        .iter()
        .map(|word| (*word).to_owned())
        .collect();
    line.push("--json".to_owned());
    if let (true, Some(reader)) = (question.of_reader, reader) {
        line.push("--reader".to_owned());
        line.push(reader.to_owned());
    }
    line
}

/// Runs the command and waits for it, answering the JSON it printed: the
/// `data` of the usual envelope, or the whole object for a command that
/// prints its own shape.
pub(super) fn run_json(program: &Path, line: &[String]) -> Result<Value, Response> {
    let output = crate::console::background_command(program)
        .args(line)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| failed(&format!("Couldn’t start the Cobalt helper. {error}")))?;
    if !output.status.success() {
        return Err(command_failed(&output));
    }
    let said = String::from_utf8_lossy(&output.stdout);
    // Sync prints a pretty-printed object with nested folders. Other commands
    // can write progress lines before their one-line JSON answer.
    let answer = said
        .rfind("\n{")
        .map_or(said.as_ref(), |at| &said[at + 1..]);
    let value: Value = serde_json::from_str(answer)
        .ok()
        .or_else(|| {
            said.lines()
                .rev()
                .find(|line| line.trim_start().starts_with('{'))
                .and_then(|line| serde_json::from_str(line).ok())
        })
        .ok_or_else(|| {
            failed("Cobalt couldn’t read the helper’s response. Check for updates and try again.")
        })?;
    Ok(match value.get("data") {
        Some(data) if value.get("command").is_some() => data.clone(),
        _ => value,
    })
}

/// Runs a change and waits for it, answering what it said.
pub(super) fn run_change(program: &Path, line: &[String]) -> Result<String, Response> {
    let output = crate::console::background_command(program)
        .args(line)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| failed(&format!("Couldn’t start the Cobalt helper. {error}")))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        Err(command_failed(&output))
    }
}

/// A command that did not succeed, as the refusal that says why. A reader
/// that could not be reached has its own kind, because what the owner does
/// about it (wake the reader) is different from anything else.
fn command_failed(output: &std::process::Output) -> Response {
    if output.status.code() == Some(i32::from(console::EXIT_TARGET)) {
        return Response::refusal(502, "Bad Gateway", "unreachable", super::reasons::SILENT);
    }
    let said = String::from_utf8_lossy(&output.stderr);
    // The command says what went wrong after its name, below whatever it
    // said on the way there. The window shows the reason, not the name.
    let said = said
        .find("kobo: ")
        .map_or(said.as_ref(), |start| &said[start + "kobo: ".len()..])
        .trim();
    failed(if said.is_empty() {
        "The kobo command stopped without saying why."
    } else {
        said
    })
}

/// `GET /api/reader/read?what=NAME&reader=NAME`: one question, answered
/// with the command's own JSON.
pub fn read(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let what = request.head.query("what").unwrap_or_default();
    // Not found rather than refused: a question about something there is
    // no question for is answered the way every question here answers
    // something that is not there.
    let Some(question) = QUESTIONS.iter().find(|question| question.name == what) else {
        return Response::refusal(404, "Not Found", "not_found", "There is no such question.");
    };
    let reader = if question.of_reader {
        match reader_named(
            &shared.machine,
            request.head.query("reader").as_deref(),
            true,
        ) {
            Ok(name) => Some(name),
            Err(refusal) => return refusal,
        }
    } else {
        None
    };
    let line = question_line(question, reader.as_deref());
    match run_json(&shared.machine.program, &line) {
        Ok(value) => Response::ok(&value),
        // Sync that has never been set up is an answer, not a failure: the
        // window draws it as a switch with nothing behind it yet.
        Err(_) if question.name == "sync" => Response::ok(&json!({ "set_up": false })),
        Err(refusal) => refusal,
    }
}

/// An on or off the reader takes.
fn on_off(value: &str) -> Option<&'static str> {
    match value {
        "on" | "true" => Some("on"),
        "off" | "false" => Some("off"),
        _ => None,
    }
}

/// A name or id the reader made: letters, digits, dash, dot and underscore,
/// not starting with a dash or a dot, so it cannot be read as an option or
/// climb out of a folder.
fn plain_name(value: &str) -> Option<&str> {
    let ok = !value.is_empty()
        && value.len() <= 120
        && !value.starts_with(['-', '.'])
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'));
    ok.then_some(value)
}

/// The command line for a change, and the question to answer it with.
fn change_line(what: &str, value: &str) -> Result<(Vec<String>, &'static str), String> {
    let words = |list: &[&str]| {
        list.iter()
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>()
    };
    let wrong = || format!("That is not a value for {what}.");
    let line = match what {
        "sleep.appearance" => {
            let mode = kobod::appearance::Choice::from_word(value).ok_or_else(wrong)?;
            words(&["appearance", mode.word()])
        }
        "sleep.stay" => words(&["sleep", "stay", on_off(value).ok_or_else(wrong)?]),
        "sleep.after" => {
            let minutes = ["5", "15", "30", "60"]
                .into_iter()
                .find(|minutes| *minutes == value)
                .ok_or_else(wrong)?;
            words(&["sleep", "after", minutes])
        }
        "wallpaper.edition" if kobo_ui::NewsEdition::parse(value).is_some() => {
            words(&["wallpaper", "edition", value])
        }
        "wallpaper.mode" if matches!(value, "auto" | "battery") => {
            words(&["wallpaper", "mode", value])
        }
        "wallpaper.location" if value == "clear" || kobo_ui::DeskPlace::parse(value).is_some() => {
            words(&["wallpaper", "location", value])
        }
        "wallpaper.highlight"
            if !value.is_empty()
                && !value.starts_with('-')
                && value.chars().count() <= 120
                && !value.chars().any(char::is_control) =>
        {
            words(&["wallpaper", "highlight", value])
        }
        // Files are accepted only through the single-use panel upload.
        "wallpaper.agenda" if value == "clear" => words(&["wallpaper", "agenda", "clear"]),
        "wallpaper.choose" => words(&["wallpaper", "choose", plain_name(value).ok_or_else(wrong)?]),
        "wallpaper.rm" => words(&["wallpaper", "rm", plain_name(value).ok_or_else(wrong)?]),
        "wallpaper.border" => words(&["wallpaper", "border", on_off(value).ok_or_else(wrong)?]),
        "wallpaper.logo" => {
            let at = ["top", "bottom"]
                .into_iter()
                .find(|at| *at == value)
                .ok_or_else(wrong)?;
            words(&["wallpaper", "logo", at])
        }
        "updates.cobalt" | "updates.apps" => {
            let which = what.trim_start_matches("updates.");
            words(&["updates", which, on_off(value).ok_or_else(wrong)?])
        }
        // A check asked of the Cobalt open on the reader. It takes no
        // value: there is one thing to ask.
        "updates.now" if value.is_empty() => words(&["updates", "now"]),
        "updates.channel" => {
            let channel = ["stable", "beta"]
                .into_iter()
                .find(|c| *c == value)
                .ok_or_else(wrong)?;
            words(&["updates", "channel", channel])
        }
        "timezone.set" => {
            let zone = kobo_policy::zones::find(value).ok_or_else(wrong)?;
            words(&["timezone", "set", zone.id])
        }
        "timezone.clear" => words(&["timezone", "clear"]),
        // Frame takes several photos off in one change, named with commas
        // between them, so a selection is one list written on the reader.
        "frame.rm" => {
            let mut line = words(&["frame", "rm"]);
            for id in value.split(',') {
                line.push(plain_name(id.trim()).ok_or_else(wrong)?.to_owned());
            }
            line
        }
        "musicstand.rm" | "vault.rm" => {
            let app = what.trim_end_matches(".rm");
            words(&[app, "rm", plain_name(value).ok_or_else(wrong)?])
        }
        _ => return Err("The window cannot change that.".to_owned()),
    };
    let answer = match what.split('.').next().unwrap_or_default() {
        "sleep" | "wallpaper" => "sleep",
        "updates" => "updates",
        "timezone" => "timezone",
        "frame" => "frame",
        "musicstand" => "musicstand",
        _ => "vault",
    };
    Ok((line, answer))
}

/// `POST /api/reader/change`: one change to a saved reader, `{what, value,
/// reader}`, made with the command and answered with what the reader holds
/// afterwards, so the window draws what is true rather than what it asked.
pub fn change(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let what = text(&body, "what").unwrap_or_default();
    let value = text(&body, "value").unwrap_or_default().trim();
    let (mut line, answer) = match change_line(what, value) {
        Ok(found) => found,
        Err(why) => return bad(&why),
    };
    let reader = match reader_named(&shared.machine, text(&body, "reader"), false) {
        Ok(name) => name,
        Err(refusal) => return refusal,
    };
    line.push("--reader".to_owned());
    line.push(reader.clone());
    if let Some(title) = shared.jobs.busy(Kind::Send) {
        return conflict(
            "busy",
            &format!("{title} has not finished yet. Wait for it, then try again."),
        );
    }
    let said = match run_change(&shared.machine.program, &line) {
        Ok(said) => said,
        Err(refusal) => return refusal,
    };
    // A removal for a reader that did not answer was kept in the queue for
    // it. Asking that reader what it holds now would only fail again, so
    // the answer is what was said, with nothing new about the reader.
    if said
        .lines()
        .any(|line| line.starts_with("Waiting for your Kobo: "))
    {
        return Response::ok(&json!({ "said": said, "now": null, "kept": true }));
    }
    let question = QUESTIONS
        .iter()
        .find(|question| question.name == answer)
        .expect("every change is answered by a question on the list");
    match run_json(
        &shared.machine.program,
        &question_line(question, Some(&reader)),
    ) {
        Ok(value) => Response::ok(&json!({ "said": said, "now": value })),
        Err(refusal) => refusal,
    }
}

/// `GET /api/reader/picture?name=NAME&reader=NAME`: one sleep picture, so
/// the window can show it before it is chosen. Cobalt's own drawn picture
/// has no file and is answered as not found.
pub fn picture(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let Some(name) = request
        .head
        .query("name")
        .filter(|name| plain_name(name).is_some())
    else {
        return Response::refusal(
            404,
            "Not Found",
            "not_found",
            "The reader offers no picture by that name.",
        );
    };
    // The pictures Cobalt ships are in this command already: answering
    // them here spares a process, and the reader a connection, each.
    if let Some((_, _, bytes)) = name.strip_prefix("cobalt.").and_then(|file| {
        crate::SHIPPED_WALLPAPERS
            .iter()
            .find(|(shipped, _, _)| *shipped == file)
    }) {
        return Response::picture(bytes);
    }
    let reader = match reader_named(
        &shared.machine,
        request.head.query("reader").as_deref(),
        true,
    ) {
        Ok(name) => name,
        Err(refusal) => return refusal,
    };
    picture_from(
        shared,
        &["wallpaper", "get", name.as_str()],
        &reader,
        "That picture is drawn by the reader.",
    )
}

/// `GET /api/reader/stats.png?reader=NAME`: the picture of what has been
/// read, drawn from the numbers `read?what=stats` last brought over. The
/// reader is not asked again.
pub fn stats_picture(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    match reader_named(
        &shared.machine,
        request.head.query("reader").as_deref(),
        true,
    ) {
        Ok(reader) => picture_from(
            shared,
            &["stats", "--kept"],
            &reader,
            "The picture could not be drawn.",
        ),
        Err(refusal) => refusal,
    }
}

/// The picture a command writes with `--out`, as an answer. `missing` is
/// said when the command succeeds and there is no picture.
fn picture_from(shared: &Arc<Shared>, words: &[&str], reader: &str, missing: &str) -> Response {
    let folder = fresh_folder(&shared.machine.scratch, "picture");
    if fs::create_dir_all(&folder).is_err() {
        return failed("The picture could not be kept on this computer.");
    }
    let out = folder.join("picture");
    let mut line: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    line.extend([
        "--out".to_owned(),
        out.display().to_string(),
        "--reader".to_owned(),
        reader.to_owned(),
    ]);
    let answer = match run_change(&shared.machine.program, &line) {
        Ok(_) => match fs::read(&out) {
            Ok(bytes) => Response::picture(&bytes),
            Err(_) => Response::refusal(404, "Not Found", "not_found", missing),
        },
        Err(refusal) => refusal,
    };
    let _ = fs::remove_dir_all(&folder);
    answer
}

/// A folder under the server's scratch that nothing else has used.
fn fresh_folder(scratch: &Path, kind: &str) -> PathBuf {
    static GIVEN: AtomicU64 = AtomicU64::new(0);
    let number = GIVEN.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.subsec_nanos());
    scratch.join(format!("{kind}-{}-{number}-{nanos:x}", std::process::id()))
}

/// What a drop folder may be called by the page: the name the server gave.
fn drop_folder(scratch: &Path, name: &str) -> Option<PathBuf> {
    let name = plain_name(name).filter(|name| name.starts_with("drop-"))?;
    let folder = scratch.join(name);
    folder.is_dir().then_some(folder)
}

/// `POST /api/drop`: a new, empty folder for the window to put files in
/// before a push.
///
/// The Mac app runs on this computer, so it copies the photos it was given
/// straight into the folder rather than sending each through the server a
/// file at a time. The push that follows names the folder by the name given
/// here, and nothing else.
pub fn new_drop(shared: &Arc<Shared>, _: &mut Request<'_>) -> Response {
    let folder = fresh_folder(&shared.machine.scratch, "drop");
    if fs::create_dir_all(&folder).is_err() {
        return failed("A folder for the files could not be made on this computer.");
    }
    let name = folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    Response::ok(&json!({ "drop": name, "folder": folder.display().to_string() }))
}

/// A folder of the owner's, named by the page: an existing directory inside
/// their home, by the path it really has.
pub(super) fn owner_folder(path: &str) -> Result<PathBuf, Response> {
    let refuse = || bad("Choose a folder inside your home folder.");
    if path.is_empty() || !Path::new(path).is_absolute() || path.chars().any(char::is_control) {
        return Err(refuse());
    }
    let real = fs::canonicalize(path).map_err(|_| refuse())?;
    let home = kobo_abi::home_directory()
        .and_then(|home| fs::canonicalize(home).ok())
        .ok_or_else(refuse)?;
    if !real.is_dir() || !real.starts_with(&home) || real == home {
        return Err(refuse());
    }
    Ok(real)
}

/// An album name: shown under each photo, so a line of ordinary text.
fn album_name(value: &str) -> Option<&str> {
    let value = value.trim();
    let ok = !value.is_empty()
        && value.chars().count() <= 60
        && !value.starts_with('-')
        && !value.chars().any(char::is_control);
    ok.then_some(value)
}

/// A drop folder and what is in it, in name order, or nothing when the
/// folder is not one the server made or holds nothing.
fn dropped(scratch: &Path, name: Option<&str>) -> Option<(PathBuf, Vec<String>)> {
    let folder = drop_folder(scratch, name?)?;
    let mut entries: Vec<PathBuf> = fs::read_dir(&folder)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    (!entries.is_empty()).then(|| {
        let entries = entries
            .iter()
            .map(|entry| entry.display().to_string())
            .collect();
        (folder, entries)
    })
}

/// A browser selection is one upload, one job and one cleanup, even when
/// interrupted. A bounded JSON line of [name, length] pairs precedes the
/// files in that order. Only the index is held in memory. No client-supplied
/// path is ever opened. Music Stand reads a named folder as one score of
/// pages and a separate score per PDF.
fn save_selection(
    source: io::Take<impl Read>,
    folder: &Path,
    app: &str,
    score: Option<&str>,
) -> Result<(), Response> {
    let invalid = || bad("Choose the files again. The selection was incomplete.");
    let length = source.limit();
    let mut stream = BufReader::new(source);
    let mut header = Vec::new();
    stream
        .by_ref()
        .take(64 * 1024)
        .read_until(b'\n', &mut header)
        .map_err(|_| invalid())?;
    if header.last() != Some(&b'\n') {
        return Err(invalid());
    }
    let files: Vec<(String, u64)> = serde_json::from_slice(&header).map_err(|_| invalid())?;
    let total = files
        .iter()
        .try_fold(header.len() as u64, |sum, (_, n)| sum.checked_add(*n));
    if files.is_empty() || files.len() > 512 || total != Some(length) {
        return Err(invalid());
    }
    let named;
    let destination = if app == "musicstand" {
        let title = score
            .and_then(score_title)
            .filter(|title| super::api::safe_name(title) == *title)
            .ok_or_else(|| bad("Choose a valid score title of up to 60 characters."))?;
        named = folder.join(title);
        fs::create_dir(&named).map_err(|_| failed("Could not create the score folder."))?;
        &named
    } else {
        folder
    };
    for (name, size) in files {
        let cleaned = super::api::safe_name(&name);
        let extension = cleaned
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase());
        let allowed = matches!(extension.as_deref(), Some("png" | "jpg" | "jpeg"))
            || (app == "musicstand" && extension.as_deref() == Some("pdf"))
            || (app == "frame" && matches!(extension.as_deref(), Some("webp" | "gif")));
        if !allowed || size == 0 || name.contains(['/', '\\']) {
            return Err(bad("Choose nonempty images or Music Stand PDFs."));
        }
        let mut out = fs::File::create_new(destination.join(cleaned))
            .map_err(|_| bad("Could not save the selection. Check for duplicate names."))?;
        let copied = io::copy(&mut stream.by_ref().take(size), &mut out)
            .map_err(|_| failed("Could not save the files. Check your free space."))?;
        if copied != size {
            return Err(invalid());
        }
    }
    Ok(())
}

/// Browser pickers supply bytes, never a host path. Keep each upload in
/// its own drop folder and give the existing push job ownership on success.
pub fn file(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let Some(app) = request
        .head
        .query("app")
        .filter(|a| matches!(a.as_str(), "frame" | "musicstand" | "wallpaper"))
    else {
        return bad("Choose a photo, score or wallpaper.");
    };
    let reader = match reader_named(
        &shared.machine,
        request.head.query("reader").as_deref(),
        false,
    ) {
        Ok(reader) => reader,
        Err(refusal) => return refusal,
    };
    let Ok(_receiving) = shared.machine.receiving.lock() else {
        return failed("Another file is still arriving.");
    };
    let folder = fresh_folder(&shared.machine.scratch, "drop");
    let name = super::api::safe_name(&request.head.query("name").unwrap_or_default());
    let write = || -> Result<Response, Response> {
        fs::create_dir(&folder).map_err(|_| failed("Could not prepare the upload."))?;
        if request.head.query("batch").as_deref() == Some("1") {
            let score = request.head.query("score");
            let source = request.upload_reader().map_err(Response::malformed)?;
            save_selection(source, &folder, &app, score.as_deref())?;
        } else {
            let mut out = fs::File::create_new(folder.join(name))
                .map_err(|_| failed("Could not save this file."))?;
            request.save(&mut out).map_err(Response::malformed)?;
        }
        let body = json!({"app": app, "drop": folder.file_name().and_then(|n| n.to_str()),
            "fit": request.head.query("fit"), "album": request.head.query("album"),
            "plan": request.head.query("plan").as_deref() == Some("1"),
            "replace": request.head.query("replace").as_deref() == Some("1")});
        let (title, mut line, _) = push_line(&shared.machine.scratch, &body)?;
        line.extend(["--reader".to_owned(), reader]);
        let cleanup = folder.clone();
        Ok(start_command(
            shared,
            Kind::Send,
            title,
            None,
            line,
            None,
            move || {
                let _ = fs::remove_dir_all(cleanup);
            },
        ))
    };
    let response = write().unwrap_or_else(|refusal| refusal);
    if response.status >= 400 {
        let _ = fs::remove_dir_all(folder);
    }
    response
}

/// `POST /api/app/push`: sends what the owner chose to one app, as a job.
///
/// - Frame: the photos in a drop folder, with `fit` (crop or pad), `album`
///   and `replace`.
/// - Music Stand: the PDFs or page pictures in a drop folder, with
///   `replace`.
/// - Vault: a notes folder of the owner's, with `exclude` and `replace`,
///   or only its plan with `plan`.
/// - Sleep pictures: the pictures in a drop folder, added to the ones the
///   reader can show while asleep.
pub fn push(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let reader = match reader_named(&shared.machine, text(&body, "reader"), false) {
        Ok(name) => name,
        Err(refusal) => return refusal,
    };
    let (title, mut line, cleanup) = match push_line(&shared.machine.scratch, &body) {
        Ok(found) => found,
        Err(refusal) => return refusal,
    };
    line.extend(["--reader".to_owned(), reader]);
    start_command(shared, Kind::Send, title, None, line, None, move || {
        if let Some(folder) = cleanup {
            let _ = fs::remove_dir_all(folder);
        }
    })
}

/// Only a Music Stand output folder is accepted for the shortcut after
/// transcription. The reader gets the page images. The MIDI and `MusicXML`
/// files remain with the owner and no cleanup ever runs on this folder.
fn generated_score(folder: &Path) -> Result<(), Response> {
    let refuse = || bad("Choose the pages from the finished score instead.");
    let mut pages = false;
    for entry in fs::read_dir(folder).map_err(|_| refuse())? {
        let entry = entry.map_err(|_| refuse())?;
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            return Err(refuse());
        }
        let name = entry.file_name();
        let name = name.to_str().ok_or_else(refuse)?;
        if matches!(
            Path::new(name).extension().and_then(|ext| ext.to_str()),
            Some("mid" | "musicxml")
        ) {
            continue;
        }
        if !name
            .strip_prefix("page-")
            .and_then(|s| s.strip_suffix(".png"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(refuse());
        }
        pages = true;
    }
    if pages {
        Ok(())
    } else {
        Err(refuse())
    }
}

fn vault_line(folder: &Path, verb: &str, body: &Value) -> Result<Vec<String>, Response> {
    let mut line = vec![
        "vault".to_owned(),
        verb.to_owned(),
        folder.display().to_string(),
    ];
    if let Some(items) = body.get("exclude") {
        let Some(items) = items.as_array() else {
            return Err(bad("Give a list of paths to leave out."));
        };
        for item in items {
            let Some(exclude) = item.as_str().and_then(album_name) else {
                return Err(bad(
                    "Each path to leave out is one line of up to 60 characters.",
                ));
            };
            line.extend(["--exclude".to_owned(), exclude.to_owned()]);
        }
    }
    Ok(line)
}

/// The command a push runs, before its reader is added: its title, its
/// words, and the drop folder to clear once it has run.
///
/// `--replace` is on the line only when the window sent `replace: true`,
/// which it does only when the owner ticked the box that says so. Every
/// other push adds to what the reader has.
fn push_line(
    scratch: &Path,
    body: &Value,
) -> Result<(&'static str, Vec<String>, Option<PathBuf>), Response> {
    let flag = |name: &str| body.get(name).and_then(Value::as_bool) == Some(true);
    let verb = if flag("plan") { "plan" } else { "push" };
    let (title, mut line, cleanup) = match text(body, "app").unwrap_or_default() {
        "frame" => {
            let Some(folder) = text(body, "drop").and_then(|name| drop_folder(scratch, name))
            else {
                return Err(bad("Choose the photos again."));
            };
            let mut line = vec![
                "frame".to_owned(),
                verb.to_owned(),
                folder.display().to_string(),
            ];
            match text(body, "fit") {
                None => {}
                Some(fit @ ("crop" | "pad")) => line.extend(["--fit".to_owned(), fit.to_owned()]),
                Some(_) => return Err(bad("Fit is crop or pad.")),
            }
            // Without a name Frame would file the photos under the drop
            // folder's, which means nothing to anyone.
            let album = text(body, "album")
                .filter(|album| !album.trim().is_empty())
                .unwrap_or("Photos");
            let Some(album) = album_name(album) else {
                return Err(bad("An album name is one line of up to 60 characters."));
            };
            line.extend(["--album".to_owned(), album.to_owned()]);
            let title = if flag("plan") {
                "Comparing photos with your Kobo"
            } else {
                "Sending photos to Frame"
            };
            (title, line, Some(folder))
        }
        // Each PDF is a score of its own; the page pictures together are
        // one score, named after the folder they are in, which is why the
        // window puts them in a folder of the score's name.
        "musicstand" => {
            let mut line = vec!["musicstand".to_owned(), verb.to_owned()];
            let cleanup = if let Some(path) = text(body, "generated") {
                let folder = owner_folder(path)?;
                generated_score(&folder)?;
                line.push(folder.display().to_string());
                None
            } else {
                let Some((folder, entries)) = dropped(scratch, text(body, "drop")) else {
                    return Err(bad("Choose the scores again."));
                };
                line.extend(entries);
                Some(folder)
            };
            let title = if flag("plan") {
                "Comparing scores with your Kobo"
            } else {
                "Sending scores to Music Stand"
            };
            (title, line, cleanup)
        }
        "wallpaper" => {
            let Some((folder, pictures)) = dropped(scratch, text(body, "drop")) else {
                return Err(bad("Choose the pictures again."));
            };
            let mut line = vec!["wallpaper".to_owned(), "add".to_owned()];
            line.extend(pictures);
            ("Sending sleep pictures", line, Some(folder))
        }
        "vault" => {
            let folder = owner_folder(text(body, "folder").unwrap_or_default())?;
            let line = vault_line(&folder, verb, body)?;
            let title = if verb == "plan" {
                "Comparing notes with your Kobo"
            } else {
                "Sending notes to Vault"
            };
            (title, line, None)
        }
        _ => return Err(bad("That app takes nothing from here.")),
    };
    // Sleep pictures are added one name at a time and have nothing to
    // replace wholesale.
    if flag("replace") && line.first().is_some_and(|command| command != "wallpaper") {
        line.push("--replace".to_owned());
    }
    Ok((title, line, cleanup))
}

/// A station address for the Birds listener: http, a host and a port, and
/// nothing that could be read as an option or split into two words.
fn station(value: &str) -> Option<&str> {
    let value = value.trim().trim_end_matches('/');
    let rest = value.strip_prefix("http://")?;
    let ok = !rest.is_empty()
        && rest.len() <= 200
        && !rest.chars().any(|c| c.is_whitespace() || c.is_control())
        && !rest.starts_with('-');
    ok.then_some(value)
}

fn sidekick(shared: &Arc<Shared>, body: &Value, action: &str) -> Response {
    let mut line = vec!["sidekick".to_owned()];
    let (kind, title) = if action == "pair" {
        let reader = match reader_named(&shared.machine, text(body, "reader"), false) {
            Ok(name) => name,
            Err(refusal) => return refusal,
        };
        line.extend(["init".to_owned(), "--reader".to_owned(), reader]);
        (Kind::Send, "Pairing Sidekick")
    } else {
        let title = match action {
            "run" => "Starting Sidekick",
            "test" => "Sending a test question",
            "stop" => "Stopping Sidekick",
            _ => return bad("Unknown Sidekick action."),
        };
        line.push(action.to_owned());
        (Kind::Computer, title)
    };
    start_command(shared, kind, title, None, line, None, || {})
}

/// `POST /api/helper`: starts, stops or sets up a helper that runs on this
/// computer for an app, `{what, action, ...}`.
///
/// - Birds: `listen` with `source`, `stop`.
/// - Sync: `setup` with `folder` and `which` (vault, frame, books or out),
///   `run`, `stop`, `pause`, `resume`.
/// - Music Stand: `models`, with `band` for the band model too, and
///   `remove-models`.
/// - Paperterm: `pair`, which pairs the reader with this computer over
///   Wi-Fi, and `stop`, which ends a stream left running on the port. The
///   window opens the terminal that shares a session itself, because that
///   is a window of the owner's and not a job of the server's.
pub fn helper(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let words = |list: &[&str]| {
        list.iter()
            .map(|word| (*word).to_owned())
            .collect::<Vec<String>>()
    };
    let to_reader = |line: &mut Vec<String>| -> Result<(), Response> {
        let reader = reader_named(&shared.machine, text(&body, "reader"), false)?;
        line.extend(["--reader".to_owned(), reader]);
        Ok(())
    };
    let (kind, title, line) = match (
        text(&body, "what").unwrap_or_default(),
        text(&body, "action").unwrap_or_default(),
    ) {
        ("sidekick", action) => return sidekick(shared, &body, action),
        ("birds", "listen") => {
            let Some(source) = text(&body, "source").and_then(station) else {
                return bad("Enter the station's address, such as http://localhost:8080.");
            };
            let mut line = words(&["birds", "listen", "--source", source]);
            if let Err(refusal) = to_reader(&mut line) {
                return refusal;
            }
            (Kind::Send, "Starting the Birds listener", line)
        }
        ("birds", "stop") => (
            Kind::Computer,
            "Stopping the Birds listener",
            words(&["birds", "stop"]),
        ),
        ("sync", "setup") => {
            let folder = match owner_folder(text(&body, "folder").unwrap_or_default()) {
                Ok(folder) => folder,
                Err(refusal) => return refusal,
            };
            let Some(which) = ["vault", "frame", "books", "out"]
                .into_iter()
                .find(|which| Some(*which) == text(&body, "which"))
            else {
                return bad("Choose which of the reader's folders to keep in step.");
            };
            let mut line = vec![
                "sync".to_owned(),
                "setup".to_owned(),
                folder.display().to_string(),
                "--folder".to_owned(),
                which.to_owned(),
            ];
            if let Err(refusal) = to_reader(&mut line) {
                return refusal;
            }
            (Kind::Send, "Setting up Sync", line)
        }
        // Over Wi-Fi to a saved reader. Restore and repair each back the
        // reader up before changing anything, and the window asked first.
        ("reader", action @ ("backup" | "restore" | "repair")) => {
            let (title, mut line) = match action {
                "backup" => ("Backing up", words(&["backup"])),
                "restore" => (
                    "Restoring the newest backup",
                    words(&["restore", "--yes", "--non-interactive"]),
                ),
                _ => (
                    "Repairing",
                    words(&["repair", "--yes", "--non-interactive"]),
                ),
            };
            if let Err(refusal) = to_reader(&mut line) {
                return refusal;
            }
            (Kind::Send, title, line)
        }
        ("sync", action @ ("run" | "stop" | "pause" | "resume")) => {
            let title = match action {
                "run" => "Starting Sync",
                "stop" => "Stopping Sync",
                "pause" => "Pausing Sync",
                _ => "Resuming Sync",
            };
            (Kind::Computer, title, words(&["sync", action]))
        }
        ("musicstand", "models") => {
            let band = body.get("band").and_then(Value::as_bool) == Some(true);
            let mut line = words(&["musicstand", "models", "install"]);
            if band {
                line.push("--band".to_owned());
            }
            (Kind::Computer, "Installing Music Stand's models", line)
        }
        ("paperterm", action) => return paperterm(shared, &body, action),
        ("musicstand", "remove-models") => (
            Kind::Computer,
            "Removing Music Stand's models",
            words(&["musicstand", "models", "remove"]),
        ),
        _ => return bad("The window cannot do that."),
    };
    start_command(shared, kind, title, None, line, None, || {})
}

/// Paperterm's helpers: `pair` pairs the reader with this computer, which
/// goes to the reader over Wi-Fi, and `stop` ends a stream left running on
/// this computer's port.
fn paperterm(shared: &Arc<Shared>, body: &Value, action: &str) -> Response {
    let words = |list: &[&str]| {
        list.iter()
            .map(|word| (*word).to_owned())
            .collect::<Vec<String>>()
    };
    let (kind, title, line) = match action {
        "pair" => {
            let reader = match reader_named(&shared.machine, text(body, "reader"), false) {
                Ok(name) => name,
                Err(refusal) => return refusal,
            };
            (
                Kind::Send,
                "Pairing Paperterm",
                words(&["stream", "init", "--reader", &reader]),
            )
        }
        "stop" => (
            Kind::Computer,
            "Stopping the stream",
            words(&["stream", "stop"]),
        ),
        _ => return bad("The window cannot do that."),
    };
    start_command(shared, kind, title, None, line, None, || {})
}

/// A score's title as the page gives it: the name of the folder its pages
/// go in, so one line with nothing a folder name cannot hold.
fn score_title(value: &str) -> Option<&str> {
    album_name(value).filter(|title| !title.starts_with('.') && !title.contains(['/', '\\', ':']))
}

/// The command line that makes a score from the recording in `drop`, into
/// a folder named after the title inside the empty drop folder `into`.
fn score_line(scratch: &Path, body: &Value) -> Result<(Vec<String>, PathBuf), &'static str> {
    let Some((recording, entries)) = dropped(scratch, text(body, "drop")) else {
        return Err("Record or choose the music again.");
    };
    let [file] = entries.as_slice() else {
        return Err("Choose one recording at a time.");
    };
    let into = text(body, "into")
        .and_then(|name| drop_folder(scratch, name))
        .filter(|folder| fs::read_dir(folder).is_ok_and(|mut entries| entries.next().is_none()))
        .ok_or("Make the score again.")?;
    let title = text(body, "title")
        .and_then(score_title)
        .ok_or("A title is one line of up to 60 characters, without slashes or colons.")?;
    let mut line = vec![
        "musicstand".to_owned(),
        "score".to_owned(),
        file.clone(),
        "--title".to_owned(),
        title.to_owned(),
        "--out".to_owned(),
        into.join(title).display().to_string(),
        "--json".to_owned(),
    ];
    if body.get("band").and_then(Value::as_bool) == Some(true) {
        line.push("--band".to_owned());
    }
    if let Some(part) = text(body, "part").filter(|part| *part != "all") {
        line.extend([
            "--part".to_owned(),
            album_name(part)
                .ok_or("Choose a part the score heard.")?
                .to_owned(),
        ]);
    }
    Ok((line, recording))
}

/// `POST /api/musicstand/score`: makes a score from a recording, as a job.
///
/// `{drop, into, title, band, part}`. The recording is the one file in the
/// drop folder `drop`, which goes once the job ends. The pages go into a
/// folder named after the title in `into`, a second, empty drop folder, so
/// that the window can show them and then send `into` with a push.
pub fn score(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let (line, recording) = match score_line(&shared.machine.scratch, &body) {
        Ok(found) => found,
        Err(why) => return bad(why),
    };
    start_command(
        shared,
        Kind::Computer,
        "Making the score",
        None,
        line,
        None,
        move || {
            let _ = fs::remove_dir_all(recording);
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_browser_selection_keeps_page_names_and_plans_the_same_replacement() {
        let scratch = fresh_folder(&std::env::temp_dir(), "score-selection");
        let folder = scratch.join("drop-example");
        fs::create_dir_all(&folder).unwrap();
        let files = b"[[\"2.jpg\",3],[\"1.png\",4],[\"Other.pdf\",2]]\nabc1234%%";
        let source = files.as_slice().take(files.len() as u64);
        save_selection(source, &folder, "musicstand", Some("Page images")).unwrap();
        let pages = folder.join("Page images");
        assert_eq!(fs::read(pages.join("1.png")).unwrap(), b"1234");
        assert_eq!(fs::read(pages.join("2.jpg")).unwrap(), b"abc");
        assert_eq!(fs::read(pages.join("Other.pdf")).unwrap(), b"%%");
        for (plan, verb) in [(true, "plan"), (false, "push")] {
            let body =
                json!({"app":"musicstand", "drop":"drop-example","plan":plan,"replace":true});
            let (_, line, cleanup) = push_line(&scratch, &body).unwrap();
            assert_eq!(
                line,
                ["musicstand", verb, pages.to_str().unwrap(), "--replace"]
            );
            assert_eq!(cleanup.as_deref(), Some(folder.as_path()));
        }
        fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    fn incomplete_or_unsafe_selections_cannot_be_sent() {
        let folder = fresh_folder(&std::env::temp_dir(), "file-selection");
        fs::create_dir(&folder).unwrap();
        for payload in [
            "[]\n",
            "[[\"../a.png\",1]]\na",
            "[[\"x.pdf\",1]]\na",
            "[[\"a.png\",0]]\n",
            "[[\"a.png\",2]]\na",
            "[[\"a.png\",1]]\naa",
            "[[\"a.png\",18446744073709551615]]\n",
            "[[\"a.png\",1],[\"a.png\",1]]\nab",
        ] {
            let source = payload.as_bytes().take(payload.len() as u64);
            assert!(
                save_selection(source, &folder, "frame", None).is_err(),
                "{payload}"
            );
        }
        let file = b"[[\"b.png\",2]]\na";
        let source = file.as_slice().take(file.len() as u64 + 1);
        assert!(save_selection(source, &folder, "frame", None).is_err());
        let source = file.as_slice().take(file.len() as u64 + 1);
        assert!(save_selection(source, &folder, "musicstand", Some("../up")).is_err());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn generated_scores_accept_only_the_finished_page_set() {
        let folder = fresh_folder(&std::env::temp_dir(), "generated-score");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("Piece.musicxml"), b"xml").unwrap();
        assert!(generated_score(&folder).is_err());
        fs::write(folder.join("page-01.png"), b"image").unwrap();
        assert!(generated_score(&folder).is_ok());
        fs::write(folder.join("other.jpg"), b"other").unwrap();
        assert!(generated_score(&folder).is_err());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn vault_exclusions_stay_separate_arguments_for_plan_and_send() {
        for verb in ["plan", "push"] {
            let line = vault_line(
                Path::new("Notes"),
                verb,
                &json!({"exclude":["Private notes","Old"]}),
            )
            .unwrap();
            assert_eq!(
                line,
                [
                    "vault",
                    verb,
                    "Notes",
                    "--exclude",
                    "Private notes",
                    "--exclude",
                    "Old"
                ]
            );
        }
        for invalid in [json!([40]), json!("Private"), json!(["--replace"])] {
            assert!(vault_line(Path::new("Notes"), "plan", &json!({"exclude":invalid})).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn browser_batch_is_one_cli_job_per_reader_and_rejects_partial_uploads() {
        use super::super::server::Limits;
        use super::super::testing::{make_desk, quick, Running};
        let (machine, desk) = make_desk("browser-batch");
        let path = desk.root.join("config/readers");
        let mut store = crate::readers::Store::load(&path).unwrap();
        store.name("N365A1B2C3D4E", "192.168.1.23", "kobo").unwrap();
        store.save(&path).unwrap();
        let running = Running::start(machine, Limits::default(), quick());
        let page = running.open();
        let route = "/api/app/file?app=frame&reader=kobo&batch=1&fit=pad&album=April&replace=1";
        assert_eq!(page.post_bytes(route, b"[[\"x.jpg\",9]]\nx").status, 400);
        assert!(desk.commands().is_empty());
        let bytes = b"[[\"x.jpg\",2],[\"y.png\",1]]\nxyz";
        for flag in ["1", "0"] {
            let reply = page.post_bytes(&format!("{route}&plan={flag}"), bytes);
            assert_eq!(reply.status, 200, "{}", reply.body);
            assert_eq!(
                page.finished(reply.json()["job"].as_u64().unwrap())["ok"],
                true
            );
        }
        let commands = desk.commands();
        assert_eq!(commands.len(), 2);
        assert!(commands[0].starts_with("frame plan "));
        assert!(commands[1].starts_with("frame push "));
        assert!(commands
            .iter()
            .all(|cmd| cmd.ends_with("--fit pad --album April --replace --reader kobo")));
        let route = "/api/app/file?app=wallpaper&reader=kobo&batch=1";
        let reply = page.post_bytes(route, bytes);
        assert_eq!(reply.status, 200, "{}", reply.body);
        assert_eq!(
            page.finished(reply.json()["job"].as_u64().unwrap())["ok"],
            true
        );
        let commands = desk.commands();
        assert_eq!(commands.len(), 3);
        assert!(commands[2].starts_with("wallpaper add "));
        assert!(commands[2].contains("/x.jpg "));
        assert!(commands[2].ends_with("/y.png --reader kobo"));
    }

    #[test]
    fn a_push_from_the_frame_panel_replaces_only_when_the_owner_ticked_replace() {
        let scratch = std::env::temp_dir().join(format!("push-line-{}", std::process::id()));
        let folder = scratch.join("drop-photos");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("harbour.jpg"), b"jpeg").unwrap();
        let line = |body: Value| {
            push_line(&scratch, &body)
                .map(|(_, line, _)| line)
                .unwrap_or_default()
        };
        let adding = [
            json!({ "app": "frame", "drop": "drop-photos", "album": "11 December 2026", "fit": "crop" }),
            json!({ "app": "frame", "drop": "drop-photos", "replace": false }),
            json!({ "app": "frame", "drop": "drop-photos", "replace": "true" }),
        ];
        for body in adding {
            let words = line(body.clone());
            assert_eq!(words.first().map(String::as_str), Some("frame"), "{body}");
            assert!(
                !words
                    .iter()
                    .any(|word| word == "--replace" || word == "--delete"),
                "{body}"
            );
        }
        let replacing = line(json!({ "app": "frame", "drop": "drop-photos", "replace": true }));
        assert_eq!(replacing.last().map(String::as_str), Some("--replace"));
        fs::remove_dir_all(&scratch).unwrap();
    }

    #[test]
    fn a_change_is_only_ever_a_fixed_command_with_a_checked_value() {
        let line =
            |what: &str, value: &str| change_line(what, value).map(|(line, _)| line.join(" "));
        assert_eq!(line("sleep.stay", "true").unwrap(), "sleep stay on");
        assert_eq!(line("sleep.after", "30").unwrap(), "sleep after 30");
        assert!(line("sleep.after", "7").is_err());
        for mode in ["light", "dark", "auto"] {
            assert_eq!(
                line("sleep.appearance", mode).unwrap(),
                format!("appearance {mode}")
            );
            assert_eq!(change_line("sleep.appearance", mode).unwrap().1, "sleep");
        }
        assert!(line("sleep.appearance", "unknown").is_err());
        assert_eq!(
            line("wallpaper.edition", "IN:top,science").unwrap(),
            "wallpaper edition IN:top,science"
        );
        assert!(line("wallpaper.edition", "IN:top,--sim").is_err());
        assert_eq!(line("wallpaper.logo", "top").unwrap(), "wallpaper logo top");
        assert_eq!(
            line("wallpaper.location", "-33.86,151.21,Sydney").unwrap(),
            "wallpaper location -33.86,151.21,Sydney"
        );
        assert!(line("wallpaper.location", "200,400,Nowhere").is_err());
        assert!(line("wallpaper.highlight", "--sim").is_err());
        assert!(line("wallpaper.highlight", &"x".repeat(121)).is_err());
        assert_eq!(
            line("wallpaper.highlight", "My favourite line").unwrap(),
            "wallpaper highlight My favourite line"
        );
        for key in [
            "wallpaper.highlight",
            "wallpaper.location",
            "wallpaper.agenda",
        ] {
            assert!(line(key, "clear").is_ok());
        }
        assert!(line("wallpaper.agenda", "/tmp/events.tsv").is_err());
        assert_eq!(
            line("wallpaper.choose", "picture-harbour.jpg").unwrap(),
            "wallpaper choose picture-harbour.jpg"
        );
        assert_eq!(
            line("frame.rm", "photo-a,photo-b").unwrap(),
            "frame rm photo-a photo-b"
        );
        assert!(line("frame.rm", "photo-a,--sim").is_err());
        assert!(line("musicstand.rm", "a,b").is_err());
        for hostile in ["--sim", "../x", "a b", ".hidden", ""] {
            assert!(line("wallpaper.choose", hostile).is_err(), "{hostile}");
            assert!(line("frame.rm", hostile).is_err(), "{hostile}");
        }
        assert_eq!(
            line("updates.channel", "beta").unwrap(),
            "updates channel beta"
        );
        assert_eq!(line("updates.apps", "off").unwrap(), "updates apps off");
        // One thing to ask, so it takes no value and refuses one.
        assert_eq!(line("updates.now", "").unwrap(), "updates now");
        assert!(line("updates.now", "--volume").is_err());
        assert_eq!(
            line("timezone.set", "Asia/Calcutta").unwrap(),
            "timezone set Asia/Kolkata"
        );
        assert!(line("timezone.set", "Atlantis/Nowhere").is_err());
        assert!(line("shell", "rm -rf").is_err());
    }

    #[test]
    fn each_change_is_answered_by_the_question_about_the_same_thing() {
        assert_eq!(change_line("wallpaper.border", "on").unwrap().1, "sleep");
        assert_eq!(change_line("vault.rm", "abc").unwrap().1, "vault");
        assert_eq!(change_line("timezone.clear", "").unwrap().1, "timezone");
        for (what, value) in [
            ("sleep.stay", "on"),
            ("updates.cobalt", "on"),
            ("frame.rm", "a1"),
            ("musicstand.rm", "a1"),
        ] {
            let answer = change_line(what, value).unwrap().1;
            assert!(QUESTIONS.iter().any(|question| question.name == answer));
        }
    }

    #[test]
    fn questions_name_the_reader_only_when_they_are_about_one() {
        let apps = QUESTIONS
            .iter()
            .find(|question| question.name == "apps")
            .unwrap();
        assert_eq!(
            question_line(apps, Some("Clara")).join(" "),
            "apps installed --json --reader Clara"
        );
        let birds = QUESTIONS
            .iter()
            .find(|question| question.name == "birds")
            .unwrap();
        assert_eq!(
            question_line(birds, Some("Clara")).join(" "),
            "birds status --json"
        );
    }

    #[test]
    fn paperterm_is_asked_about_this_computer_and_not_the_reader() {
        let paperterm = QUESTIONS
            .iter()
            .find(|question| question.name == "paperterm")
            .unwrap();
        assert_eq!(
            question_line(paperterm, Some("Clara")).join(" "),
            "stream status --json"
        );
    }

    #[test]
    fn a_station_is_plain_http_and_one_word() {
        assert_eq!(
            station("http://localhost:8080/"),
            Some("http://localhost:8080")
        );
        assert_eq!(station("https://x"), None);
        assert_eq!(station("http://a b"), None);
        assert_eq!(station("http://-x"), None);
    }

    #[test]
    fn only_a_folder_inside_home_may_be_named() {
        assert!(owner_folder("relative/path").is_err());
        assert!(owner_folder("/").is_err());
        assert!(owner_folder("/etc").is_err());
        if let Some(home) = kobo_abi::home_directory() {
            assert!(owner_folder(&home.display().to_string()).is_err());
        }
    }

    #[test]
    fn a_score_is_made_from_one_recording_into_an_empty_folder_under_a_plain_title() {
        let scratch = std::env::temp_dir().join(format!("kobo-score-test-{}", std::process::id()));
        let recording = fresh_folder(&scratch, "drop");
        let into = fresh_folder(&scratch, "drop");
        fs::create_dir_all(&recording).unwrap();
        fs::create_dir_all(&into).unwrap();
        fs::write(recording.join("take.wav"), b"RIFF").unwrap();
        let name = |folder: &Path| folder.file_name().unwrap().to_string_lossy().into_owned();
        let body = |title: &str, part: &str| json!({"drop": name(&recording), "into": name(&into), "title": title, "band": true, "part": part});
        let (line, _) = score_line(&scratch, &body("Air on G", "melody")).expect("made");
        assert_eq!(&line[..2], ["musicstand", "score"]);
        assert!(line.contains(&"--band".to_owned()) && line.contains(&"melody".to_owned()));
        // Compared as a path, so the separator is whatever the system uses.
        assert!(line
            .iter()
            .any(|word| Path::new(word).ends_with("Air on G")));
        let (all, _) = score_line(&scratch, &body("Air", "all")).expect("made");
        assert!(!all.contains(&"--part".to_owned()));
        for hostile in ["../x", "a/b", ".hidden", "--out", ""] {
            assert!(
                score_line(&scratch, &body(hostile, "all")).is_err(),
                "{hostile}"
            );
        }
        fs::write(into.join("left"), b"").unwrap();
        assert!(score_line(&scratch, &body("Air", "all")).is_err());
        let _ = fs::remove_dir_all(&scratch);
    }

    #[test]
    fn a_drop_folder_is_only_one_the_server_made() {
        let scratch = std::env::temp_dir().join(format!("kobo-drop-test-{}", std::process::id()));
        let made = fresh_folder(&scratch, "drop");
        fs::create_dir_all(&made).unwrap();
        let name = made.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(drop_folder(&scratch, &name), Some(made));
        assert_eq!(drop_folder(&scratch, "../drop-x"), None);
        assert_eq!(drop_folder(&scratch, "picture-1"), None);
        assert_eq!(drop_folder(&scratch, "drop-missing"), None);
        let _ = fs::remove_dir_all(&scratch);
    }
}
