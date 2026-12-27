//! Owner-attended Music Stand shelf management: prepare scores on the host
//! and publish them over the already-paired SSH channel or into the simulator.

#[path = "musicstand_notation.rs"]
mod notation;
#[path = "musicstand_pdf.rs"]
mod pdf;
#[path = "musicstand_score.rs"]
mod score;
#[path = "musicstand_songs.rs"]
mod songs;

use kobo_music_host::{
    decode_page, digest, plan, ImportFailure, IncomingScore, Manifest, Music, Panel, Push, Score,
    MANIFEST, MAX_SCORES,
};
pub(crate) use songs::is_song;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

const ROOT: &str = "/mnt/onboard/.adds/cobalt/data/musicstand";
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_INPUT_BYTES: u64 = 256 * 1024 * 1024;
const USAGE: &str = concat!(
    "usage: kobo musicstand push FILE... ",
    crate::targets::target_choice!(),
    " [--replace]\n\
                     \x20      kobo musicstand plan FILE... ",
    crate::targets::target_choice!(),
    " [--replace]\n\
                     \x20      kobo musicstand ls ",
    crate::targets::target_choice!(),
    "\n\
                     \x20      kobo musicstand rm ID ",
    crate::targets::target_choice!(),
    "\n\
                     \x20      kobo musicstand init ",
    crate::targets::target_choice!(),
    "\n\
                     \x20      kobo musicstand score RECORDING|MIDI [--title TITLE] [--band] [--part PART] [--json]\n\
                     \x20      kobo musicstand models status|install [--band]|remove\n\
                     \n\
                     score hears the notes in a recording, or reads a MIDI file, and draws\n\
                     the score's pages into a folder to push; models installs what it needs.\n\
                     kobo musicstand score --help and kobo musicstand models --help say more.\n\
                     \n\
                     A score is a PDF, a PNG or JPEG page, or a folder. Each PDF in a\n\
                     folder becomes its own score; the page images directly in a\n\
                     folder become one score named after it. A push adds to the\n\
                     library. --replace replaces every score only when every\n\
                     score imports successfully, and leaves songs as they are.\n\
                     A song is a ChordPro file (.cho .crd .chopro .chordpro .pro) or a\n\
                     .txt file with the chords above the words. A .setlist file is a\n\
                     text file with one title on each line. From a folder, .txt and\n\
                     .pro files are left out; name them to send them. Songs need\n\
                     Music Stand 0.1.19 or later on the reader.\n\
                     A PDF is sent as it is and the reader draws its pages. That\n\
                     needs Music Stand 0.1.20 or later on the reader.\n",
    crate::targets::saved_reader_note!(),
    crate::app_sends::waits_note!(),
);
/// The first Music Stand that shows a PDF score.
const SHOWS_PDF: &str = "0.1.20";
/// The largest PDF sent as a score. The reader draws from the file each time
/// a page is turned to, and one core has to find its way through it.
const MAX_PDF: u64 = 32 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
enum Target {
    Device(String),
    Sim,
}

pub fn command(arguments: &[String]) -> Result<(), String> {
    match arguments.first().map(String::as_str) {
        Some("score") if arguments.len() == 1 || super::wants_help(&arguments[1..]) => {
            return super::print_command_help(score::SCORE_USAGE);
        }
        Some("models") if arguments.len() == 1 || super::wants_help(&arguments[1..]) => {
            return super::print_command_help(score::MODELS_USAGE);
        }
        Some("score") => return score::score_command(&arguments[1..]),
        Some("models") => return score::models_command(&arguments[1..]),
        _ => {}
    }
    if super::wants_help(arguments) {
        return super::print_command_help(USAGE);
    }
    match arguments.first().map(String::as_str) {
        Some("init") => init(&arguments[1..]),
        Some("push") => push(&arguments[1..], false),
        Some("plan") => push(&arguments[1..], true),
        Some("ls") => list(&arguments[1..]),
        Some("rm") => remove(&arguments[1..]),
        _ => Err(USAGE.to_owned()),
    }
}

fn parse_target(arguments: &[String]) -> Result<Target, String> {
    match arguments {
        [flag] if flag == "--sim" => Ok(Target::Sim),
        [flag, host] if super::is_device_flag(flag) => {
            if !super::valid_device_host(host) {
                return Err("device host contains unsupported characters".to_owned());
            }
            Ok(Target::Device(host.clone()))
        }
        _ => Err(USAGE.to_owned()),
    }
}

#[derive(Debug, Eq, PartialEq)]
struct PushOptions {
    inputs: Vec<String>,
    target: Target,
    replace: bool,
}

fn parse_push(arguments: &[String]) -> Result<PushOptions, String> {
    let mut inputs = Vec::new();
    let mut target = None;
    let mut replace = false;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--sim" => {
                if target.is_some() {
                    return Err(USAGE.to_owned());
                }
                target = Some(Target::Sim);
                index += 1;
            }
            flag if super::is_device_flag(flag) => {
                if target.is_some() {
                    return Err(USAGE.to_owned());
                }
                let host = arguments.get(index + 1).ok_or_else(|| USAGE.to_owned())?;
                if !super::valid_device_host(host) {
                    return Err("device host contains unsupported characters".to_owned());
                }
                target = Some(Target::Device(host.clone()));
                index += 2;
            }
            "--replace" => {
                replace = true;
                index += 1;
            }
            flag if flag.starts_with('-') => return Err(USAGE.to_owned()),
            input => {
                inputs.push(input.to_owned());
                index += 1;
            }
        }
    }
    let target = target.ok_or_else(|| USAGE.to_owned())?;
    if inputs.is_empty() {
        return Err(USAGE.to_owned());
    }
    Ok(PushOptions {
        inputs,
        target,
        replace,
    })
}

fn init(arguments: &[String]) -> Result<(), String> {
    match parse_target(arguments)? {
        Target::Device(host) => {
            let output = remote(
                &host,
                &format!(
                    "set -eu\nmkdir -p '{ROOT}'\nchmod 700 '{ROOT}'\nsync\nprintf 'Music Stand shelf ready; transfers use this owner-attended SSH connection.\\n'\n"
                ),
            )?;
            print!("{}", String::from_utf8_lossy(&output.stdout));
        }
        Target::Sim => {
            let root = sim_root();
            fs::create_dir_all(&root)
                .map_err(|error| format!("create Music Stand simulator shelf: {error}"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&root, fs::Permissions::from_mode(0o700))
                    .map_err(|error| format!("protect Music Stand simulator shelf: {error}"))?;
            }
            println!(
                "Music Stand shelf ready at {}; transfers stay on this computer.",
                root.display()
            );
        }
    }
    Ok(())
}

fn bounded_file(path: &Path) -> Result<Vec<u8>, String> {
    let size = fs::metadata(path)
        .map_err(|error| format!("read {}: {error}", path.display()))?
        .len();
    if size > MAX_INPUT_BYTES {
        return Err(format!(
            "{} is too large for Music Stand ({} byte limit)",
            path.display(),
            MAX_INPUT_BYTES
        ));
    }
    fs::read(path).map_err(|error| format!("read {}: {error}", path.display()))
}

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
}

/// The files directly in a folder, in name order.
fn folder_entries(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let mut paths = Vec::new();
    let error = |error| format!("read {}: {error}", folder.display());
    for entry in fs::read_dir(folder).map_err(error)? {
        let path = entry.map_err(error)?.path();
        if (is_image(&path) || is_pdf(&path)) && path.metadata().map_err(error)?.is_file() {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

/// One score's worth of input: a PDF, a single page image, or a folder whose
/// page images make one score together.
#[derive(Debug, Eq, PartialEq)]
enum Source {
    File(PathBuf),
    Pages(PathBuf),
}

/// What was named on the command line, told apart: the scores this computer
/// prepares, and the chord sheets and setlists that go as they are.
#[derive(Debug, Default, Eq, PartialEq)]
struct Inputs {
    scores: Vec<Source>,
    songs: Vec<PathBuf>,
}

/// Turns what was named on the command line into scores and songs.
///
/// A folder of page images has always been one score, and stays one. A
/// folder of PDFs is a folder of scores, which is how most people keep a
/// repertoire, so each PDF in it becomes its own; asking for them one push at
/// a time was the reason a library took an evening to fill.
fn inputs(named: &[String]) -> Result<Inputs, String> {
    let mut found = Inputs::default();
    for input in named {
        let path = PathBuf::from(input);
        if path.is_dir() {
            let entries = folder_entries(&path)?;
            let songs = songs::in_folder(&path)?;
            if entries.is_empty() && songs.is_empty() {
                return Err(format!(
                    "{input} contains no PDFs, page images or chord sheets"
                ));
            }
            found.scores.extend(
                entries
                    .iter()
                    .filter(|entry| is_pdf(entry))
                    .cloned()
                    .map(Source::File),
            );
            if entries.iter().any(|entry| is_image(entry)) {
                found.scores.push(Source::Pages(path));
            }
            found.songs.extend(songs);
        } else if !path.exists() {
            return Err(format!("{input} does not exist"));
        } else if is_song(&path) {
            found.songs.push(path);
        } else {
            found.scores.push(Source::File(path));
        }
    }
    if found == Inputs::default() {
        return Err(
            "nothing to send: name a PDF, a page image, a chord sheet, or a folder holding them"
                .to_owned(),
        );
    }
    Ok(found)
}

/// Whether every name is there and every chord sheet among them is one the
/// app takes, answered without a reader.
pub(crate) fn can_go(named: &[String]) -> Result<(), String> {
    songs::read(&inputs(named)?.songs).map(|_| ())
}

/// Refuses PDF scores for a Music Stand that would list them and then find no
/// pages to show.
fn shows_pdf(installed: Option<&str>) -> Result<(), String> {
    let numbers = |version: &str| -> Vec<u32> {
        version
            .split('.')
            .map(|part| part.parse().unwrap_or(0))
            .collect()
    };
    match installed {
        Some(version) if numbers(version) < numbers(SHOWS_PDF) => Err(format!(
            "Music Stand on this Kobo is {version}, which cannot show a PDF, so nothing was sent. \
             Update Music Stand from the App Store on your Kobo, or with kobo apps update \
             musicstand, then send the score again."
        )),
        _ => Ok(()),
    }
}

fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg"
            )
        })
}

fn image_files(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let mut paths = folder_entries(folder)?;
    paths.retain(|path| is_image(path));
    Ok(paths)
}

/// Reads one score: the PDF as it is, or the pictures of its pages. The page
/// images in a folder are one score in name order, and one image is a score
/// of one page.
fn offer(
    input: &Path,
    panel: Panel,
    folder_of_pages: bool,
) -> Result<IncomingScore, Vec<ImportFailure>> {
    let failed = |path: &Path, reason: String| ImportFailure {
        input: path.display().to_string(),
        reason,
    };
    let name = if folder_of_pages {
        input.file_name()
    } else {
        input.file_stem()
    };
    let title = name
        .and_then(|name| name.to_str())
        .map_or_else(|| "Untitled score".to_owned(), str::to_owned);
    let added = fs::metadata(input)
        .ok()
        .and_then(|metadata| metadata.modified().ok())
        .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |duration| duration.as_secs());
    if !input.is_dir() && is_pdf(input) {
        let bytes = whole_pdf(input).map_err(|reason| vec![failed(input, reason)])?;
        return Ok(IncomingScore {
            title,
            digest: digest(&bytes),
            added,
            music: Music::Pdf {
                pages: pdf::pages(&bytes).unwrap_or(0),
                bytes,
            },
        });
    }
    let page_paths = if input.is_dir() {
        image_files(input).map_err(|reason| vec![failed(input, reason)])?
    } else if is_image(input) {
        vec![input.to_path_buf()]
    } else {
        let reason = "not a PDF or a PNG/JPEG image".to_owned();
        return Err(vec![failed(input, reason)]);
    };
    let mut failures = Vec::new();
    let mut pages = Vec::new();
    let mut source_bytes = Vec::new();
    for path in &page_paths {
        // Read with the computer's limit, not the reader's: a 300 dpi scan is
        // past what the reader decodes, and was refused here although the
        // page that reaches the reader is scaled to fit.
        let page = bounded_file(path).and_then(|bytes| {
            source_bytes.extend_from_slice(&bytes);
            decode_page(&bytes, panel)
        });
        match page {
            Ok(page) => pages.push(page),
            Err(reason) => failures.push(failed(path, reason)),
        }
    }
    // A skipped page changes the music and the numbering of every later mark.
    if !failures.is_empty() {
        return Err(failures);
    }
    if pages.is_empty() {
        return Err(vec![failed(input, "no readable pages".to_owned())]);
    }
    Ok(IncomingScore {
        title,
        digest: digest(&source_bytes),
        added,
        music: Music::Pages(pages),
    })
}

/// The bytes of a PDF score, once it is known to be one and not too large.
fn whole_pdf(input: &Path) -> Result<Vec<u8>, String> {
    let bytes = bounded_file(input)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_PDF {
        return Err(format!(
            "larger than {} MB; split it into shorter scores",
            MAX_PDF / (1024 * 1024)
        ));
    }
    if !pdf::is_pdf(&bytes) {
        return Err("not a PDF, although it is named as one".to_owned());
    }
    Ok(bytes)
}

fn sim_root() -> PathBuf {
    kobo_sim::simulated_data_root("musicstand")
}

fn sim_panel() -> Panel {
    let profile = kobo_sim::selected_profile();
    Panel {
        width: profile.width,
        height: profile.height,
    }
}

fn read_local_manifest() -> Result<Manifest, String> {
    let path = sim_root().join(MANIFEST);
    match fs::read(&path) {
        Ok(bytes) => Manifest::decode(&bytes)
            .map_err(|error| format!("the simulator Music Stand manifest is invalid: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Manifest::default()),
        Err(error) => Err(format!("read Music Stand simulator shelf: {error}")),
    }
}

fn publish_local(push: &Push) -> Result<(), String> {
    let root = sim_root();
    fs::create_dir_all(&root)
        .map_err(|error| format!("create Music Stand simulator shelf: {error}"))?;
    for file in &push.files {
        let name = &file.name;
        let dest = root.join(name);
        let partial = root.join(format!(".{name}.writing"));
        fs::write(&partial, &file.bytes)
            .map_err(|error| format!("write Music Stand file {name}: {error}"))?;
        fs::rename(&partial, &dest)
            .map_err(|error| format!("publish Music Stand file {name}: {error}"))?;
    }
    let dest = root.join(MANIFEST);
    let partial = root.join(format!(".{MANIFEST}.writing"));
    fs::write(&partial, push.manifest.encode())
        .map_err(|error| format!("write Music Stand manifest: {error}"))?;
    fs::rename(&partial, &dest)
        .map_err(|error| format!("publish Music Stand manifest: {error}"))?;
    for name in push.removed.iter().flat_map(Score::files) {
        let _ = fs::remove_file(root.join(name));
    }
    Ok(())
}

fn print_plan(push: &Push, existing: &Manifest) {
    for score in &push.manifest.scores {
        let state = if existing.scores.iter().any(|old| old.id == score.id) {
            "keep"
        } else {
            "add"
        };
        println!("{state} {} · {} · {}", score.id, score.title, long(score));
    }
    for removed in &push.removed {
        println!("remove {} · {}", removed.id, removed.title);
    }
    for failure in &push.manifest.failures {
        println!("could not import {}: {}", failure.input, failure.reason);
    }
}

/// How long a score is: `1 page`, `6 pages`, or that it is a PDF when its
/// pages could not be counted here.
fn long(score: &Score) -> String {
    match score.pages {
        0 => "PDF".to_owned(),
        1 => "1 page".to_owned(),
        pages => format!("{pages} pages"),
    }
}

/// What the library holds after a push, so the command ends by naming what
/// the reader will show.
fn on_the_reader(manifest: &Manifest) -> String {
    let count = manifest.scores.len();
    let mut text = format!(
        "Now on the reader: {count} score{}.\n",
        if count == 1 { "" } else { "s" }
    );
    for score in &manifest.scores {
        let _ = writeln!(text, "  {} ({})", score.title, long(score));
    }
    text
}

fn push(arguments: &[String], plan_only: bool) -> Result<(), String> {
    let options = parse_push(arguments)?;
    let found = inputs(&options.inputs)?;
    if options.replace && found.scores.is_empty() {
        return Err(crate::console::usage(
            "--replace puts the scores you name in place of every score on the reader, and \
             there is no score here. Leave it out: a song sent again takes the place of its \
             old copy by itself.",
        ));
    }
    let songs = songs::read(&found.songs)?;
    if !found.scores.is_empty() {
        push_scores(&found.scores, &options, plan_only)?;
    }
    if songs.is_empty() {
        return Ok(());
    }
    if plan_only {
        for song in &songs {
            println!("add {}", crate::app_inbox::shown(&song.sent));
        }
        println!("Plan only. No chord sheets or setlists were sent.");
        return Ok(());
    }
    songs::send(&options.target, &songs)
}

/// Prepares the scores on this computer and publishes them with their list.
fn push_scores(sources: &[Source], options: &PushOptions, plan_only: bool) -> Result<(), String> {
    let target = &options.target;
    let named_pdf = |source: &Source| matches!(source, Source::File(path) if is_pdf(path));
    if let (Target::Device(host), true) = (target, sources.iter().any(named_pdf)) {
        shows_pdf(crate::apps::wifi::version_on(host, "musicstand").as_deref())?;
    }
    let (existing, panel) = match target {
        Target::Device(host) => (read_manifest(host)?, reader_panel(host)?),
        Target::Sim => (read_local_manifest()?, sim_panel()),
    };
    let mut incoming = Vec::new();
    let mut failures = Vec::new();
    for source in sources {
        let (path, title) = match source {
            Source::File(path) => (path.as_path(), None),
            Source::Pages(folder) => (folder.as_path(), Some(folder)),
        };
        match offer(path, panel, title.is_some()) {
            Ok(offer) => incoming.push(offer),
            Err(mut failed) => failures.append(&mut failed),
        }
    }
    if incoming.is_empty() {
        for failure in &failures {
            eprintln!("could not import {}: {}", failure.input, failure.reason);
        }
        return Err("Nothing could be prepared, so nothing was sent.".to_owned());
    }
    let push = plan(&existing, incoming, failures, options.replace)?;
    print_plan(&push, &existing);
    if push.manifest.scores.len() > MAX_SCORES {
        return Err(format!("Music Stand holds at most {MAX_SCORES} scores"));
    }
    if plan_only {
        println!("Plan only. No scores were sent or removed.");
        return Ok(());
    }
    match target {
        Target::Device(host) => {
            transfer(host, &push)?;
            let actual = read_manifest(host)?;
            if actual.scores != push.manifest.scores {
                return Err(
                    "the reader's Music Stand shelf does not match the published plan".to_owned(),
                );
            }
        }
        Target::Sim => {
            publish_local(&push)?;
            let actual = read_local_manifest()?;
            if actual.scores != push.manifest.scores {
                return Err(
                    "the simulator Music Stand shelf does not match the published plan".to_owned(),
                );
            }
        }
    }
    println!(
        "Sent {} new file(s) and removed {} score(s).",
        push.files.len(),
        push.removed.len()
    );
    print!("{}", on_the_reader(&push.manifest));
    println!("Music Stand shows new scores the next time you come back to it.");
    Ok(())
}

fn list(arguments: &[String]) -> Result<(), String> {
    let (as_json, arguments) = super::take_json(arguments);
    let manifest = match parse_target(&arguments)? {
        Target::Device(host) => read_manifest(&host)?,
        Target::Sim => read_local_manifest()?,
    };
    if as_json {
        let scores: Vec<serde_json::Value> = manifest
            .scores
            .iter()
            .map(|score| serde_json::json!({ "id": score.id, "title": score.title, "pages": score.pages }))
            .collect();
        let failures: Vec<serde_json::Value> = manifest
            .failures
            .iter()
            .map(|failure| serde_json::json!({ "input": failure.input, "reason": failure.reason }))
            .collect();
        crate::console::Console::print_json(
            "musicstand ls",
            &serde_json::json!({ "scores": scores, "failures": failures }),
        );
        return Ok(());
    }
    if manifest.scores.is_empty() {
        println!("The Music Stand shelf is empty.");
    }
    for score in &manifest.scores {
        println!("{} · {} · {}", score.id, score.title, long(score));
    }
    for failure in &manifest.failures {
        println!("could not import {}: {}", failure.input, failure.reason);
    }
    Ok(())
}

fn remove(arguments: &[String]) -> Result<(), String> {
    let (id, target) = match arguments {
        [id, flag] if flag == "--sim" => (id.clone(), Target::Sim),
        [id, flag, host] if super::is_device_flag(flag) => {
            if !super::valid_device_host(host) {
                return Err("device host contains unsupported characters".to_owned());
            }
            (id.clone(), Target::Device(host.clone()))
        }
        _ => return Err(USAGE.to_owned()),
    };
    let mut manifest = match &target {
        Target::Device(host) => read_manifest(host)?,
        Target::Sim => read_local_manifest()?,
    };
    let Some(position) = manifest.scores.iter().position(|score| score.id == id) else {
        return Err(format!("no Music Stand score named {id}"));
    };
    let removed = manifest.scores.remove(position);
    let push = Push {
        manifest,
        files: Vec::new(),
        removed: vec![removed.clone()],
    };
    match &target {
        Target::Device(host) => transfer(host, &push)?,
        Target::Sim => publish_local(&push)?,
    }
    println!("Removed {} from the Music Stand shelf.", removed.title);
    Ok(())
}

fn read_manifest(host: &str) -> Result<Manifest, String> {
    let output = remote(
        host,
        &format!("cat '{ROOT}/{MANIFEST}' 2>/dev/null || true\n"),
    )?;
    let text = String::from_utf8_lossy(&output.stdout);
    if text.trim().is_empty() {
        return Ok(Manifest::default());
    }
    Manifest::decode(text.trim().as_bytes())
        .map_err(|error| format!("the reader's Music Stand manifest is invalid: {error}"))
}

fn reader_panel(host: &str) -> Result<Panel, String> {
    let profile = kobo_sim::selected_profile();
    let output = remote(host, "cat /mnt/onboard/.kobo/version 2>/dev/null || true\n")?;
    let _ = output;
    Ok(Panel {
        width: profile.width,
        height: profile.height,
    })
}

fn transfer(host: &str, push: &Push) -> Result<(), String> {
    let mut script = format!("set -eu\nroot='{ROOT}'\nmkdir -p \"$root\"\nchmod 700 \"$root\"\n");
    for file in &push.files {
        let name = &file.name;
        let encoded = super::base64_encode(&file.bytes);
        let _ = write!(
            script,
            "partial=\"$root/.{name}.writing\"\nbase64 -d > \"$partial\" <<'COBALT_MUSIC_PAGE'\n{encoded}\nCOBALT_MUSIC_PAGE\nchmod 600 \"$partial\"\nmv -f \"$partial\" \"$root/{name}\"\n"
        );
    }
    let encoded = super::base64_encode(&push.manifest.encode());
    let _ = write!(
        script,
        "partial=\"$root/.{MANIFEST}.writing\"\nbase64 -d > \"$partial\" <<'COBALT_MUSIC_MANIFEST'\n{encoded}\nCOBALT_MUSIC_MANIFEST\nchmod 600 \"$partial\"\nmv -f \"$partial\" \"$root/{MANIFEST}\"\nsync\n"
    );
    for name in push.removed.iter().flat_map(Score::files) {
        let _ = writeln!(script, "rm -f \"$root/{name}\"");
    }
    script.push_str("sync\n");
    let size = u64::try_from(script.len()).unwrap_or(u64::MAX);
    let _ = remote_within(host, &script, super::books::patience_for(size))?;
    Ok(())
}

fn remote(host: &str, script: &str) -> Result<super::RemoteShellOutput, String> {
    remote_within(host, script, TRANSFER_TIMEOUT)
}

fn remote_within(
    host: &str,
    script: &str,
    patience: Duration,
) -> Result<super::RemoteShellOutput, String> {
    let patience = patience.max(TRANSFER_TIMEOUT);
    let output = super::run_remote_shell(&format!("root@{host}"), script, patience)
        .map_err(super::unreachable_device)?;
    if output.status.success() {
        Ok(output)
    } else {
        Err(super::unreachable_if_ssh_gave_up(
            super::remote_shell_error(
                format!(
                    "Music Stand transfer on {host} exited with {}",
                    output.status
                ),
                &output.stdout,
                &output.stderr,
            ),
            &output,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn a_push_takes_several_scores_and_adds_unless_asked_to_replace() {
        let options = parse_push(&arguments(&["one.pdf", "two.pdf", "--sim"])).expect("parse");
        assert_eq!(options.inputs, ["one.pdf", "two.pdf"]);
        assert!(!options.replace);
        let options = parse_push(&arguments(&[
            "one.pdf",
            "--replace",
            "--device",
            "kobo.local",
        ]))
        .expect("parse");
        assert!(options.replace);
        assert_eq!(options.target, Target::Device("kobo.local".to_owned()));
        assert!(parse_push(&arguments(&["--sim"])).is_err());
        assert!(parse_push(&arguments(&["one.pdf", "--sim", "--sim"])).is_err());
    }

    #[test]
    fn a_folder_of_pdfs_is_a_folder_of_scores_and_its_page_images_are_one_more() {
        let root = std::env::temp_dir().join(format!("musicstand-sources-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("folder");
        for name in [
            "Prelude.pdf",
            "Gigue.PDF",
            "page-1.png",
            "page-2.jpg",
            "notes.txt",
            "Early Train.cho",
        ] {
            fs::write(root.join(name), b"x").expect("file");
        }
        let empty = root.join("empty");
        fs::create_dir(&empty).expect("empty folder");
        assert!(inputs(&[root.display().to_string(), empty.display().to_string()]).is_err());
        let found = inputs(&[root.display().to_string()]).expect("inputs");
        assert_eq!(found.songs, [root.join("Early Train.cho")]);
        assert_eq!(
            found.scores,
            [
                Source::File(root.join("Gigue.PDF")),
                Source::File(root.join("Prelude.pdf")),
                Source::Pages(root.clone()),
            ]
        );
        assert!(inputs(&[root.join("missing.pdf").display().to_string()]).is_err());
        // Named on its own, a text file is a chord sheet and any other file
        // is still tried as a score, which says why it is not one.
        let script = root.join("generate.py");
        fs::write(&script, b"x").expect("file");
        let named = [script.clone(), root.join("notes.txt")];
        let found = inputs(&named.map(|path| path.display().to_string())).expect("inputs");
        assert_eq!(found.scores, [Source::File(script)]);
        assert_eq!(found.songs, [root.join("notes.txt")]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn replacing_every_score_needs_a_score_to_put_in_their_place() {
        let song = std::env::temp_dir().join(format!("musicstand-{}.cho", std::process::id()));
        fs::write(&song, b"[G]Words").expect("a song");
        let named = song.display().to_string();
        let error = push(&arguments(&[&named, "--replace", "--sim"]), false).unwrap_err();
        let _ = fs::remove_file(&song);
        assert!(error.contains("no score here"), "{error}");
    }

    #[test]
    fn a_pdf_is_offered_as_it_is_and_one_that_is_not_a_pdf_says_so() {
        let folder = std::env::temp_dir().join(format!("musicstand-pdf-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("folder");
        let panel = Panel {
            width: 1072,
            height: 1448,
        };
        let score = folder.join("Prelude.pdf");
        let bytes = b"%PDF-1.4\n1 0 obj<</Type/Pages/Kids[]/Count 3>>endobj";
        fs::write(&score, bytes).expect("a score");
        let sent = offer(&score, panel, false).unwrap_or_else(|failures| panic!("{failures:?}"));
        assert_eq!(sent.title, "Prelude");
        assert!(matches!(sent.music, Music::Pdf { bytes: sent, pages: 3 } if sent == bytes));
        let page = folder.join("Download.pdf");
        fs::write(&page, b"<html>Sign in</html>").expect("a page");
        let failures = offer(&page, panel, false).err().expect("not a score");
        assert!(failures[0].reason.contains("not a PDF"), "{failures:?}");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_music_stand_too_old_to_show_a_pdf_is_said_and_one_that_cannot_answer_is_not_refused() {
        let error = shows_pdf(Some("0.1.19")).unwrap_err();
        assert!(error.contains("Update Music Stand"), "{error}");
        for fine in [Some("0.1.20"), Some("0.2.0"), Some("1.0"), None] {
            assert!(shows_pdf(fine).is_ok(), "{fine:?}");
        }
    }

    #[test]
    fn a_broken_page_rejects_the_whole_score() {
        let folder = std::env::temp_dir().join(format!("musicstand-pages-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        image::GrayImage::new(8, 8)
            .save(folder.join("01.png"))
            .unwrap();
        fs::write(folder.join("02.png"), b"broken").unwrap();
        let result = offer(
            &folder,
            Panel {
                width: 8,
                height: 8,
            },
            true,
        );
        fs::remove_dir_all(&folder).unwrap();
        let failures = result.err().expect("no partial score");
        assert_eq!(failures.len(), 1);
        assert!(failures[0].input.ends_with("02.png"));
    }

    #[test]
    fn a_page_scanned_at_300_dpi_is_prepared_instead_of_refused() {
        let path = std::env::temp_dir().join(format!("musicstand-scan-{}.png", std::process::id()));
        let page = image::GrayImage::from_fn(2550, 3300, |_, y| {
            image::Luma([if y % 40 < 3 { 20 } else { 250 }])
        });
        page.save_with_format(&path, image::ImageFormat::Png)
            .expect("scan");
        let prepared = offer(
            &path,
            Panel {
                width: 1072,
                height: 1448,
            },
            false,
        );
        let _ = fs::remove_file(&path);
        let score = prepared.unwrap_or_else(|failures| panic!("{failures:?}"));
        let Music::Pages(pages) = score.music else {
            panic!("a picture sent as a PDF");
        };
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].width(), 2144);
        assert!(
            u64::from(pages[0].width()) * u64::from(pages[0].height()) <= kobo_image::MAX_PIXELS
        );
    }

    #[test]
    fn a_push_ends_by_naming_every_score_on_the_reader() {
        let manifest = Manifest {
            scores: vec![Score {
                id: "score-a".to_owned(),
                title: "Prelude".to_owned(),
                digest: "d".to_owned(),
                pages: 3,
                width: 2144,
                height: 3000,
                added: 1,
                pdf: false,
            }],
            failures: Vec::new(),
        };
        assert_eq!(
            on_the_reader(&manifest),
            "Now on the reader: 1 score.\n  Prelude (3 pages)\n"
        );
    }
}
