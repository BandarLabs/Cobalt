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
use std::process::Stdio;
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
    /// What it acts on is named, by the ids the app gave, rather than
    /// being files on this computer.
    named: bool,
    /// The files an input needs beside it, which are kept beside its copy,
    /// as a pattern's charts are.
    beside: Option<fn(&Path) -> Vec<PathBuf>>,
}

/// Every send that can wait.
///
/// The sends that put something on the reader are here, and the removal of
/// Frame's photos, which the owner chooses from what the window last saw
/// and which means the same thing tomorrow: a photo already gone is passed
/// over. A plan or a list asks the reader a question, and a question kept
/// until tomorrow is answered about tomorrow's reader, which is not what
/// was asked, so those are not.
const KINDS: &[Kind] = &[
    Kind {
        app: "frame",
        verb: "rm",
        title: "Frame",
        one: "photo",
        many: "photos",
        valued: &[],
        flags: &[],
        notes: false,
        named: true,
        beside: None,
    },
    Kind {
        app: "frame",
        verb: "push",
        title: "Frame",
        one: "photo",
        many: "photos",
        valued: &["--fit", "--album"],
        flags: &["--replace", "--delete"],
        notes: false,
        named: false,
        beside: None,
    },
    Kind {
        app: "musicstand",
        verb: "push",
        title: "Music Stand",
        one: "piece",
        many: "pieces",
        valued: &[],
        flags: &["--replace"],
        notes: false,
        named: false,
        beside: None,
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
        named: false,
        beside: None,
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
        named: false,
        beside: None,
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
        named: false,
        beside: None,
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
        named: false,
        beside: None,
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
        named: false,
        beside: Some(super::needles::charts_beside),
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
        named: false,
        beside: None,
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

/// The kinds of send that go through an app's manifest, one for each app
/// that has files to receive, made once and kept.
///
/// They are apart from [`KINDS`] because nothing on a command line starts
/// with them: `kobo chessbooks send` is not a command, and `kobo send` has
/// already looked for the reader by the time it keeps anything.
fn declared_kinds() -> &'static [Kind] {
    static DECLARED: std::sync::OnceLock<Vec<Kind>> = std::sync::OnceLock::new();
    DECLARED.get_or_init(|| {
        super::declared::queue_words()
            .map(|(app, title, one, many)| Kind {
                app,
                verb: super::declared::VERB,
                title,
                one,
                many,
                valued: &[],
                flags: &["--replace"],
                notes: false,
                named: false,
                beside: None,
            })
            .collect()
    })
}

/// The kind something in the queue was kept as.
fn kept_kind(app: &str, verb: &str) -> Option<&'static Kind> {
    kind(app, verb).or_else(|| {
        declared_kinds()
            .iter()
            .find(|kind| kind.app == app && kind.verb == verb)
    })
}

/// A command line that could wait, taken apart.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Parsed {
    pub kind: &'static str,
    pub verb: &'static str,
    pub inputs: Vec<PathBuf>,
    /// What a removal names, by the app's ids.
    pub names: Vec<String>,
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
    let mut names = Vec::new();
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
            name if kind.named => names.push(plain(name)?.to_owned()),
            input => inputs.push(PathBuf::from(input)),
        }
    }
    let nothing = if kind.named {
        names.is_empty()
    } else {
        inputs.is_empty() || inputs.iter().any(|input| !input.exists())
    };
    if nothing {
        return None;
    }
    Some(Parsed {
        kind: kind.app,
        verb: kind.verb,
        inputs,
        names,
        options,
        reader,
    })
}

/// An id as an app gives one: letters, digits, dashes and underscores,
/// never a path or an option.
fn plain(name: &str) -> Option<&str> {
    (!name.is_empty()
        && !name.starts_with('-')
        && name
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || letter == '-' || letter == '_'))
    .then_some(name)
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
    if let Ok(address) = found {
        if !named {
            eprintln!("Using your saved reader \"{name}\" at {address}.");
        }
        return Ok(Reach::Line(with_address(arguments, &address)));
    }
    let kept = keep(&delivery::queue_folder(), &parsed, &serial)?;
    println!("{}", kept_words(&kept.title, kept.bytes, delivery::AWAY));
    Ok(Reach::Kept)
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
    let kind = kept_kind(parsed.kind, parsed.verb).ok_or("not a send that can wait")?;
    let folder = match parsed.inputs.as_slice() {
        [one] if kind.notes && one.is_dir() => Some(
            fs::canonicalize(one)
                .map_err(|error| format!("could not read {}: {error}", one.display()))?,
        ),
        _ => None,
    };
    let mut besides: Vec<PathBuf> = Vec::new();
    if let (None, Some(beside)) = (&folder, kind.beside) {
        for needed in parsed.inputs.iter().flat_map(|input| beside(input)) {
            if !besides.contains(&needed) && !parsed.inputs.contains(&needed) {
                besides.push(needed);
            }
        }
    }
    let bytes = if folder.is_some() || kind.named {
        0
    } else {
        parsed
            .inputs
            .iter()
            .chain(&besides)
            .map(|input| {
                if input.is_dir() {
                    delivery::folder_bytes(input)
                } else {
                    fs::metadata(input).map_or(0, |meta| meta.len())
                }
            })
            .sum()
    };
    let title = if kind.named {
        format!(
            "{} to take off {}",
            match parsed.names.len() {
                1 => format!("1 {}", kind.one),
                several => format!("{several} {}", kind.many),
            },
            kind.title
        )
    } else {
        title_of(kind, &parsed.inputs)
    };
    let inputs = parsed.inputs.clone();
    let copies = folder.is_none();
    let fill = move |into: &Path| -> Result<(), String> {
        if !copies {
            return Ok(());
        }
        for input in &inputs {
            copy_into(input, into)?;
        }
        // Under their own names, where the app looks for them beside the
        // copy. Two inputs from different folders may need files of the
        // same name, and the first one's is kept.
        for needed in &besides {
            if let Some(name) = needed.file_name() {
                if !into.join(name).exists() {
                    copy_tree(needed, &into.join(name))?;
                }
            }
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
                names: parsed.names.clone(),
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
    let kind = kept_kind(&send.app, &send.verb)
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
    // An app sent to through its manifest is named after --to. The others
    // have a command of their own.
    let mut line = if kind.verb == super::declared::VERB {
        vec![kind.verb.to_owned(), "--to".to_owned(), kind.app.to_owned()]
    } else {
        vec![kind.app.to_owned(), kind.verb.to_owned()]
    };
    if kind.named {
        if send.names.is_empty() || send.names.iter().any(|name| plain(name).is_none()) {
            return Err(format!(
                "What was kept for {} names nothing it knows.",
                kind.title
            ));
        }
        line.extend(send.names.iter().cloned());
        return Ok(Parcel {
            title: entry.title.clone(),
            site: None,
            url: None,
            file_name: entry.file_name.clone(),
            held: delivery::Held::App,
            bytes: Vec::new(),
            line,
        });
    }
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
            // What was kept only to sit beside an input goes with it, and is
            // not an input of its own.
            if let Some(beside) = kind.beside {
                let needed: Vec<PathBuf> = found.iter().flat_map(|input| beside(input)).collect();
                found.retain(|path| !needed.contains(path));
            }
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

/// What a kept command that was stopped when its time ran out is missed
/// with, so a sync can tell it from a reader that stopped answering.
pub(crate) const RAN_OUT: &str =
    "The send was still going when its time ran out, and is tried again.";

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
        Ran::TimedOut => Err(Missed::Away(RAN_OUT.to_owned())),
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
    let mut command = crate::console::background_command(program);
    command
        .args(line)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // A group of its own, so that stopping it stops the connections it
    // opened to the reader as well, rather than leaving them running with
    // nobody to read what they say.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return Ran::Unstarted(format!("could not run the kobo command: {error}")),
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
                stop_group(&mut child);
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(_) => break None,
        }
    };
    // Something the command started may still hold its output open after
    // it has gone. What it said by then is what is kept, after a moment's
    // grace, rather than waiting on whatever is left behind.
    let grace = Instant::now() + Duration::from_secs(2);
    let said = |(buffer, reader): (Heard, std::thread::JoinHandle<()>)| {
        while !reader.is_finished() && Instant::now() < grace {
            std::thread::sleep(Duration::from_millis(20));
        }
        let bytes = buffer.lock().map(|bytes| bytes.clone()).unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let _ = said(out);
    let said = said(err);
    match status {
        Some(status) => Ran::Ended {
            code: status.code(),
            said,
        },
        None => Ran::TimedOut,
    }
}

/// What a stream has said so far, shared with the thread reading it.
type Heard = std::sync::Arc<std::sync::Mutex<Vec<u8>>>;

/// Reads a stream on a thread of its own, keeping what it says as it says
/// it, so a command that says a great deal never stops for want of somebody
/// reading, and what was said can be taken without waiting for the end.
fn drain(stream: Option<Box<dyn std::io::Read + Send>>) -> (Heard, std::thread::JoinHandle<()>) {
    let heard = Heard::default();
    let keeping = std::sync::Arc::clone(&heard);
    let reader = std::thread::spawn(move || {
        let Some(mut stream) = stream else { return };
        let mut chunk = [0_u8; 8192];
        while let Ok(read) = stream.read(&mut chunk) {
            if read == 0 {
                break;
            }
            if let Ok(mut kept) = keeping.lock() {
                kept.extend_from_slice(&chunk[..read]);
            }
        }
    });
    (heard, reader)
}

/// Stops a child started in its own process group, including its helpers.
pub(crate) fn stop_group(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let _ = std::process::Command::new("kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip_delivery::{sync_only, waiting, Addressed};

    fn scratch(name: &str) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let folder = std::env::temp_dir().join(format!(
            "kobo-app-sends-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("scratch");
        folder
    }

    fn words(line: &[&str]) -> Vec<String> {
        line.iter().map(|word| (*word).to_owned()).collect()
    }

    fn photos(into: &Path) -> (PathBuf, PathBuf) {
        let harbour = into.join("harbour.png");
        let lighthouse = into.join("lighthouse.png");
        fs::write(&harbour, b"harbour").expect("photo");
        fs::write(&lighthouse, b"lighthouse").expect("photo");
        (harbour, lighthouse)
    }

    fn to(serial: &str, again: bool) -> Addressed<'_> {
        Addressed {
            serial: Some(serial),
            unnamed: false,
            again,
        }
    }

    #[test]
    fn a_push_to_a_saved_reader_is_read_with_the_options_the_owner_chose() {
        let here = scratch("parse");
        let (harbour, lighthouse) = photos(&here);
        let line = vec![
            "frame".to_owned(),
            "push".to_owned(),
            harbour.display().to_string(),
            lighthouse.display().to_string(),
            "--fit".to_owned(),
            "crop".to_owned(),
            "--album".to_owned(),
            "Summer".to_owned(),
            "--reader".to_owned(),
            "Clara".to_owned(),
        ];
        assert_eq!(
            parse(&line),
            Some(Parsed {
                kind: "frame",
                verb: "push",
                inputs: vec![harbour.clone(), lighthouse],
                names: Vec::new(),
                options: words(&["--fit", "crop", "--album", "Summer"]),
                reader: Some("Clara".to_owned()),
            })
        );
        assert_eq!(
            with_address(&line, "192.0.2.7")[6..],
            words(&["--album", "Summer", "--device", "192.0.2.7"])[..]
        );
        let _ = fs::remove_dir_all(&here);
    }

    #[test]
    fn a_line_that_already_says_where_it_goes_or_asks_for_help_runs_as_it_was_typed() {
        let here = scratch("unchanged");
        let (harbour, _) = photos(&here);
        let photo = harbour.display().to_string();
        for line in [
            vec!["frame", "push", &photo, "--sim"],
            vec!["frame", "push", &photo, "--device", "192.0.2.7"],
            vec!["frame", "push", &photo, "--help"],
            vec!["frame", "push", &photo, "--album"],
            vec!["frame", "push", &photo, "--colour"],
            vec!["frame", "plan", &photo, "--reader", "Clara"],
            vec!["frame", "push", "/nowhere/at/all.png", "--reader", "Clara"],
            vec!["frame", "push", "--reader", "Clara"],
            vec![
                "frame", "push", &photo, "--reader", "Clara", "--reader", "Libra",
            ],
            vec!["flashcards", "push", &photo, "--reader", "Clara"],
        ] {
            assert_eq!(parse(&words(&line)), None, "{line:?}");
        }
        let _ = fs::remove_dir_all(&here);
    }

    #[test]
    fn photos_kept_for_a_reader_go_to_that_reader_by_frame_s_own_command_and_to_no_other() {
        let here = scratch("frame");
        let queue = here.join("queue");
        let (harbour, lighthouse) = photos(&here);
        let parsed = Parsed {
            kind: "frame",
            verb: "push",
            inputs: vec![harbour, lighthouse],
            names: Vec::new(),
            options: words(&["--album", "Summer"]),
            reader: None,
        };
        let kept = keep(&queue, &parsed, "N111").expect("kept");
        assert_eq!(kept.title, "2 photos for Frame");
        assert_eq!(kept.reader.as_deref(), Some("N111"));

        let mut asked = 0;
        let report = sync_only(
            &queue,
            Duration::from_secs(600),
            to("N222", true),
            |_, _| {
                asked += 1;
                Ok(Saved::New(String::new()))
            },
        );
        assert_eq!(asked, 0, "another reader was sent the photos");
        assert_eq!(report.elsewhere, 1);
        assert_eq!(waiting(&queue).len(), 1);

        let mut lines = Vec::new();
        let report = sync_only(
            &queue,
            Duration::from_secs(600),
            to("N111", false),
            |parcel, _| {
                lines.push(parcel.line.clone());
                Ok(Saved::New(parcel.title.clone()))
            },
        );
        let [line] = lines.as_slice() else {
            panic!("sent {} times", lines.len());
        };
        assert_eq!(line[..2], words(&["frame", "push"])[..]);
        assert!(line[2].ends_with("harbour.png") && line[3].ends_with("lighthouse.png"));
        assert_eq!(line[4..], words(&["--album", "Summer"])[..]);
        assert_eq!(report.delivered, vec!["2 photos for Frame".to_owned()]);
        assert!(waiting(&queue).is_empty());
        assert!(!kept.file(&queue).exists(), "the kept copies stayed behind");
        let _ = fs::remove_dir_all(&here);
    }

    #[test]
    fn a_file_for_an_app_known_by_its_manifest_waits_and_goes_by_kobo_send() {
        let here = scratch("declared");
        let queue = here.join("queue");
        let games = here.join("hastings.pgn");
        fs::write(&games, b"1. e4 e5").expect("games");
        let parsed = Parsed {
            kind: "chessbooks",
            verb: crate::declared::VERB,
            inputs: vec![games],
            names: Vec::new(),
            options: Vec::new(),
            reader: None,
        };
        let kept = keep(&queue, &parsed, "N111").expect("kept");
        assert!(
            kept.title.starts_with("hastings.pgn for "),
            "{}",
            kept.title
        );
        let line = parcel(&queue, &kept).expect("a parcel").line;
        assert_eq!(line[..3], words(&["send", "--to", "chessbooks"])[..]);
        assert!(line[3].ends_with("hastings.pgn"), "{line:?}");
        assert_eq!(line.len(), 4);
        // Nothing typed is ever read as one of these, so no command appears
        // that the help does not list.
        assert_eq!(
            parse(&words(&[
                "chessbooks",
                "send",
                &line[3],
                "--reader",
                "Clara"
            ])),
            None
        );
        let _ = fs::remove_dir_all(&here);
    }

    #[test]
    fn a_pattern_kept_for_a_reader_takes_its_charts_and_lays_them_after_its_folder_is_gone() {
        let here = scratch("needles-charts");
        let queue = scratch("needles-charts-queue");
        let pattern = here.join("kept-mittens.md");
        fs::write(
            &pattern,
            "# Kept mittens\n\n## Cuff\n\n![Cuff chart](chart-kept-mittens.png)\n\nRows.\n",
        )
        .expect("pattern");
        fs::write(here.join("chart-kept-mittens.png"), b"png-bytes").expect("chart");
        let parsed = Parsed {
            kind: "needles",
            verb: "push",
            inputs: vec![pattern],
            names: Vec::new(),
            options: Vec::new(),
            reader: None,
        };
        let kept = keep(&queue, &parsed, "N111").expect("kept");
        fs::remove_dir_all(&here).expect("the pattern's folder is gone");

        let mut line = parcel(&queue, &kept).expect("a parcel").line;
        assert_eq!(
            line.len(),
            3,
            "the chart is not a pattern of its own: {line:?}"
        );
        line.push("--sim".to_owned());
        crate::needles::command(&line[1..]).expect("sent to the simulator");
        let root = kobo_sim::simulated_data_root("needles");
        let chart = fs::read(root.join("chart-kept-mittens.png"));
        let _ = fs::remove_file(root.join("chart-kept-mittens.png"));
        let _ = fs::remove_file(root.join("pattern-kept-mittens.md"));
        let _ = fs::remove_dir_all(&queue);
        assert_eq!(chart.expect("the chart reached the shelf"), b"png-bytes");
    }

    #[test]
    fn a_send_the_reader_refused_waits_for_the_owner_and_says_why() {
        let here = scratch("refused");
        let queue = here.join("queue");
        let (harbour, _) = photos(&here);
        let parsed = Parsed {
            kind: "musicstand",
            verb: "push",
            inputs: vec![harbour],
            names: Vec::new(),
            options: Vec::new(),
            reader: None,
        };
        keep(&queue, &parsed, "N111").expect("kept");
        let refuse = |_: &Parcel, _: Duration| -> Result<Saved, Missed> {
            Err(Missed::Refused("Music Stand is not installed.".to_owned()))
        };
        sync_only(&queue, Duration::from_secs(600), to("N111", false), refuse);
        let [kept] = waiting(&queue).try_into().expect("still waiting");
        assert_eq!(
            kept.app.as_ref().and_then(|send| send.refused.as_deref()),
            Some("Music Stand is not installed.")
        );

        let mut asked = 0;
        sync_only(
            &queue,
            Duration::from_secs(600),
            to("N111", false),
            |_, _| {
                asked += 1;
                Ok(Saved::New(String::new()))
            },
        );
        assert_eq!(asked, 0, "the watcher tried a refusal again");
        sync_only(
            &queue,
            Duration::from_secs(600),
            to("N111", true),
            |_, _| {
                asked += 1;
                Ok(Saved::New(String::new()))
            },
        );
        assert_eq!(asked, 1, "kobo queue send did not try it again");
        assert!(waiting(&queue).is_empty());
        let _ = fs::remove_dir_all(&here);
    }

    #[test]
    fn a_notes_folder_is_read_where_it_is_and_one_note_travels_in_a_folder_of_its_own() {
        let here = scratch("vault");
        let queue = here.join("queue");
        let notes = here.join("Notes");
        fs::create_dir_all(&notes).expect("notes");
        fs::write(notes.join("Tides.md"), "# Tides").expect("note");
        let folder = Parsed {
            kind: "vault",
            verb: "push",
            inputs: vec![notes.clone()],
            names: Vec::new(),
            options: words(&["--exclude", "Private"]),
            reader: None,
        };
        let kept = keep(&queue, &folder, "N111").expect("kept");
        assert_eq!(kept.title, "Notes in Notes for Vault");
        let line = parcel(&queue, &kept).expect("parcel").line;
        assert_eq!(
            line,
            vec![
                "vault".to_owned(),
                "push".to_owned(),
                fs::canonicalize(&notes)
                    .expect("real")
                    .display()
                    .to_string(),
                "--exclude".to_owned(),
                "Private".to_owned(),
            ]
        );

        let one = Parsed {
            kind: "vault",
            verb: "push",
            inputs: vec![notes.join("Tides.md")],
            names: Vec::new(),
            options: Vec::new(),
            reader: None,
        };
        let kept = keep(&queue, &one, "N111").expect("kept");
        assert_eq!(kept.title, "Tides.md for Vault");
        let line = parcel(&queue, &kept).expect("parcel").line;
        assert_eq!(
            line,
            vec![
                "vault".to_owned(),
                "push".to_owned(),
                kept.file(&queue).display().to_string()
            ]
        );
        assert!(kept.file(&queue).join("Tides.md").is_file());
        let _ = fs::remove_dir_all(&here);
    }

    #[test]
    fn a_record_changed_to_ask_for_another_command_or_option_is_never_run() {
        let here = scratch("tampered");
        let queue = here.join("queue");
        let (harbour, _) = photos(&here);
        let parsed = Parsed {
            kind: "frame",
            verb: "push",
            inputs: vec![harbour],
            names: Vec::new(),
            options: Vec::new(),
            reader: None,
        };
        let kept = keep(&queue, &parsed, "N111").expect("kept");
        let mut changed = kept.clone();
        changed.app.as_mut().expect("app").options = words(&["--device", "192.0.2.9"]);
        assert!(parcel(&queue, &changed).is_err());
        let mut changed = kept.clone();
        changed.app.as_mut().expect("app").verb = "restore".to_owned();
        assert!(parcel(&queue, &changed).is_err());
        let mut changed = kept;
        changed.app.as_mut().expect("app").options = words(&["--album", "--replace"]);
        assert!(parcel(&queue, &changed).is_err());
        let _ = fs::remove_dir_all(&here);
    }

    #[test]
    fn photos_chosen_for_removal_wait_by_id_and_go_to_frame_s_remove_command() {
        let here = scratch("rm");
        let queue = here.join("queue");
        let line = words(&["frame", "rm", "photo-a1", "photo-b2", "--reader", "Clara"]);
        let parsed = parse(&line).expect("a removal that can wait");
        assert_eq!(parsed.names, words(&["photo-a1", "photo-b2"]));
        assert!(parse(&words(&["frame", "rm", "../photo", "--reader", "Clara"])).is_none());
        assert!(parse(&words(&["frame", "rm", "--reader", "Clara"])).is_none());
        let kept = keep(&queue, &parsed, "N111").expect("kept");
        assert_eq!(kept.title, "2 photos to take off Frame");
        let [listed] = waiting(&queue).try_into().expect("waiting");
        assert_eq!(
            parcel(&queue, &listed).expect("parcel").line,
            words(&["frame", "rm", "photo-a1", "photo-b2"])
        );
        let mut changed = listed;
        changed.app.as_mut().expect("app").names = words(&["--sim"]);
        assert!(parcel(&queue, &changed).is_err());
        let _ = fs::remove_dir_all(&here);
    }

    #[test]
    fn a_reader_that_went_back_to_sleep_is_tried_again_and_one_that_said_no_is_not() {
        let parcel = Parcel {
            title: "2 photos for Frame".to_owned(),
            site: None,
            url: None,
            file_name: String::new(),
            held: delivery::Held::App,
            bytes: Vec::new(),
            line: Vec::new(),
        };
        let ended = |code: i32, said: &str| Ran::Ended {
            code: Some(code),
            said: said.to_owned(),
        };
        assert_eq!(
            judged(ended(0, ""), &parcel, || true),
            Ok(Saved::New("2 photos for Frame".to_owned()))
        );
        assert!(matches!(
            judged(
                ended(i32::from(console::EXIT_TARGET), "kobo: no answer\n"),
                &parcel,
                || true
            ),
            Err(Missed::Away(_))
        ));
        assert!(matches!(
            judged(ended(1, "kobo: lost the connection\n"), &parcel, || false),
            Err(Missed::Away(_))
        ));
        assert_eq!(
            judged(
                ended(
                    1,
                    "Reading photos…\nkobo: Frame is not installed on this reader\n"
                ),
                &parcel,
                || true
            ),
            Err(Missed::Refused(
                "Frame is not installed on this reader".to_owned()
            ))
        );
        assert!(matches!(
            judged(Ran::TimedOut, &parcel, || true),
            Err(Missed::Away(_))
        ));
    }

    #[test]
    fn a_kept_send_says_what_is_waiting_in_the_words_a_kept_book_uses() {
        assert_eq!(
            kept_words("2 photos for Frame", 2048, delivery::AWAY),
            format!(
                "Waiting for your Kobo: 2 photos for Frame (2 KB). {} {}",
                delivery::AWAY,
                crate::books::GOES_LATER
            )
        );
        assert_eq!(
            kept_words("Notes in Notes for Vault", 0, ""),
            format!(
                "Waiting for your Kobo: Notes in Notes for Vault. {}",
                crate::books::GOES_LATER
            )
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_kept_command_that_runs_too_long_is_stopped_and_what_it_said_is_kept() {
        let said = run(
            Path::new("/bin/sh"),
            &words(&["-c", "echo 'kobo: no room' >&2; exit 4"]),
            Duration::from_secs(10),
        );
        assert_eq!(
            said,
            Ran::Ended {
                code: Some(4),
                said: "kobo: no room\n".to_owned()
            }
        );
        let started = Instant::now();
        assert_eq!(
            run(
                Path::new("/bin/sh"),
                &words(&["-c", "sleep 30"]),
                Duration::from_millis(300)
            ),
            Ran::TimedOut
        );
        assert!(started.elapsed() < Duration::from_secs(10));
        // Something it started that outlives it, holding its output open,
        // is not waited for.
        let started = Instant::now();
        assert_eq!(
            run(
                Path::new("/bin/sh"),
                &words(&["-c", "sleep 30 & echo 'kobo: gone' >&2; exit 1"]),
                Duration::from_secs(20),
            ),
            Ran::Ended {
                code: Some(1),
                said: "kobo: gone\n".to_owned()
            }
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
