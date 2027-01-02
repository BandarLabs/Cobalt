//! `kobo queue folder`: a folder on this computer whose new files go to the
//! reader by themselves.
//!
//! Every browser can save the page it is showing, and none can be asked to
//! send it anywhere. So the owner chooses a folder, saves pages into it, and
//! the watcher that already sends what waits looks in it as well. A page is
//! made into the same book `kobo clip` makes, an EPUB goes to Books as
//! `kobo send` sends it, and both wait in the same queue.
//!
//! It is off until a folder is chosen. Only that folder is read, never the
//! folders inside it, and nothing in it is moved, changed or deleted. What
//! was there already when it was chosen stays where it is, because choosing
//! a folder is not asking for everything ever saved in it. It reads files a
//! browser saved and nothing a browser keeps: no history, no tabs, no
//! cookies.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use super::clip::{self, Source};
use super::clip_delivery::{self as delivery, KeptBook};
use super::console;
use super::queue::{Agent, Background};

/// Where the chosen folder and what has been taken from it are written
/// down, beside the watcher's own state.
const FILE: &str = "folder.json";

/// How many files one look takes. A page can take a minute when its pictures
/// come from a slow site, and the watcher has a reader to look for as well.
const AT_ONCE: usize = 4;

/// How long a file somebody began on is left to them. Past it they are taken
/// to have been stopped half way, and the file is begun again.
const BEGUN_FOR: u64 = 15 * 60;

/// The kinds of file taken from the folder. Anything else in it is left
/// alone: a folder downloads land in holds much that no reader opens.
const TAKEN: [&str; 5] = ["epub", "html", "htm", "xhtml", "webarchive"];

/// The endings a browser gives a file it is still writing.
const UNFINISHED: [&str; 4] = [".download", ".part", ".crdownload", ".tmp"];

const HELP: &str = "New web pages and EPUB books saved in this folder go to your Kobo by \
                    themselves. Files already in it, and folders inside it, are left alone.";

/// What is known of one file in the folder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Known {
    bytes: u64,
    modified: u64,
    state: State,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum State {
    /// Seen once. It is taken at the next look if it has not grown since.
    Seen,
    /// Being taken since this moment.
    Begun(u64),
    /// Taken, refused, or there before the folder was chosen.
    Done,
}

/// The folder the owner chose, and what has been taken from it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Chosen {
    folder: PathBuf,
    /// Why it could not be read at the last look.
    problem: Option<String>,
    files: BTreeMap<String, Known>,
}

impl Chosen {
    fn load(path: &Path) -> Option<Self> {
        let record: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        let files = record
            .get("files")
            .and_then(Value::as_object)
            .map(|files| {
                files
                    .iter()
                    .filter_map(|(name, known)| {
                        let number = |key: &str| known.get(key).and_then(Value::as_u64);
                        let state = match known.get("state").and_then(Value::as_str)? {
                            "seen" => State::Seen,
                            "begun" => State::Begun(number("at")?),
                            _ => State::Done,
                        };
                        Some((
                            name.clone(),
                            Known {
                                bytes: number("bytes")?,
                                modified: number("modified")?,
                                state,
                            },
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            folder: PathBuf::from(record.get("folder")?.as_str()?),
            problem: record
                .get("problem")
                .and_then(Value::as_str)
                .map(str::to_owned),
            files,
        })
    }

    fn save(&self, path: &Path) -> Result<(), String> {
        let files: serde_json::Map<String, Value> = self
            .files
            .iter()
            .map(|(name, known)| {
                let mut record = json!({
                    "bytes": known.bytes,
                    "modified": known.modified,
                    "state": match known.state {
                        State::Seen => "seen",
                        State::Begun(_) => "begun",
                        State::Done => "done",
                    },
                });
                if let State::Begun(at) = known.state {
                    record["at"] = json!(at);
                }
                (name.clone(), record)
            })
            .collect();
        let record = json!({
            "folder": self.folder.to_string_lossy(),
            "problem": self.problem,
            "files": files,
        });
        let written = |error: std::io::Error| format!("write {}: {error}", path.display());
        if let Some(parent) = path.parent() {
            delivery::make_private_folder(parent).map_err(written)?;
        }
        let partial = path.with_extension("writing");
        fs::write(&partial, record.to_string())
            .and_then(|()| fs::rename(&partial, path))
            .map_err(written)
    }

    /// Writes down what a look found, unless the owner has turned the folder
    /// off or chosen another in the meantime. A look must not undo that.
    fn save_if_still_chosen(&self, path: &Path) {
        if Self::load(path).is_some_and(|now| now.folder == self.folder) {
            let _ = self.save(path);
        }
    }
}

fn setting_in(clip: &Path) -> PathBuf {
    clip.join(FILE)
}

fn setting() -> PathBuf {
    setting_in(&delivery::config_root().join("clip"))
}

/// One file of the folder that could be taken.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Found {
    name: String,
    bytes: u64,
    modified: u64,
}

/// The files in `folder` itself that could be taken, by name.
fn found_in(folder: &Path) -> std::io::Result<Vec<Found>> {
    let mut found: Vec<Found> = fs::read_dir(folder)?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let lowered = name.to_ascii_lowercase();
            if name.starts_with('.') || UNFINISHED.iter().any(|end| lowered.ends_with(end)) {
                return None;
            }
            let kind = super::prepare::extension(Path::new(&name));
            if !TAKEN.contains(&kind.as_str()) {
                return None;
            }
            // The entry's own metadata, so a link in the folder is not
            // followed to a file the owner did not put there.
            let meta = entry.metadata().ok().filter(fs::Metadata::is_file)?;
            Some(Found {
                name,
                bytes: meta.len(),
                modified: meta.modified().map_or(0, seconds),
            })
        })
        .collect();
    found.sort_by(|a, b| (a.modified, &a.name).cmp(&(b.modified, &b.name)));
    Ok(found)
}

fn seconds(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Why a folder could not be read, and what to do about it.
///
/// A Mac asks before a program reads Desktop, Documents or Downloads, and a
/// program refused there is told only that it is not permitted.
fn unreadable(folder: &Path, error: &std::io::Error) -> String {
    if error.kind() == std::io::ErrorKind::PermissionDenied && cfg!(target_os = "macos") {
        return format!(
            "macOS has not let kobo read {}. Allow it in System Settings > Privacy & Security \
             > Files & Folders, or choose a folder of its own in your home folder, which \
             needs no permission.",
            folder.display()
        );
    }
    format!("{} could not be read: {error}.", folder.display())
}

/// One look at the chosen folder, if there is one: files that have not grown
/// since the last look are put in the queue. Returns what there is to say.
///
/// `clip` is the folder the watcher keeps its own state in.
pub(crate) fn look(clip: &Path, queue: &Path) -> Vec<String> {
    look_with(clip, super::steps::now(), &mut |path| {
        take(queue, path).inspect_err(|why| note_failed(queue, path, why))
    })
}

fn look_with(
    clip: &Path,
    now: u64,
    take: &mut dyn FnMut(&Path) -> Result<String, String>,
) -> Vec<String> {
    let path = setting_in(clip);
    let Some(mut chosen) = Chosen::load(&path) else {
        return Vec::new();
    };
    let before = chosen.clone();
    let found = match found_in(&chosen.folder) {
        Ok(found) => found,
        Err(error) => {
            // Said when it starts and not every half minute after. A folder
            // on a disk that is unplugged comes back with the disk.
            let problem = unreadable(&chosen.folder, &error);
            if chosen.problem.as_deref() == Some(problem.as_str()) {
                return Vec::new();
            }
            chosen.problem = Some(problem.clone());
            chosen.save_if_still_chosen(&path);
            return vec![problem];
        }
    };
    chosen.problem = None;
    chosen
        .files
        .retain(|name, _| found.iter().any(|file| file.name == *name));
    let mut ready = Vec::new();
    for file in &found {
        let same = chosen
            .files
            .get(&file.name)
            .filter(|known| known.bytes == file.bytes && known.modified == file.modified);
        let settled = match same.map(|known| known.state) {
            Some(State::Done) => continue,
            Some(State::Begun(at)) if now.saturating_sub(at) < BEGUN_FOR => continue,
            // An empty file is one a browser has only just made.
            Some(_) => file.bytes > 0,
            None => false,
        };
        if settled && ready.len() < AT_ONCE {
            ready.push(file.clone());
        } else if same.is_none() {
            chosen.files.insert(
                file.name.clone(),
                Known {
                    bytes: file.bytes,
                    modified: file.modified,
                    state: State::Seen,
                },
            );
        }
    }
    if chosen != before {
        chosen.save_if_still_chosen(&path);
    }
    let mut said = Vec::new();
    for file in ready {
        let mark = |chosen: &mut Chosen, state| {
            chosen.files.insert(
                file.name.clone(),
                Known {
                    bytes: file.bytes,
                    modified: file.modified,
                    state,
                },
            );
            chosen.save_if_still_chosen(&path);
        };
        // Written down before it is begun, so a second watcher that starts
        // meanwhile does not make the same book again.
        mark(&mut chosen, State::Begun(now));
        match take(&chosen.folder.join(&file.name)) {
            Ok(title) => said.push(format!(
                "Waiting for your Kobo: {title}, from {}.",
                file.name
            )),
            Err(why) => said.push(format!(
                "{} was not sent. {}",
                file.name,
                console::display(&why)
            )),
        }
        mark(&mut chosen, State::Done);
    }
    said
}

/// Puts one file of the folder in the queue and answers with its title.
///
/// Nothing names a reader, so it goes where an article clipped without one
/// goes: to the saved reader.
fn take(queue: &Path, path: &Path) -> Result<String, String> {
    match super::prepare::extension(path).as_str() {
        "epub" => keep_book(queue, path),
        "webarchive" => {
            let (html, url) = web_archive(path)?;
            keep_article(queue, html, url)
        }
        _ => {
            let bytes = fs::read(path)
                .map_err(|error| format!("{} cannot be read: {error}", path.display()))?;
            let html = kobo_article::page_text(&bytes).map_err(|refusal| refusal.to_string())?;
            match address_in(&html) {
                Some(url) => keep_article(queue, html, url),
                // A page that does not say where it came from has no address
                // to resolve its pictures against or to file it under. Books
                // opens a plain page as it is.
                None => keep_book(queue, path),
            }
        }
    }
}

fn keep_article(queue: &Path, html: String, url: String) -> Result<String, String> {
    let source = Source::Html { html, url };
    let clipping = clip::make(&source, &clip::reader_options())?;
    let article = clip::article_of(&clipping, Some(source.page()));
    delivery::enqueue(queue, &article, None).map(|kept| kept.title)
}

fn keep_book(queue: &Path, path: &Path) -> Result<String, String> {
    let bytes = fs::metadata(path)
        .map_err(|error| format!("{} cannot be read: {error}", path.display()))?
        .len();
    if bytes > super::books::MAX_SEND_BYTES {
        return Err(format!(
            "It is {}, and a send copies files up to {}. Copy it over USB.",
            super::books::size_words(bytes),
            super::books::size_words(super::books::MAX_SEND_BYTES)
        ));
    }
    if super::prepare::extension(path) == "epub" && !begins_as_an_epub(path) {
        return Err("It is not a whole EPUB file. Save it again.".to_owned());
    }
    let name = |part: Option<&std::ffi::OsStr>| {
        part.map(|part| part.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let digest = super::receipts::hash_file(path)?;
    delivery::enqueue_book(
        queue,
        KeptBook {
            source: path,
            title: &name(path.file_stem()),
            file_name: &name(path.file_name()),
            bytes,
            digest: &digest,
            reader: None,
        },
    )
    .map(|_| name(path.file_name()))
}

/// Whether a file is a zip, which every EPUB is. The rest of the format is
/// for Books to judge, since some shops write the first entry their own way.
fn begins_as_an_epub(path: &Path) -> bool {
    use std::io::Read as _;
    let mut head = [0_u8; 4];
    fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok_and(|()| head == *b"PK\x03\x04")
}

fn note_failed(queue: &Path, path: &Path, why: &str) {
    use super::sent_history::{record, Entry, Outcome};
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let kind = if super::prepare::extension(path) == "epub" {
        "book"
    } else {
        "article"
    };
    let mut failed = Entry::now(&name, kind, Outcome::Failed);
    failed.note = Some(console::display(why).to_owned());
    record(queue, &failed);
}

/// The page and its address out of the archive Safari saves a page as.
///
/// It is a property list, which every Mac has the tool to read. Nothing but
/// the page itself is taken from it.
fn web_archive(path: &Path) -> Result<(String, String), String> {
    if !cfg!(target_os = "macos") {
        return Err("Web archives are read on a Mac. Save the page as HTML instead.".to_owned());
    }
    let part = |key: &str| -> Result<Vec<u8>, String> {
        let output = std::process::Command::new("/usr/bin/plutil")
            .args([
                "-extract",
                &format!("WebMainResource.{key}"),
                "raw",
                "-o",
                "-",
                "--",
            ])
            .arg(path)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|error| format!("The web archive could not be opened: {error}."))?;
        if output.status.success() {
            Ok(output.stdout)
        } else {
            Err("The web archive holds no page. Save the page again.".to_owned())
        }
    };
    let encoded = part("WebResourceData")?;
    let bytes = super::frame::base64_decode(&String::from_utf8_lossy(&encoded))?;
    let html = kobo_article::page_text(&bytes).map_err(|refusal| refusal.to_string())?;
    let url = String::from_utf8_lossy(&part("WebResourceURL")?)
        .trim()
        .to_owned();
    if is_web_address(&url) {
        Ok((html, url))
    } else {
        Err("The web archive does not say which page it is. Save the page again.".to_owned())
    }
}

fn is_web_address(url: &str) -> bool {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    rest.is_some_and(|rest| !rest.is_empty())
        && !url
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
}

/// The address a saved page says it came from.
///
/// Browsers write it in a comment at the top. Where one does not, the page
/// itself usually names its own address for search engines, or for the card
/// drawn when it is shared.
fn address_in(html: &str) -> Option<String> {
    let mut end = html.len().min(1024 * 1024);
    while !html.is_char_boundary(end) {
        end -= 1;
    }
    let html = &html[..end];
    saved_from(html)
        .or_else(|| {
            tags(html, "link")
                .find(|tag| {
                    attribute(tag, "rel").is_some_and(|rel| rel.eq_ignore_ascii_case("canonical"))
                })
                .and_then(|tag| attribute(tag, "href"))
        })
        .or_else(|| {
            tags(html, "meta")
                .find(|tag| attribute(tag, "property").is_some_and(|name| name == "og:url"))
                .and_then(|tag| attribute(tag, "content"))
        })
        .map(|url| url.trim().replace("&amp;", "&"))
        .filter(|url| is_web_address(url))
}

/// The address in a comment before the page: `saved from url=(0024)https://`
/// or a line of its own that begins `url:`.
fn saved_from(html: &str) -> Option<String> {
    let mut rest = html;
    // The comments that can hold it come before anything else on the page.
    for _ in 0..4 {
        let start = rest.find("<!--")?;
        if rest[..start].to_ascii_lowercase().contains("<head") {
            return None;
        }
        let comment = &rest[start + 4..];
        let end = comment.find("-->")?;
        let text = &comment[..end];
        if let Some((_, after)) = text.split_once("saved from url=(") {
            if let Some((_, url)) = after.split_once(')') {
                return url.split_whitespace().next().map(str::to_owned);
            }
        }
        if let Some(url) = text
            .lines()
            .find_map(|line| line.trim().strip_prefix("url:"))
        {
            return Some(url.trim().to_owned());
        }
        rest = &comment[end + 3..];
    }
    None
}

/// The inside of every `<name ...>` tag in `html`, in order.
fn tags<'a>(html: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> {
    html.split('<').skip(1).filter_map(move |piece| {
        let tag = piece.split('>').next()?;
        let (word, rest) = tag.split_once(|character: char| character.is_whitespace())?;
        word.eq_ignore_ascii_case(name).then_some(rest)
    })
}

/// The value of one attribute of a tag, quoted either way or not at all.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let mut rest = tag;
    loop {
        let (key, after) = rest.split_once('=')?;
        let key = key.split_whitespace().next_back().unwrap_or_default();
        let after = after.trim_start();
        let (value, next) = match after.chars().next()? {
            quote @ ('"' | '\'') => after[1..].split_once(quote)?,
            _ => after
                .split_once(|character: char| character.is_whitespace())
                .unwrap_or((after, "")),
        };
        if key.eq_ignore_ascii_case(name) {
            return Some(value.to_owned());
        }
        rest = next;
    }
}

/// `kobo queue folder DIR | off | status`.
pub(crate) fn command(arguments: &[String]) -> Result<(), String> {
    let (as_json, words) = super::take_json(arguments);
    match words.as_slice() {
        [] => {
            status(as_json);
            Ok(())
        }
        [word] if word == "status" => {
            status(as_json);
            Ok(())
        }
        [word] if word == "off" && !as_json => off(),
        [folder] if !folder.starts_with('-') && !as_json => choose(Path::new(folder)),
        _ => Err(console::usage(
            "kobo queue folder DIR | off | status [--json]",
        )),
    }
}

/// Whether a folder may be watched. The answer for one that may not says
/// which to choose instead.
fn allowed(folder: &Path, home: Option<&Path>, config: &Path) -> Result<(), String> {
    let advice = "Choose a folder for this, such as \"Send to Kobo\" in your home folder.";
    if !folder
        .components()
        .any(|part| matches!(part, Component::Normal(_)))
    {
        return Err(console::usage(format!("That is the whole disk. {advice}")));
    }
    if home == Some(folder) {
        return Err(console::usage(format!(
            "That is your whole home folder. {advice}"
        )));
    }
    if folder.starts_with(config) || config.starts_with(folder) {
        return Err(console::usage(format!(
            "kobo keeps its own files there. {advice}"
        )));
    }
    Ok(())
}

fn choose(typed: &Path) -> Result<(), String> {
    let made = !typed.exists();
    if made {
        // One folder, and not a path of them: a mistyped parent is a
        // mistake to hear about and not a tree to make.
        fs::create_dir(typed).map_err(|error| {
            console::usage(format!("{} could not be made: {error}.", typed.display()))
        })?;
    }
    let folder = fs::canonicalize(typed)
        .map_err(|error| format!("{} could not be read: {error}.", typed.display()))?;
    if !folder.is_dir() {
        return Err(console::usage(format!(
            "{} is a file. Choose a folder.",
            folder.display()
        )));
    }
    let whole = |path: PathBuf| fs::canonicalize(&path).unwrap_or(path);
    let home = kobo_abi::home_directory().map(whole);
    allowed(&folder, home.as_deref(), &whole(delivery::config_root()))?;
    let already = set_up(&setting(), &folder)?;
    super::queue::watch_by_default();
    println!(
        "{} {}. {HELP}",
        if made {
            "Made and now watching"
        } else {
            "Watching"
        },
        folder.display()
    );
    if already > 0 {
        println!(
            "{already} {} already there {} not sent. To send one: kobo send FILE",
            if already == 1 { "file" } else { "files" },
            if already == 1 { "was" } else { "were" }
        );
    }
    println!("{}", when_it_looks(&Agent::here().state()));
    println!("To stop: kobo queue folder off");
    Ok(())
}

/// Writes the choice down, with everything in the folder now marked as dealt
/// with. Choosing the same folder again keeps what was known of it.
fn set_up(path: &Path, folder: &Path) -> Result<usize, String> {
    if let Some(now) = Chosen::load(path).filter(|now| now.folder == folder) {
        found_in(folder).map_err(|error| unreadable(folder, &error))?;
        now.save(path)?;
        return Ok(0);
    }
    let found = found_in(folder).map_err(|error| unreadable(folder, &error))?;
    let already = found.len();
    Chosen {
        folder: folder.to_path_buf(),
        problem: None,
        files: found
            .into_iter()
            .map(|file| {
                (
                    file.name,
                    Known {
                        bytes: file.bytes,
                        modified: file.modified,
                        state: State::Done,
                    },
                )
            })
            .collect(),
    }
    .save(path)?;
    Ok(already)
}

/// What does the looking, in a sentence that is true on this computer now.
fn when_it_looks(state: &Background) -> String {
    match state {
        Background::On => "It is looked at every half minute while you are logged in.".to_owned(),
        Background::Off => "Background sending is off, so it is looked at only while the Cobalt \
                            window is open or kobo queue watch is running. Turn it on with: \
                            kobo queue background on"
            .to_owned(),
        Background::Unsupported(_) => "It is looked at while the Cobalt window is open or kobo \
                                       queue watch is running."
            .to_owned(),
    }
}

fn off() -> Result<(), String> {
    let path = setting();
    let Some(chosen) = Chosen::load(&path) else {
        // A record that cannot be read is turned off all the same.
        let _ = fs::remove_file(&path);
        println!("No folder is being watched.");
        return Ok(());
    };
    fs::remove_file(&path).map_err(|error| format!("remove {}: {error}", path.display()))?;
    println!(
        "Stopped watching {}. Nothing in it was changed. What is already waiting still goes; \
         kobo queue lists it.",
        chosen.folder.display()
    );
    Ok(())
}

fn status(as_json: bool) {
    let chosen = Chosen::load(&setting());
    let state = Agent::here().state();
    if as_json {
        console::Console::print_json(
            "queue folder",
            &json!({
                "folder": chosen.as_ref().map(|chosen| chosen.folder.to_string_lossy()),
                "problem": chosen.as_ref().and_then(|chosen| chosen.problem.clone()),
                "background": state == Background::On,
            }),
        );
        return;
    }
    let Some(chosen) = chosen else {
        println!(
            "No folder is being watched. Choose one with: kobo queue folder DIR\nNew web \
             pages and EPUB books saved in it then go to your Kobo by themselves."
        );
        return;
    };
    println!("Watching {}. {HELP}", chosen.folder.display());
    if let Some(problem) = chosen.problem {
        println!("{problem}");
    }
    println!("{}", when_it_looks(&state));
    println!("To stop: kobo queue folder off");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A place for the watcher's state and a folder to watch.
    fn scratch(name: &str) -> (PathBuf, PathBuf) {
        let root =
            std::env::temp_dir().join(format!("kobo-drop-folder-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (clip, folder) = (root.join("clip"), root.join("Send to Kobo"));
        fs::create_dir_all(&clip).expect("state");
        fs::create_dir_all(&folder).expect("folder");
        (clip, folder)
    }

    fn done_with(clip: &Path) {
        let _ = fs::remove_dir_all(clip.parent().expect("the scratch folder"));
    }

    /// One look that takes everything it is given, and the names it took.
    fn looked(clip: &Path, now: u64) -> Vec<String> {
        let mut taken = Vec::new();
        look_with(clip, now, &mut |path| {
            let name = path
                .file_name()
                .expect("a name")
                .to_string_lossy()
                .into_owned();
            taken.push(name.clone());
            Ok(name)
        });
        taken
    }

    #[test]
    fn with_no_folder_chosen_nothing_is_read_and_nothing_is_said() {
        let (clip, folder) = scratch("off");
        fs::write(folder.join("page.html"), b"<html>").expect("a page");
        assert!(look(&clip, &clip.join("queue")).is_empty());
        assert!(!clip.join("queue").exists());
        done_with(&clip);
    }

    #[test]
    fn a_new_file_goes_once_it_has_stopped_growing_and_what_was_there_never_does() {
        let (clip, folder) = scratch("new");
        fs::write(folder.join("old.epub"), b"PK").expect("an old book");
        assert_eq!(set_up(&setting_in(&clip), &folder), Ok(1));
        assert!(looked(&clip, 1_000).is_empty());

        fs::write(folder.join("story.html"), b"<html>").expect("half a page");
        assert!(looked(&clip, 1_030).is_empty(), "seen for the first time");
        fs::write(folder.join("story.html"), b"<html><body>").expect("the rest");
        assert!(looked(&clip, 1_060).is_empty(), "it grew");
        assert_eq!(looked(&clip, 1_090), ["story.html"]);
        assert!(looked(&clip, 1_120).is_empty(), "it goes once");
        assert!(folder.join("story.html").is_file(), "it stays where it was");
        done_with(&clip);
    }

    #[test]
    fn hidden_unfinished_and_other_files_and_folders_are_left_alone() {
        let (clip, folder) = scratch("others");
        set_up(&setting_in(&clip), &folder).expect("chosen");
        for name in [
            ".hidden.html",
            "book.epub.crdownload",
            "book.epub.part",
            "invoice.pdf",
            "photo.jpg",
        ] {
            fs::write(folder.join(name), b"x").expect("a file");
        }
        fs::create_dir(folder.join("story_files.html")).expect("a folder");
        fs::write(folder.join("empty.html"), b"").expect("an empty file");
        for now in [1_000, 1_030, 1_060] {
            assert!(looked(&clip, now).is_empty());
        }
        done_with(&clip);
    }

    #[test]
    fn a_file_another_watcher_has_begun_is_left_to_it_until_it_must_have_stopped() {
        let (clip, folder) = scratch("begun");
        set_up(&setting_in(&clip), &folder).expect("chosen");
        fs::write(folder.join("story.html"), b"<html>").expect("a page");
        looked(&clip, 1_000);
        let path = setting_in(&clip);
        let mut chosen = Chosen::load(&path).expect("the setting");
        chosen
            .files
            .get_mut("story.html")
            .expect("it was seen")
            .state = State::Begun(1_000);
        chosen.save(&path).expect("saved");
        assert!(looked(&clip, 1_030).is_empty());
        assert_eq!(looked(&clip, 1_000 + BEGUN_FOR), ["story.html"]);
        done_with(&clip);
    }

    #[test]
    fn turning_it_off_while_a_file_is_taken_leaves_it_off() {
        let (clip, folder) = scratch("stopped");
        let path = setting_in(&clip);
        set_up(&path, &folder).expect("chosen");
        fs::write(folder.join("story.html"), b"<html>").expect("a page");
        looked(&clip, 1_000);
        look_with(&clip, 1_030, &mut |_| {
            fs::remove_file(&path).expect("turned off");
            Ok(String::new())
        });
        assert!(!path.exists());
        done_with(&clip);
    }

    #[test]
    fn a_file_that_cannot_be_sent_is_said_once_with_the_reason() {
        let (clip, folder) = scratch("refused");
        set_up(&setting_in(&clip), &folder).expect("chosen");
        fs::write(folder.join("menu.html"), b"<html>").expect("a page");
        looked(&clip, 1_000);
        let said = look_with(&clip, 1_030, &mut |_| Err("No article found.".to_owned()));
        assert_eq!(said, ["menu.html was not sent. No article found."]);
        assert!(looked(&clip, 1_060).is_empty());
        done_with(&clip);
    }

    #[test]
    fn a_folder_that_has_gone_is_said_once_and_picked_up_when_it_is_back() {
        let (clip, folder) = scratch("gone");
        set_up(&setting_in(&clip), &folder).expect("chosen");
        let away = folder.with_file_name("away");
        fs::rename(&folder, &away).expect("unplugged");
        let nothing = &mut |_: &Path| -> Result<String, String> { panic!("nothing to take") };
        assert_eq!(look_with(&clip, 1_000, nothing).len(), 1);
        assert!(look_with(&clip, 1_030, nothing).is_empty());
        fs::rename(&away, &folder).expect("back");
        assert!(look_with(&clip, 1_060, nothing).is_empty());
        let chosen = Chosen::load(&setting_in(&clip)).expect("still chosen");
        assert_eq!(chosen.problem, None);
        done_with(&clip);
    }

    #[test]
    fn an_epub_waits_as_a_book_and_a_page_with_no_address_as_a_document() {
        let (clip, folder) = scratch("queue");
        let queue = clip.join("queue");
        let novel = folder.join("Middlemarch.epub");
        fs::write(&novel, b"PK\x03\x04 and the rest").expect("a book");
        assert_eq!(take(&queue, &novel), Ok("Middlemarch.epub".to_owned()));
        let page = folder.join("notes.html");
        fs::write(
            &page,
            b"<html><body><p>Only my own notes.</p></body></html>",
        )
        .expect("a page");
        assert_eq!(take(&queue, &page), Ok("notes.html".to_owned()));
        let waiting = delivery::waiting(&queue);
        assert_eq!(waiting.len(), 2);
        assert!(waiting
            .iter()
            .all(|entry| entry.held == delivery::Held::Book && entry.reader.is_none()));
        let broken = folder.join("broken.epub");
        fs::write(&broken, b"<html>Sign in").expect("not a book");
        assert!(take(&queue, &broken).unwrap_err().contains("whole EPUB"));
        done_with(&clip);
    }

    #[test]
    fn a_saved_page_says_where_it_came_from() {
        for (page, address) in [
            (
                "<!DOCTYPE html>\n<!-- saved from url=(0027)https://example.org/a?b=1 -->\n<html>",
                "https://example.org/a?b=1",
            ),
            (
                "<!DOCTYPE html> <html lang=en><!--\n Saved page\n url: https://example.org/story \n saved date: today\n--><head>",
                "https://example.org/story",
            ),
            (
                "<html><head><link rel=\"stylesheet\" href=\"/a.css\"><LINK href='https://example.org/x?a=1&amp;b=2' rel='canonical'></head>",
                "https://example.org/x?a=1&b=2",
            ),
            (
                "<head><meta name=\"author\" content=\"A = B\"><meta property=\"og:url\" content=\"https://example.org/card\">",
                "https://example.org/card",
            ),
        ] {
            assert_eq!(address_in(page).as_deref(), Some(address), "{page}");
        }
        for page in [
            "",
            "<html><head><title>Mine</title></head>",
            "<html><head><link rel=canonical href=\"/relative\"></head>",
            "<html><head><link rel=canonical href=\"file:///Users/me/a.html\"></head>",
            "<!-- url: javascript:alert(1) --><html>",
        ] {
            assert_eq!(address_in(page), None, "{page}");
        }
    }

    #[test]
    fn a_folder_that_holds_everything_or_kobos_own_files_is_refused() {
        let home = Path::new("/home/reader");
        let config = home.join(".config/kobo");
        let may = |folder: &Path| allowed(folder, Some(home), &config);
        assert!(may(&home.join("Send to Kobo")).is_ok());
        assert!(may(Path::new("/")).unwrap_err().contains("whole disk"));
        assert!(may(home).unwrap_err().contains("home folder"));
        assert!(may(&home.join(".config")).is_err());
        assert!(may(&config.join("clip/queue")).is_err());
    }

    #[test]
    fn a_line_it_does_not_know_is_a_usage_mistake() {
        for line in [&["--watch"][..], &["one", "two"], &["off", "--json"]] {
            let words: Vec<String> = line.iter().map(|&word| word.to_owned()).collect();
            let error = command(&words).expect_err("a mistake");
            assert_eq!(
                console::category_of(&error),
                console::EXIT_USAGE,
                "{line:?}"
            );
        }
    }
}
