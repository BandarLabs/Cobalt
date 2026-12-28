//! `kobo mirror on` and what it starts, on a computer without the Mac app.
//!
//! The engine that follows the screen runs in a service of its own and hands
//! pages to `kobo mirror feed`, as the Mac app does. The commands and that
//! service share one small file with what the owner has chosen in it. The
//! service looks at it a few times a second, so there is no door for one
//! program to knock on another's, and what was chosen is still chosen after
//! the computer has been off.

use super::helper::Helper;
use crate::clip_delivery::config_root;
#[cfg(not(windows))]
use crate::queue::{Agent, Background, MIRROR};
use kobo_article::{Fetch as _, Kind, Request, Web};
use kobo_json::{ObjectBuilder, Value};
use kobo_screen::desktop;
use kobo_screen::engine::{Engine, Event, Say, Section, Teller, Turns};
use kobo_screen::lighten::Greys;
use std::fs;
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::PathBuf;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::time::Duration;

/// How often the service looks at what has been chosen.
const LOOKED_AT: Duration = Duration::from_millis(400);

/// How often it is asked whether somebody has logged in to a desktop.
const LOGIN_AWAITED: Duration = Duration::from_secs(3);

/// The largest document that is got from the web, and how long that may take.
const MOST_FETCHED: usize = 64 << 20;
const FETCHED_WITHIN: Duration = Duration::from_secs(60);

/// What the owner has chosen.
#[derive(Clone, Debug, Default, PartialEq)]
struct Choices {
    /// Whether the page that is up stays up.
    held: bool,
    /// Programs left out, by the names their owner knows them by.
    never: Vec<String>,
    /// Whether it was Mirror that had programs let themselves be read, and so
    /// Mirror that has them stop.
    opened: bool,
}

impl Choices {
    fn file() -> PathBuf {
        config_root().join("mirror").join("choices.json")
    }

    fn read() -> Self {
        let text = fs::read_to_string(Self::file()).unwrap_or_default();
        kobo_json::parse(&text)
            .map(|value| Self::from_value(&value))
            .unwrap_or_default()
    }

    fn from_value(value: &Value) -> Self {
        let is = |name: &str| value.get(name).and_then(Value::as_bool) == Some(true);
        let never = value.get("never").and_then(Value::as_array);
        Self {
            held: is("held"),
            never: never
                .unwrap_or_default()
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            opened: is("opened"),
        }
    }

    fn to_value(&self) -> Value {
        let never = self.never.iter().map(|name| Value::from(name.as_str()));
        ObjectBuilder::new()
            .set("held", self.held)
            .set("never", Value::Array(never.collect()))
            .set("opened", self.opened)
            .build()
    }

    fn write(&self) -> Result<(), String> {
        let file = Self::file();
        let failed = |error: std::io::Error| format!("could not write {}: {error}", file.display());
        fs::create_dir_all(file.parent().unwrap_or(&file)).map_err(failed)?;
        // Whoever is reading it meanwhile has the one before.
        let new = file.with_extension("new");
        fs::write(&new, self.to_value().to_json()).map_err(failed)?;
        fs::rename(&new, &file).map_err(failed)
    }
}

/// Does what was asked for, and gives back what there is to say of it.
pub fn tell(words: &[&str]) -> Result<String, String> {
    match words {
        ["on"] => turn_on(),
        ["off"] => turn_off(),
        ["hold"] => hold(true),
        ["follow"] => hold(false),
        ["never", names @ ..] => leave_out(names, true),
        ["allow", names @ ..] => leave_out(names, false),
        _ => Ok(state()),
    }
}

fn turn_on() -> Result<String, String> {
    // With nothing to hand pages to there is nothing to turn on, and why is
    // better said now than in a service's log.
    Helper::paired()?;
    let opened = desktop::let_read(true).map_err(|_| {
        "Mirror could not reach your desktop. Run this in a terminal on the desktop itself."
            .to_owned()
    })?;
    let mut choices = Choices::read();
    choices.held = false;
    choices.opened |= opened;
    choices.write()?;
    keep_running(true)?;
    Ok(format!(
        "Mirror is on. Open Mirror on the reader to see what is open here.\n{}{}",
        to_restart(),
        to_install()
    ))
}

/// Has the system start what follows the screen, now and at every login, or
/// stop it and start it no more.
#[cfg(not(windows))]
fn keep_running(is_on: bool) -> Result<(), String> {
    match Agent::here_for(&MIRROR).set(is_on)? {
        Background::Unsupported(why) if is_on => Err(why),
        _ => Ok(()),
    }
}

#[cfg(windows)]
fn keep_running(is_on: bool) -> Result<(), String> {
    super::startup::set(is_on, &number())
}

/// Whether the system is to start it, whatever has become of it since.
#[cfg(not(windows))]
fn is_kept_running() -> bool {
    Agent::here_for(&MIRROR).state() == Background::On
}

#[cfg(windows)]
fn is_kept_running() -> bool {
    super::startup::is_on()
}

/// What there is to say of documents while there is nothing to read them with.
fn to_install() -> String {
    if cfg!(windows) || kobo_screen::pdf::is_here() {
        return String::new();
    }
    format!("{}\n", super::NO_READER)
}

/// The browsers that have to be started again before they can be read.
fn to_restart() -> String {
    desktop::unread().iter().fold(String::new(), |said, name| {
        said + "Close " + name + " and open it again, so that Mirror can read it.\n"
    })
}

fn turn_off() -> Result<String, String> {
    keep_running(false)?;
    let mut choices = Choices::read();
    if choices.opened {
        // Not being able to is no reason to leave the rest of it on.
        let _ = desktop::let_read(false);
    }
    choices.opened = false;
    choices.held = false;
    choices.write()?;
    // Nobody is keeping the page true any more.
    if let Ok(helper) = Helper::paired() {
        let _ = helper.clear();
    }
    Ok("Mirror is off.\n".to_owned())
}

fn hold(is_held: bool) -> Result<String, String> {
    if !is_running() {
        return Err(if is_kept_running() {
            "Mirror is not running. Start it with kobo mirror on.".to_owned()
        } else {
            "Mirror is off. Turn it on with kobo mirror on.".to_owned()
        });
    }
    let mut choices = Choices::read();
    choices.held = is_held;
    choices.write()?;
    Ok(if is_held {
        "Keeping this page on the reader.\n".to_owned()
    } else {
        "Following this computer again.\n".to_owned()
    })
}

fn leave_out(names: &[&str], is_left_out: bool) -> Result<String, String> {
    let mut choices = Choices::read();
    for named in names {
        let name = desktop::program(named)
            .or_else(|| choices.never.iter().find(|name| name == named).cloned())
            .ok_or_else(|| format!("There is no app called {named} on this computer."))?;
        choices.never.retain(|other| *other != name);
        if is_left_out {
            choices.never.push(name);
        }
    }
    if !names.is_empty() {
        choices.write()?;
    }
    Ok(if choices.never.is_empty() {
        "No apps are left out by you.\n".to_owned()
    } else {
        choices.never.join("\n") + "\n"
    })
}

/// What is going on here, in a sentence.
fn state() -> String {
    if !is_running() {
        return if is_kept_running() {
            "Mirror is on, and is not running. Run kobo mirror on to start it.\n".to_owned()
        } else {
            "Mirror is off on this computer.\n".to_owned()
        };
    }
    if Choices::read().held {
        return "Mirror is on, keeping one page.\n".to_owned();
    }
    format!(
        "Mirror is on, following this computer's screen.\n{}",
        to_restart()
    )
}

/// Where the service leaves its number while it runs. Somebody may be running
/// it from a terminal, which the system that starts services knows nothing of.
fn number() -> PathBuf {
    config_root().join("mirror").join("watch.pid")
}

fn is_running() -> bool {
    let number = fs::read_to_string(number()).unwrap_or_default();
    number.trim().parse().is_ok_and(desktop::is_watching)
}

// MARK: The service

/// What a thread is given to follow a page with. Things on a page are inside
/// other things hundreds deep, and Windows gives a program an eighth of what
/// others do for its first thread.
const DEEP: usize = 64 << 20;

/// `kobo mirror watch`: follows the screen until its owner logs out.
pub fn run() -> Result<(), String> {
    let following = std::thread::Builder::new()
        .stack_size(DEEP)
        .spawn(follow)
        .map_err(|error| format!("start following the screen: {error}"))?;
    following
        .join()
        .unwrap_or_else(|_| Err("Mirror stopped following the screen.".to_owned()))
}

fn follow() -> Result<(), String> {
    desktop::wait(LOGIN_AWAITED);
    let kobo = std::env::current_exe().map_err(|error| format!("find this program: {error}"))?;
    let mut feed = Command::new(kobo)
        .args(["mirror", "feed"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| format!("start kobo mirror feed: {error}"))?;
    let (Some(input), Some(output)) = (feed.stdin.take(), feed.stdout.take()) else {
        return Err("kobo mirror feed could not be spoken to".to_owned());
    };
    let _ = Choices::read().write();
    let _ = fs::write(number(), std::process::id().to_string());
    let (events, heard) = mpsc::channel();
    let turns = Arc::new(Turns::default());
    let teller = Teller {
        events: events.clone(),
        turns: Arc::clone(&turns),
    };
    let scratch = folder()?;
    let desk = desktop::Desktop::open(&teller, scratch.join("papers"), Arc::new(fetch))
        .map_err(|error| format!("Mirror cannot read this desktop: {error}"))?;
    let told = teller.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            hear(&line, &told);
        }
        let _ = told.events.send(Event::Stop);
    });
    std::thread::spawn(move || look_at_choices(&events));
    let mut pages = Pages {
        input,
        folder: scratch,
        count: 0,
    };
    Engine::new(desk, turns, move |say| pages.say(say)).run(&heard);
    let _ = feed.kill();
    let _ = feed.wait();
    Err("Mirror stopped following the screen.".to_owned())
}

/// Gets a document that is open in a browser.
fn fetch(address: &str) -> Option<Vec<u8>> {
    let request = Request {
        address,
        referer: None,
        kind: Kind::Page,
        max_bytes: MOST_FETCHED,
        timeout: FETCHED_WITHIN,
    };
    Web.fetch(&request).ok().map(|answer| answer.body)
}

/// Tells the engine what has been chosen, each time that changes.
fn look_at_choices(events: &Sender<Event>) {
    let mut last = Choices::default();
    loop {
        let now = Choices::read();
        let mut changed = Vec::new();
        if now.never != last.never {
            changed.push(Event::Never(now.never.clone()));
        }
        if now.held != last.held {
            changed.push(Event::Hold(now.held));
        }
        for event in changed {
            if events.send(event).is_err() {
                return;
            }
        }
        last = now;
        std::thread::sleep(LOOKED_AT);
    }
}

/// Passes on what the command says of the reader.
fn hear(line: &str, teller: &Teller) {
    let Ok(said) = kobo_json::parse(line) else {
        return;
    };
    let word = |name: &str| {
        said.get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let event = match word("say").as_str() {
        "watching" => Event::Watching(said.get("watching").and_then(Value::as_bool) == Some(true)),
        "chosen" => Event::Chosen(word("section")),
        "visit" => Event::Visit {
            key: word("key"),
            address: word("address"),
        },
        "return" => Event::Return { key: word("key") },
        "trouble" => return eprintln!("{}", word("why")),
        _ => return,
    };
    // The page being read is not what is wanted any more.
    let _ = if matches!(event, Event::Watching(_)) {
        teller.events.send(event).is_ok()
    } else {
        teller.cut(event)
    };
}

/// Somewhere to put a picture of the screen for the moment it takes to read
/// it back, that nobody else on the computer can look in.
fn folder() -> Result<PathBuf, String> {
    let own = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let folder = own.filter(|folder| folder.is_dir()).map_or_else(
        || config_root().join("mirror"),
        |own| own.join("cobalt-mirror"),
    );
    fs::create_dir_all(&folder)
        .map_err(|error| format!("could not make {}: {error}", folder.display()))?;
    Ok(folder)
}

/// Pages on their way to the command that makes books of them.
struct Pages {
    input: ChildStdin,
    folder: PathBuf,
    count: usize,
}

impl Pages {
    fn say(&mut self, say: Say) {
        let to = |what: &str| ObjectBuilder::new().set("do", what);
        let line = match say {
            Say::Book {
                key,
                title,
                source,
                address,
                html,
                seen,
                place,
                folder,
            } => to("page")
                .set("kind", "book")
                .set("key", key)
                .set("title", title)
                .set("source", source)
                .set("address", address)
                .set("html", html)
                .set(
                    "seen",
                    Value::Array(seen.into_iter().map(Value::from).collect()),
                )
                .set("place", place)
                .set(
                    "folder",
                    folder.map_or_else(String::new, |folder| folder.to_string_lossy().into_owned()),
                )
                .build(),
            Say::Desktop { picture, sections } => {
                // Where a desktop lets nobody have a picture of it, there is
                // the list of what can be read, and with nothing in that there
                // is nothing to put up.
                if picture.is_none() && sections.is_empty() {
                    return self.write(&to("clear").build());
                }
                let picture = picture.unwrap_or_else(|| Greys {
                    bytes: vec![255],
                    width: 1,
                    height: 1,
                });
                let size = |length: usize| u32::try_from(length).unwrap_or(0);
                let (width, height) = (size(picture.width), size(picture.height));
                let file = kobo_image::encode_png_grey(width, height, &picture.bytes)
                    .ok()
                    .and_then(|bytes| self.put(&bytes));
                to("page")
                    .set("kind", "desktop")
                    .set("key", "desktop")
                    .set("title", "Desktop")
                    .set("file", file.unwrap_or_default())
                    .set(
                        "sections",
                        Value::Array(sections.iter().map(section).collect()),
                    )
                    .build()
            }
            Say::Place { key, words } => to("place").set("key", key).set("place", words).build(),
            Say::Word(word) => to("say").set("word", word).build(),
            Say::LetGo => {
                let mut choices = Choices::read();
                choices.held = false;
                let _ = choices.write();
                return;
            }
        };
        self.write(&line);
    }

    fn write(&mut self, line: &Value) {
        let _ = writeln!(self.input, "{}", line.to_json());
        let _ = self.input.flush();
    }

    /// Puts a picture where the command can read it. The last few are kept,
    /// as it may not have got to them yet.
    fn put(&mut self, bytes: &[u8]) -> Option<String> {
        self.count += 1;
        let file = self.folder.join(format!("desktop-{}.png", self.count % 4));
        fs::write(&file, bytes).ok()?;
        Some(file.to_string_lossy().into_owned())
    }
}

fn section(section: &Section) -> Value {
    let [left, top, width, height] = section.area;
    ObjectBuilder::new()
        .set("id", section.id.as_str())
        .set("title", section.title.as_str())
        .set("source", section.source.as_str())
        .set("left", left)
        .set("top", top)
        .set("width", width)
        .set("height", height)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_chosen_is_read_back_as_it_was() {
        let choices = Choices {
            held: true,
            never: vec!["Text Editor".to_owned(), "Files".to_owned()],
            opened: true,
        };
        assert_eq!(Choices::from_value(&choices.to_value()), choices);
        assert_eq!(
            Choices::from_value(&kobo_json::parse("{}").unwrap()),
            Choices::default()
        );
    }

    #[test]
    fn what_the_reader_asks_for_reaches_the_engine() {
        let (events, heard) = mpsc::channel();
        let teller = Teller {
            events,
            turns: Arc::default(),
        };
        for line in [
            r#"{"say":"watching","watching":true}"#,
            r#"{"say":"shown","key":"k"}"#,
            "not JSON",
            r#"{"say":"chosen","page":"desktop","section":"window-7"}"#,
            r#"{"say":"visit","key":"k","address":"https://example.org/"}"#,
        ] {
            hear(line, &teller);
        }
        drop(teller);
        let all: Vec<Event> = heard.iter().collect();
        assert!(matches!(
            all.as_slice(),
            [Event::Watching(true), Event::Chosen(id), Event::Visit { address, .. }]
                if id == "window-7" && address == "https://example.org/"
        ));
    }
}
