//! Files for the apps other than Books, kept for a reader that was not
//! there to take them, and sent by the app's own command once it is back.
//!
//! A book could always wait, because getting a book to Books is a copy into
//! a folder. The other apps were sent to by their own commands, each of
//! which talks to the reader as it goes: Frame asks the reader for its
//! screen before it shapes a photo, Vault compares the notes with what the
//! reader holds, Panels reads the list of comics waiting in its inbox. None
//! of that can be done ahead of time, so a photo sent to a sleeping reader
//! failed, and the owner had to send it again later by hand.
//!
//! So what waits is the send itself: the files, copied into the queue, and
//! the command with the options the owner chose, such as the album and how
//! photos fill the screen. When the reader is back, the watcher that sends
//! books runs that command against the reader it found, with nothing asked
//! of anyone. Everything the command would have worked out at once, it
//! works out then, against the reader as it is then, which is the reader
//! the files are going to.
//!
//! Every send that waits names the saved reader it was for, by serial, and
//! goes to that reader and no other. The watcher finds a reader by asking
//! whatever answers which reader it is, so a second Kobo in the house that
//! wakes first is passed over.

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::clip_delivery::{self as delivery, AppSend, KeptForApp, Missed, Parcel, Reader, Saved};
use super::console;
use super::targets;

/// The sentence every app's help ends with, under the one about the saved
/// reader, so the owner reads how a send waits where they read how it goes.
macro_rules! waits_note {
    () => {
        "\nFiles sent to a saved reader that does not answer wait in kobo queue, and go \
         to that reader when it is next on Wi-Fi."
    };
}
pub(crate) use waits_note;

/// One kind of send that can wait, and how its command is read.
#[derive(Debug)]
pub(crate) struct Kind {
    pub app: &'static str,
    pub verb: &'static str,
    /// Where the files go, as the queue names it: "for Frame".
    pub title: &'static str,
    one: &'static str,
    many: &'static str,
    /// The options that take a value, such as `--album NAME`.
    valued: &'static [&'static str],
    /// The options that stand alone, such as `--replace`.
    flags: &'static [&'static str],
    /// Vault reads a notes folder where it is, so that the notes that go
    /// are the notes as they are when the reader is back.
    notes: bool,
}

/// Every send that can wait.
///
/// Only sends that put something on the reader are here. A plan, a list or
/// a removal asks the reader a question, and a question kept until tomorrow
/// is answered about tomorrow's reader, which is not what was asked.
const KINDS: &[Kind] = &[
    Kind {
        app: "frame",
        verb: "push",
        title: "Frame",
        one: "photo",
        many: "photos",
        valued: &["--fit", "--album"],
        flags: &["--replace", "--delete"],
        notes: false,
    },
    Kind {
        app: "musicstand",
        verb: "push",
        title: "Music Stand",
        one: "score",
        many: "scores",
        valued: &[],
        flags: &["--replace"],
        notes: false,
    },
    Kind {
        app: "vault",
        verb: "push",
        title: "Vault",
        one: "note",
        many: "notes",
        valued: &["--exclude"],
        flags: &["--replace"],
        notes: true,
    },
    Kind {
        app: "wallpaper",
        verb: "add",
        title: "the sleep screen",
        one: "picture",
        many: "pictures",
        valued: &[],
        flags: &[],
        notes: false,
    },
    Kind {
        app: "panels",
        verb: "push",
        title: "Panels",
        one: "comic",
        many: "comics",
        valued: &[],
        flags: &["--replace"],
        notes: false,
    },
    Kind {
        app: "feeds",
        verb: "push",
        title: "Feeds",
        one: "subscription list",
        many: "subscription lists",
        valued: &[],
        flags: &[],
        notes: false,
    },
    Kind {
        app: "needles",
        verb: "push",
        title: "Needles",
        one: "pattern",
        many: "patterns",
        valued: &["--title", "--section"],
        flags: &["--replace"],
        notes: false,
    },
    Kind {
        app: "parser",
        verb: "push",
        title: "Parser",
        one: "story",
        many: "stories",
        valued: &[],
        flags: &["--replace"],
        notes: false,
    },
];

/// The words that already say where a command goes, so it is not one that
/// waits for a saved reader.
const ELSEWHERE: &[&str] = &[
    "--sim",
    "--device",
    "-s",
    "--out",
    "--volume",
    "--kobo-root",
];

/// The kind of send `app verb` is, when it is one that can wait.
pub(crate) fn kind(app: &str, verb: &str) -> Option<&'static Kind> {
    KINDS
        .iter()
        .find(|kind| kind.app == app && kind.verb == verb)
}

/// A command line that could wait, taken apart.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Parsed {
    pub kind: &'static str,
    pub verb: &'static str,
    pub inputs: Vec<PathBuf>,
    pub options: Vec<String>,
    /// The saved reader the line names, when it names one.
    pub reader: Option<String>,
}

/// Reads `line` as a send that could wait, or answers `None` for anything
/// else, which then runs exactly as it always did: a command that is not a
/// send, a send to the simulator, an address or a file, a request for
/// help, and anything the command itself would refuse.
pub(crate) fn parse(line: &[String]) -> Option<Parsed> {
    let (app, rest) = line.split_first()?;
    let (verb, rest) = rest.split_first()?;
    let kind = kind(app, verb)?;
    let mut inputs = Vec::new();
    let mut options = Vec::new();
    let mut reader = None;
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--help" | "-h" => return None,
            "--reader" => {
                if reader.is_some() {
                    return None;
                }
                reader = Some(words.next()?.clone());
            }
            settled if ELSEWHERE.contains(&settled) => return None,
            option if kind.valued.contains(&option) => {
                let value = words.next()?;
                if value.starts_with('-') {
                    return None;
                }
                options.push(option.to_owned());
                options.push(value.clone());
            }
            flag if kind.flags.contains(&flag) => options.push(flag.to_owned()),
            other if other.starts_with('-') => return None,
            input => inputs.push(PathBuf::from(input)),
        }
    }
    if inputs.is_empty() || inputs.iter().any(|input| !input.exists()) {
        return None;
    }
    Some(Parsed {
        kind: kind.app,
        verb: kind.verb,
        inputs,
        options,
        reader,
    })
}

/// What became of a command line that could wait.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Reach {
    /// Not a send that waits; it runs as it was typed.
    Unchanged,
    /// The reader answered, and the line now names the address it answered
    /// at, so the command does not look for it a second time.
    Line(Vec<String>),
    /// The reader did not answer, and the send was kept for it.
    Kept,
}

/// Sends an app's files now when the saved reader answers, and keeps them
/// for it when it does not.
///
/// The reader is looked for the way a book's is: given the minute to be
/// woken when somebody is at a terminal, and looked for once, quickly, when
/// the line came from the window or a script, where nobody can press the
/// power button and somebody is waiting to hear.
pub(crate) fn reach_or_keep(arguments: &[String]) -> Result<Reach, String> {
    let Some(parsed) = parse(arguments) else {
        return Ok(Reach::Unchanged);
    };
    let (name, named) = match &parsed.reader {
        Some(name) => (name.clone(), true),
        None => match targets::configured_default() {
            Some(targets::DefaultReader::Nickname(name)) => (name, false),
            _ => return Ok(Reach::Unchanged),
        },
    };
    let store = super::readers::Store::load(&super::readers::store_path())?;
    // A name nobody saved is a mistake, said by the usual resolver.
    let Some(saved) = store.find(&name) else {
        return Ok(Reach::Unchanged);
    };
    let serial = saved.serial.clone();
    let found = if targets::somebody_is_there() {
        targets::resolve_nickname(&name)
    } else {
        targets::resolve_nickname_now(&name)
    };
    match found {
        Ok(address) => {
            if !named {
                eprintln!("Using your saved reader \"{name}\" at {address}.");
            }
            Ok(Reach::Line(with_address(arguments, &address)))
        }
        Err(_) => {
            let kept = keep(&delivery::queue_folder(), &parsed, &serial)?;
            println!("{}", kept_words(&kept.title, kept.bytes, delivery::AWAY));
            Ok(Reach::Kept)
        }
    }
}

/// The line with `--reader NAME` taken out and the address put at its end,
/// where every command that takes `--device` reads it.
fn with_address(arguments: &[String], address: &str) -> Vec<String> {
    let mut line = Vec::new();
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        if word == "--reader" {
            words.next();
            continue;
        }
        line.push(word.clone());
    }
    line.push("--device".to_owned());
    line.push(address.to_owned());
    line
}

/// What a kept send says, in the same words a kept book says it in, so the
/// window reads both the same way.
pub(crate) fn kept_words(title: &str, bytes: u64, why: &str) -> String {
    let size = if bytes == 0 {
        String::new()
    } else {
        format!(" ({})", super::books::size_words(bytes))
    };
    format!(
        "Waiting for your Kobo: {title}{size}. {why}{}{}",
        if why.is_empty() { "" } else { " " },
        super::books::GOES_LATER
    )
}

/// Puts a send in the queue for the saved reader with `serial`.
pub(crate) fn keep(
    queue: &Path,
    parsed: &Parsed,
    serial: &str,
) -> Result<delivery::Waiting, String> {
    let kind = kind(parsed.kind, parsed.verb).ok_or("not a send that can wait")?;
    let folder = match parsed.inputs.as_slice() {
        [one] if kind.notes && one.is_dir() => Some(
            fs::canonicalize(one)
                .map_err(|error| format!("could not read {}: {error}", one.display()))?,
        ),
        _ => None,
    };
    let bytes = if folder.is_some() {
        0
    } else {
        parsed
            .inputs
            .iter()
            .map(|input| {
                if input.is_dir() {
                    delivery::folder_bytes(input)
                } else {
                    fs::metadata(input).map_or(0, |meta| meta.len())
                }
            })
            .sum()
    };
    let title = title_of(kind, &parsed.inputs);
    let inputs = parsed.inputs.clone();
    let copies = folder.is_none();
    let fill = move |into: &Path| -> Result<(), String> {
        if !copies {
            return Ok(());
        }
        for input in &inputs {
            copy_into(input, into)?;
        }
        Ok(())
    };
    delivery::enqueue_app(
        queue,
        &KeptForApp {
            title: &title,
            send: AppSend {
                app: kind.app.to_owned(),
                verb: kind.verb.to_owned(),
                options: parsed.options.clone(),
                path: folder.map(|folder| folder.display().to_string()),
                // A note sent on its own goes to Vault in a folder of its
                // own, which is the folder in the queue.
                whole: kind.notes,
                refused: None,
            },
            bytes,
            reader: serial,
            fill: &fill,
        },
    )
}

/// What the queue lists a send as: the file by its name when there is one,
/// and otherwise how many, with the app it is for.
fn title_of(kind: &Kind, inputs: &[PathBuf]) -> String {
    let name = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    match inputs {
        [folder] if kind.notes && folder.is_dir() => {
            format!("Notes in {} for {}", name(folder), kind.title)
        }
        [file] if file.is_file() => format!("{} for {}", name(file), kind.title),
        [folder] if folder.is_dir() && kind.app == "frame" => counted(kind, files_in(folder)),
        several => counted(kind, several.len()),
    }
}

fn counted(kind: &Kind, count: usize) -> String {
    format!(
        "{count} {} for {}",
        if count == 1 { kind.one } else { kind.many },
        kind.title
    )
}

/// How many files a folder holds, its folders included, hidden ones left
/// out as the apps leave them out.
fn files_in(folder: &Path) -> usize {
    fs::read_dir(folder).map_or(0, |entries| {
        entries
            .flatten()
            .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
            .map(|entry| match entry.file_type() {
                Ok(kind) if kind.is_dir() => files_in(&entry.path()),
                Ok(kind) if kind.is_file() => 1,
                _ => 0,
            })
            .sum()
    })
}

/// Copies a file or a folder into `into` under its own name, or the name
/// with a number when two inputs share one. A link is not followed: what
/// is kept is what was sent, and a link could reach anywhere.
fn copy_into(input: &Path, into: &Path) -> Result<(), String> {
    let name = input
        .file_name()
        .ok_or_else(|| format!("{} has no name", input.display()))?;
    let mut target = into.join(name);
    let mut number = 2;
    while target.exists() {
        let stem = input
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let named = match input.extension() {
            Some(suffix) => format!("{stem} {number}.{}", suffix.to_string_lossy()),
            None => format!("{stem} {number}"),
        };
        target = into.join(named);
        number += 1;
    }
    copy_tree(input, &target)
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    let kept = |error: std::io::Error| format!("could not keep {}: {error}", from.display());
    let meta = fs::symlink_metadata(from).map_err(kept)?;
    if meta.is_dir() {
        fs::create_dir(to).map_err(kept)?;
        for entry in fs::read_dir(from).map_err(kept)?.flatten() {
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else if meta.is_file() {
        fs::copy(from, to).map_err(kept)?;
    }
    Ok(())
}

/// The command that sends what waits, without the reader: the app's words,
/// the files from the queue, and the options as they were chosen.
///
/// The record is read back with as much suspicion as a command line. Only a
/// kind on the list is run, and only with the options that kind takes, so a
/// record changed by hand cannot become some other command.
pub(crate) fn parcel(queue: &Path, entry: &delivery::Waiting) -> Result<Parcel, String> {
    let send = entry
        .app
        .as_ref()
        .ok_or("This was kept without saying which app it is for.")?;
    let kind = kind(&send.app, &send.verb)
        .ok_or_else(|| format!("This kobo cannot send to {}.", send.app))?;
    let mut options = send.options.iter();
    while let Some(option) = options.next() {
        if kind.valued.contains(&option.as_str()) {
            if options.next().is_none_or(|value| value.starts_with('-')) {
                return Err(format!(
                    "The options kept for {} are not ones it takes.",
                    kind.title
                ));
            }
        } else if !kind.flags.contains(&option.as_str()) {
            return Err(format!(
                "The options kept for {} are not ones it takes.",
                kind.title
            ));
        }
    }
    let mut line = vec![kind.app.to_owned(), kind.verb.to_owned()];
    let folder = entry.file(queue);
    match (&send.path, send.whole) {
        (Some(path), _) => {
            if !Path::new(path).is_dir() {
                return Err(format!("The folder {path} is no longer on this computer."));
            }
            line.push(path.clone());
        }
        (None, true) => line.push(folder.display().to_string()),
        (None, false) => {
            let mut found: Vec<PathBuf> = fs::read_dir(&folder)
                .map_err(|error| format!("could not read {}: {error}", folder.display()))?
                .flatten()
                .map(|entry| entry.path())
                .collect();
            found.sort();
            if found.is_empty() {
                return Err("The files kept for the reader are gone from this computer.".to_owned());
            }
            line.extend(found.iter().map(|path| path.display().to_string()));
        }
    }
    line.extend(send.options.iter().cloned());
    Ok(Parcel {
        title: entry.title.clone(),
        site: None,
        url: None,
        file_name: entry.file_name.clone(),
        held: delivery::Held::App,
        bytes: Vec::new(),
        line,
    })
}

/// How long one app send may take: the time its files take to cross at
/// the slowest speed worth waiting for, and a few minutes more for the app
/// to shape them, as Frame does every photo for the reader's screen.
#[must_use]
pub(crate) fn patience_for(bytes: u64) -> Duration {
    super::books::patience_for(bytes) + Duration::from_secs(4 * 60)
}

/// Runs the kept command against `reader`.
pub(crate) fn deliver(
    reader: &Reader,
    parcel: &Parcel,
    patience: Duration,
) -> Result<Saved, Missed> {
    let mut line = parcel.line.clone();
    let host = match reader {
        Reader::Simulator => {
            line.push("--sim".to_owned());
            None
        }
        Reader::Device(host) => {
            line.extend(["--device".to_owned(), host.clone()]);
            Some(host.clone())
        }
    };
    let program = std::env::current_exe()
        .map_err(|error| Missed::Refused(format!("could not find the kobo command: {error}")))?;
    let ran = run(&program, &line, patience);
    judged(ran, parcel, || {
        host.as_deref()
            .is_some_and(|host| super::connect::knock(host, super::connect::PROBE_TIMEOUT))
    })
}

/// How a kept command ended.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Ran {
    /// It finished, with its exit code and what it said on standard error.
    Ended { code: Option<i32>, said: String },
    /// It was still going when its time ran out, and was stopped.
    TimedOut,
    /// It could not be started.
    Unstarted(String),
}

/// What a kept command's end means for what was kept.
///
/// A reader that went back to sleep half way is the ordinary end of a look,
/// and the send is tried again at the next. Anything else, said by a reader
/// that still answers, is a refusal: it will be refused the same way next
/// time, so it is written down and not tried again until the owner asks.
pub(crate) fn judged(
    ran: Ran,
    parcel: &Parcel,
    still_answers: impl FnOnce() -> bool,
) -> Result<Saved, Missed> {
    match ran {
        Ran::Ended { code: Some(0), .. } => Ok(Saved::New(parcel.title.clone())),
        Ran::TimedOut => Err(Missed::Away(
            "The send was still going when its time ran out, and is tried again.".to_owned(),
        )),
        Ran::Unstarted(why) => Err(Missed::Refused(why)),
        Ran::Ended { code, said } => {
            let why = reason(&said);
            if code == Some(i32::from(console::EXIT_TARGET)) || !still_answers() {
                Err(Missed::Away(why))
            } else {
                Err(Missed::Refused(why))
            }
        }
    }
}

/// The sentence a failed command ended with, without the program's name.
fn reason(said: &str) -> String {
    let said = said
        .rfind("kobo: ")
        .map_or(said, |start| &said[start + "kobo: ".len()..])
        .trim();
    let first = said.lines().next().unwrap_or_default().trim();
    if first.is_empty() {
        "The app's command stopped without saying why.".to_owned()
    } else {
        first.to_owned()
    }
}

/// Runs `program` with `line`, stopping it when `patience` runs out.
///
/// What it prints is read as it goes, so a command that says a great deal
/// never stops for want of somebody reading.
fn run(program: &Path, line: &[String], patience: Duration) -> Ran {
    let child = Command::new(program)
        .args(line)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) => return Ran::Unstarted(format!("could not run the kobo command: {error}")),
    };
    let drain = |stream: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut stream) = stream {
                let _ = stream.read_to_string(&mut text);
            }
            text
        })
    };
    let out = drain(
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
    );
    let err = drain(
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
    );
    let deadline = Instant::now() + patience;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(_) => break None,
        }
    };
    let _ = out.join();
    let said = err.join().unwrap_or_default();
    match status {
        Some(status) => Ran::Ended {
            code: status.code(),
            said,
        },
        None => Ran::TimedOut,
    }
}
