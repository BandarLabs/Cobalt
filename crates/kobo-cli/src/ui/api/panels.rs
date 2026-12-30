//! Browser app panels. Only fixed operations get a command line. File inputs
//! are single-use uploads, folders must be under home and outputs must be new.
use super::{
    bad, companions, failed, json, keep, receive, start_command, take, text, with_input, Arc, Kind,
    Path, PathBuf, Request, Response, Shared, Value,
};

pub(super) fn commands(_: &Arc<Shared>, _: &mut Request<'_>) -> Response {
    Response::ok(&json!({"reference":crate::COMMAND_REFERENCE}))
}

pub(super) fn accounts(_: &Arc<Shared>, _: &mut Request<'_>) -> Response {
    let mut list: Vec<_> = crate::account::ACCOUNTS
        .iter()
        .map(|account| {
            let form = account.form();
            json!({"id":account.app,"title":account.title,"service":form.service,
            "server":form.asks_server,"example":form.server_example,
            "username":form.asks_username,"hint":form.hint})
        })
        .collect();
    list.push(
        json!({"id":"readlater","title":"Read Later","service":"Wallabag","server":true,
        "example":"https://app.wallabag.it","username":true,"client":true,
        "hint":"Create an API client in Wallabag settings, under API clients management."}),
    );
    Response::ok(&json!({"accounts":list}))
}

fn reader(shared: &Shared, body: &Value) -> Result<String, Response> {
    let name = text(body, "reader")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad("Choose a saved reader."))?;
    super::reader_named(&shared.machine, Some(name), false)
}

fn word<'a>(body: &'a Value, key: &str) -> Result<&'a str, Response> {
    text(body, key)
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 256
                && !s.starts_with('-')
                && !s.chars().any(char::is_control)
        })
        .ok_or_else(|| bad(&format!("Enter a valid {key}.")))
}

pub(super) fn wallabag(shared: &Arc<Shared>, body: &Value) -> Response {
    let prepare = || -> Result<_, Response> {
        let server = crate::readlater::checked_server(text(body, "server").unwrap_or_default())
            .map_err(|why| bad(&why))?;
        let input = json!([body["secret"], body["token"]]).to_string();
        crate::readlater::read_sign_in(input.as_bytes()).map_err(|why| bad(&why))?;
        let line = vec![
            "connect".into(),
            "readlater".into(),
            "--server".into(),
            server,
            "--client-id".into(),
            word(body, "client")?.into(),
            "--username".into(),
            word(body, "username")?.into(),
            "--stdin".into(),
            "--reader".into(),
            reader(shared, body)?,
        ];
        Ok(with_input(shared, "Connecting Wallabag", line, input))
    };
    prepare().unwrap_or_else(|response| response)
}

pub(super) fn deck(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let body = match request.json() {
        Ok(body) => body,
        Err(response) => return response,
    };
    if body["action"] == "push" {
        let name = match reader(shared, &body) {
            Ok(name) => name,
            Err(response) => return response,
        };
        return start_command(
            shared,
            Kind::Send,
            "Sending Deck layout",
            None,
            vec!["deck".into(), "push".into(), "--reader".into(), name],
            None,
            || {},
        );
    }
    let project = if body["preset"] == "build" {
        match companions::owner_folder(text(&body, "folder").unwrap_or_default()) {
            Ok(path) => Some(path),
            Err(response) => return response,
        }
    } else {
        None
    };
    if body["action"] == "preset" {
        let Some(preset) = text(&body, "preset").filter(|name| crate::deck::is_preset(name)) else {
            return bad("Choose a Deck preset.");
        };
        return start_command(
            shared,
            Kind::Computer,
            "Adding Deck page",
            None,
            vec![
                "deck".into(),
                "add-page".into(),
                "--preset".into(),
                preset.into(),
            ],
            project,
            || {},
        );
    }
    match crate::deck::edit(&body) {
        Ok(value) => Response::ok(&value),
        Err(why) => bad(&why),
    }
}

pub(super) fn file(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    let machine = &shared.machine;
    let Ok(_receiving) = machine.receiving.lock() else {
        return failed("Another file is still arriving.");
    };
    let (upload, _) = match receive(machine, request) {
        Ok(received) => received,
        Err(response) => return response,
    };
    let id = upload.id;
    keep(machine, upload);
    Response::ok(&json!({"upload":id}))
}

// Separate the list of actions from their argument validation. The browser
// supplies only the id, never the executable, flags or working directory.
struct Action {
    command: &'static str,
    remote: bool,
    files: &'static str,
    options: &'static str,
}

fn action(id: &str) -> Option<Action> {
    let (command, remote, files, options) = match id {
        "check-dictionary" => ("dict check", false, "tsv,zip", ""),
        "convert-pdf" => ("convert", false, "pdf", "out-epub"),
        "save-article" => ("clip", false, "", "address out-epub"),
        "save-page" => ("clip", false, "html,htm", "source-url out-epub"),
        "version-full" => ("version --full", false, "", ""),
        "pair-tailnet" => ("sidekick init --tailnet", true, "", ""),
        "keeper-status" => ("sidekick background status", false, "", ""),
        "keeper-on" => ("sidekick background on", false, "", ""),
        "keeper-off" => ("sidekick background off", false, "", ""),
        "browse-on" => ("sidekick browser on", true, "", ""),
        "browse-off" => ("sidekick browser off", false, "", ""),
        "claude" => ("sidekick setup claude", false, "", ""),
        "codex" => ("sidekick setup codex", false, "", ""),
        "feed-check" => ("feeds check", false, "opml,xml", ""),
        "feed-send" => ("feeds push", true, "opml,xml", ""),
        "story-check" => ("parser inspect", false, "z3,z5,z8,zcode", ""),
        "story-send" => ("parser push", true, "z3,z5,z8,zcode", "replace"),
        "comic-check" => ("panels inspect", false, "cbz", ""),
        "comic-preview" => ("panels preview", false, "cbz", "out"),
        "comic-send" => ("panels push", true, "cbz", "replace"),
        "puzzle-preview" => ("nonograms preview", false, "jpg,jpeg,png", ""),
        "puzzle-send" => ("nonograms push", true, "jpg,jpeg,png", "puzzle replace"),
        "pattern-check" => ("needles preview", false, "pdf,md,txt", "pattern"),
        "pattern-prepare" => ("needles prepare", false, "pdf,md,txt", "pattern out-md"),
        "pattern-send" => ("needles push", true, "pdf,md,txt", "pattern replace"),
        "converter-status" => ("needles converter status", false, "", ""),
        "converter-install" => ("needles converter install", false, "", ""),
        "pack-list" => ("fieldbook ls", true, "", ""),
        "pack-check" => ("fieldbook inspect", false, "json", ""),
        "pack-folder-check" => ("fieldbook inspect", false, "", "folder"),
        "pack-folder-send" => ("fieldbook push", true, "", "folder replace"),
        "wallpaper-agenda" => ("wallpaper agenda", true, "tsv,txt", ""),
        "pack-send" => ("fieldbook push", true, "json", "replace"),
        "pack-new" => ("fieldbook new", false, "csv", "title region out-json"),
        "pack-photos" => ("fieldbook photos", false, "json", "out"),
        "pack-export" => ("fieldbook export", true, "", "out-csv"),
        "frame-preview" => ("frame preview", false, "", "folder out"),
        "frame-restore" => ("frame restore", true, "", ""),
        "vault-preview" => ("vault preview", false, "md,txt", ""),
        "stash-preview" => ("stash sync --dry-run", true, "", "folder"),
        "stash-sync" => ("stash sync", true, "", "folder"),
        "stash-push" => ("stash push", true, "", "folder"),
        "vault-ingest" => ("vault ingest", true, "", "folder"),
        "mirror-on" => ("mirror on", false, "", ""),
        "mirror-off" => ("mirror off", false, "", ""),
        "mirror-hold" => ("mirror hold", false, "", ""),
        "mirror-follow" => ("mirror follow", false, "", ""),
        "mirror-status" => ("mirror status", false, "", ""),
        "mirror-list" => ("mirror never", false, "", ""),
        "mirror-never" => ("mirror never", false, "", "application"),
        "mirror-allow" => ("mirror allow", false, "", "application"),
        "mirror-ocr" => ("mirror ocr", false, "", ""),
        "mirror-ocr-get" => ("mirror ocr get", false, "", ""),
        "mirror-ocr-remove" => ("mirror ocr remove", false, "", ""),
        "mirror-page" => ("mirror show", false, "", "address"),
        "mirror-file" => (
            "mirror show",
            false,
            "epub,pdf,docx,odt,html,htm,md,txt,png,jpg,jpeg",
            "",
        ),
        "mirror-clear" => ("mirror clear", false, "", ""),
        "sync-plan" => ("sync plan", false, "", ""),
        "publish-frame" => ("sync publish --folder frame", false, "", ""),
        "publish-vault" => ("sync publish --folder vault", false, "", ""),
        "bird-send" => ("birds push", true, "json jpg,jpeg,png", ""),
        "music-score" => (
            "musicstand score",
            false,
            "wav,mp3,aif,aiff,m4a,flac,ogg,aac,caf,mid,midi",
            "title band part tempo out",
        ),
        "cards-stage" => ("flashcards stage", false, "cobfc", ""),
        "cards-reviews" => ("flashcards export-review-log", false, "", ""),
        "cards-status" => ("flashcards status", false, "", ""),
        "cards-check" => ("flashcards verify", false, "cobfc", ""),
        "cards-preview" => ("flashcards preview", false, "cobfc", "out-html card"),
        "cards-merge" => ("flashcards import", false, "apkg cobfc", "merge-copy"),
        "cards-formats" => ("flashcards formats", false, "", ""),
        "cards-send" => ("flashcards push", true, "cobfc", ""),
        "cards-import" => ("flashcards import", false, "apkg", "merge"),
        "cards-replace" => ("flashcards import", false, "colpkg", "collection"),
        "receive" => ("export", true, "", "source out"),
        "trust-set" => ("trust set", true, "pem,crt", ""),
        "trust-list" => ("trust list", true, "", ""),
        "trust-remove" => ("trust remove", true, "", "name"),
        "key-list" => ("secret list", true, "", ""),
        "key-remove" => ("secret remove", true, "", "name"),
        "key-set" => ("secret set", true, "", "name"),
        _ => return None,
    };
    Some(Action {
        command,
        remote,
        files,
        options,
    })
}

fn name(body: &Value) -> Result<&str, Response> {
    let name = word(body, "name")?;
    if !crate::valid_secret_name(name) {
        return Err(bad("Use up to 64 letters, digits, underscores or dashes."));
    }
    Ok(name)
}

fn destination(body: &Value, suffix: &str) -> Result<String, Response> {
    let path = Path::new(text(body, "output").unwrap_or_default());
    let parent =
        companions::owner_folder(path.parent().and_then(Path::to_str).unwrap_or_default())?;
    let refuse = || bad("Choose a new output name in a folder under your home folder.");
    let file = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(refuse)?;
    if file.starts_with('.')
        || file.contains(':')
        || file.chars().any(char::is_control)
        || (!suffix.is_empty() && !file.ends_with(suffix))
    {
        return Err(refuse());
    }
    let output = parent.join(file);
    if std::fs::symlink_metadata(&output).is_ok() {
        return Err(bad("That output already exists. Choose a new name."));
    }
    Ok(output.display().to_string())
}

fn collection_output(line: &mut Vec<String>, body: &Value, mode: &str) -> Result<(), Response> {
    // The helper takes the original collection after the new output.
    // Both inputs are single-use uploads and only the output is writable.
    let existing = if mode == "merge-copy" {
        Some(
            line.pop()
                .ok_or_else(|| bad("Choose an existing collection."))?,
        )
    } else {
        None
    };
    let flag = if mode == "collection" {
        "--replace"
    } else {
        "--merge"
    };
    line.extend([flag.into(), destination(body, ".cobfc")?]);
    if let Some(input) = existing {
        line.extend(["--merge-into".into(), input]);
    }
    Ok(())
}

fn options(line: &mut Vec<String>, body: &Value, spec: &str) -> Result<(), Response> {
    for option in spec.split_whitespace() {
        match option {
            "folder" => line.push(
                companions::owner_folder(text(body, "folder").unwrap_or_default())?
                    .display()
                    .to_string(),
            ),
            "name" => line.push(name(body)?.into()),
            "application" => {
                let application = word(body, "application")?;
                if application.contains(['/', '\\', ':']) {
                    return Err(bad("Enter an app name without a folder path."));
                }
                line.push(application.into());
            }
            // Anything else would be read as the name of a file here.
            "source-url" => {
                line.push("--url".into());
                options(line, body, "address")?;
            }
            "address" => {
                let address = word(body, "address")?.trim();
                if !address.starts_with("https://") && !address.starts_with("http://") {
                    return Err(bad("Enter a web address that begins with https://."));
                }
                line.push(address.into());
            }
            "replace" | "band" => {
                if body[option] == true {
                    line.push(format!("--{option}"));
                }
            }
            "card" => {
                if !body[option].is_null() {
                    let number = body[option]
                        .as_u64()
                        .filter(|n| *n > 0 && u32::try_from(*n).is_ok())
                        .ok_or_else(|| bad("Choose a positive whole card number."))?;
                    line.extend(["--card".into(), number.to_string()]);
                }
            }
            "tempo" => {
                if !body[option].is_null() {
                    let bpm = body[option]
                        .as_f64()
                        .filter(|n| (30.0..=300.0).contains(n))
                        .ok_or_else(|| {
                            bad("Choose a tempo between 30 and 300 beats per minute.")
                        })?;
                    line.extend(["--tempo".into(), bpm.to_string()]);
                }
            }
            "pattern" => options(line, body, "caption section")?,
            "region" | "caption" | "section" | "part" | "title" => {
                if option == "title" || text(body, option).is_some_and(|s| !s.trim().is_empty()) {
                    let key = if option == "caption" { "title" } else { option };
                    line.extend([format!("--{key}"), word(body, option)?.into()]);
                }
            }
            "puzzle" => {
                let size = body["size"]
                    .as_u64()
                    .filter(|n| (5..=25).contains(n))
                    .ok_or_else(|| bad("Choose a size from 5 to 25."))?;
                line.extend([
                    "--name".into(),
                    word(body, "name")?.into(),
                    "--size".into(),
                    size.to_string(),
                ]);
            }
            "source" => {
                let app = word(body, "source")?;
                if !matches!(
                    app,
                    "books" | "chat" | "draft" | "habits" | "inkling" | "todo" | "verses"
                ) {
                    return Err(bad("Choose an app that exports files."));
                }
                line.extend(["--app".into(), app.into()]);
            }
            "merge" | "merge-copy" | "collection" => collection_output(line, body, option)?,
            "out" => line.extend(["--out".into(), destination(body, "")?]),
            _ => {
                let ext = option
                    .strip_prefix("out-")
                    .ok_or_else(|| bad("Unknown output type."))?;
                line.extend(["--out".into(), destination(body, &format!(".{ext}"))?]);
            }
        }
    }
    Ok(())
}

// Dropping the closure also cleans uploads if the job queue refuses a job.
#[derive(Default)]
struct Files(Vec<PathBuf>);
impl Drop for Files {
    fn drop(&mut self) {
        for folder in &self.0 {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

fn prepare(shared: &Arc<Shared>, body: &Value) -> Result<Response, Response> {
    let id = word(body, "action")?;
    let action = action(id).ok_or_else(|| bad("Unknown tool action."))?;
    let mut line: Vec<_> = action
        .command
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let mut files = Files::default();
    if id == "trust-set" {
        line.extend([name(body)?.into(), "--from".into()]);
    }
    for (index, extensions) in action.files.split_whitespace().enumerate() {
        let upload = take(&shared.machine, &json!({"upload":body["files"][index]}))?;
        let path = upload.folder.join(upload.name);
        files.0.push(upload.folder);
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        if !extensions
            .split(',')
            .any(|ext| ext.eq_ignore_ascii_case(extension))
        {
            return Err(bad("Choose a supported file for this tool."));
        }
        line.push(path.display().to_string());
    }
    if id == "puzzle-preview" {
        let output = files.0[0].join("preview");
        line.extend([
            "--out".into(),
            output.display().to_string(),
            "--json".into(),
        ]);
        let data = companions::run_json(&shared.machine.program, &line)?;
        return Ok(Response::ok(&data));
    }
    if matches!(id, "cards-reviews" | "cards-stage") {
        let mounted = super::named_reader(shared, text(body, "volume"))?;
        line.extend(["--kobo-root".into(), mounted.volume.display().to_string()]);
        if id == "cards-reviews" {
            line.push(destination(body, ".ndjson")?);
        }
        return Ok(start_command(
            shared,
            Kind::Reader,
            action.command,
            Some(&mounted.volume),
            line,
            None,
            move || drop(files),
        ));
    }
    options(&mut line, body, action.options)?;
    let kind = if action.remote {
        line.extend(["--reader".into(), reader(shared, body)?]);
        Kind::Send
    } else {
        Kind::Computer
    };
    if id == "key-set" {
        let value = text(body, "token")
            .filter(|s| {
                !s.trim().is_empty()
                    && s.len() <= super::MOST_TOKEN
                    && !s.chars().any(char::is_control)
            })
            .ok_or_else(|| bad("Enter a valid key."))?;
        line.insert(3, "--stdin".into());
        return Ok(with_input(shared, "Saving API key", line, value.into()));
    }
    Ok(start_command(
        shared,
        kind,
        action.command,
        None,
        line,
        None,
        move || drop(files),
    ))
}

pub(super) fn run(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    request
        .json()
        .and_then(|body| prepare(shared, &body))
        .unwrap_or_else(|response| response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_card_numbers_are_optional_and_start_at_one() {
        let mut line = Vec::new();
        assert!(options(&mut line, &json!({}), "card").is_ok());
        assert!(line.is_empty());
        for invalid in [
            json!(0),
            json!(-1),
            json!(1.5),
            json!("--replace"),
            json!(u64::MAX),
        ] {
            assert!(options(&mut line, &json!({"card":invalid}), "card").is_err());
        }
        assert!(options(&mut line, &json!({"card":2}), "card").is_ok());
        assert_eq!(line, ["--card", "2"]);
    }
}
