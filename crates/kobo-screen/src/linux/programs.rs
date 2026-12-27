//! The programs on this computer: what they are called, which of them are
//! browsers, and how a browser is asked to open an address.

use crate::office;
use crate::pdf::papers::unescaped;
use crate::scene;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A program, by the note that was left of it when it was installed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Installed {
    /// What it is called in the list its owner starts it from.
    pub name: String,
    /// Every other name it goes by: its note's, its windows' and its
    /// command's.
    names: Vec<String>,
    /// The command that opens something in it, the something left out.
    command: Vec<String>,
    pub is_browser: bool,
    /// Whether it opens PDFs.
    pub is_viewer: bool,
}

/// Every program there is a note of.
#[must_use]
pub fn all() -> Vec<Installed> {
    let mut seen = HashSet::new();
    folders()
        .into_iter()
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ending| ending == "desktop"))
        // One kept by the owner stands in for the system's of the same name.
        .filter(|path| seen.insert(path.file_name().map(ToOwned::to_owned)))
        .filter_map(|path| {
            let id = path.file_stem()?.to_string_lossy().into_owned();
            Installed::from(&id, &fs::read_to_string(&path).ok()?)
        })
        .collect()
}

/// Where programs keep what is their owner's.
fn data_folder() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME").map_or_else(
        || {
            let home = std::env::var_os("HOME").map(PathBuf::from);
            home.unwrap_or_default().join(".local/share")
        },
        PathBuf::from,
    )
}

/// Where such notes are kept, the owner's own first.
fn folders() -> Vec<PathBuf> {
    let own = data_folder();
    let shared = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|folders| !folders.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    let mut folders = vec![own.clone()];
    folders.extend(shared.split(':').map(PathBuf::from));
    folders.extend([
        own.join("flatpak/exports/share"),
        PathBuf::from("/var/lib/flatpak/exports/share"),
        PathBuf::from("/var/lib/snapd/desktop"),
    ]);
    folders
        .into_iter()
        .map(|folder| folder.join("applications"))
        .collect()
}

impl Installed {
    fn from(id: &str, note: &str) -> Option<Self> {
        // Only the first part is about the program. The others are things it
        // can be asked to do.
        let mut lines = note.lines().map(str::trim);
        lines.find(|line| *line == "[Desktop Entry]")?;
        let mut own = Self {
            names: vec![id.to_owned()],
            ..Self::default()
        };
        for line in lines.take_while(|line| !line.starts_with('[')) {
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match name.trim() {
                "Name" => value.clone_into(&mut own.name),
                "StartupWMClass" => own.names.push(value.to_owned()),
                // What a program opens is how the desktop itself knows a
                // browser, and so the ones nobody here has heard of are known.
                "MimeType" => {
                    let opens = |one: &str| value.split(';').any(|kind| kind.trim() == one);
                    own.is_browser = opens("x-scheme-handler/https");
                    own.is_viewer = opens("application/pdf");
                }
                "Exec" => own.command = parts(value),
                _ => {}
            }
        }
        // What stands for the thing to open goes, and so do the marks a
        // sandbox puts round it.
        own.command
            .retain(|part| !(part.starts_with("@@") || part.len() == 2 && part.starts_with('%')));
        let called = Path::new(own.command.first()?).file_name()?;
        let called = called.to_string_lossy().into_owned();
        // One in a sandbox is started by a command that starts every other.
        if !matches!(called.as_str(), "env" | "flatpak" | "snap" | "sh") {
            own.names.push(called);
        }
        (!own.name.is_empty()).then_some(own)
    }

    #[must_use]
    pub fn is(&self, app: &str) -> bool {
        let mut names = self.names.iter().chain([&self.name]);
        !app.is_empty() && names.any(|name| scene::is_same(name, app))
    }

    /// Opens an address in it, in the one of it that `process` is when there
    /// is one.
    #[must_use]
    pub fn open(&self, address: &str, process: u32) -> bool {
        let running = started(process);
        let command = match self.running(process) {
            Some(program) => vec![program],
            None => self.command.clone(),
        };
        let Some((program, arguments)) = command.split_first() else {
            return false;
        };
        let mut command = Command::new(program);
        command.args(arguments).args(profile(&running)).arg(address);
        start(command)
    }

    /// Whether a file is this program's own, by what it is called. Firefox from
    /// its makers is started as `firefox` and runs from `firefox-bin`.
    fn is_run_from(&self, file: &Path) -> bool {
        let called = file.file_name().unwrap_or_default().to_string_lossy();
        let called = called.to_lowercase();
        let called = called.strip_suffix("-bin").unwrap_or(&called);
        let mut names = self.names.iter();
        !called.is_empty() && names.any(|name| name.to_lowercase().contains(called))
    }

    /// The file that a process is run from, when it can be run again from
    /// there. The same browser may be here twice, installed and unpacked in
    /// somebody's own folder, and an address given to the wrong one opens a
    /// second browser.
    fn running(&self, process: u32) -> Option<String> {
        let file = fs::read_link(format!("/proc/{process}/exe")).ok()?;
        // One in a box of its own is only to be started by what made the box.
        // The number of a process in one is another's out here.
        let is_boxed = file.starts_with("/snap") || file.starts_with("/app") || !file.exists();
        let is_own = self.is_run_from(&file);
        (is_own && !is_boxed).then(|| file.to_string_lossy().into_owned())
    }
}

/// The programs that are running, by the names of their files, and their
/// numbers.
#[must_use]
pub fn running() -> Vec<(String, u32)> {
    let processes = fs::read_dir("/proc").into_iter().flatten();
    processes
        .filter_map(Result::ok)
        .filter_map(|process| {
            let process = process.file_name().to_str()?.parse().ok()?;
            Some((file(process)?, process))
        })
        .collect()
}

/// Opens an address in whatever the owner opens addresses with.
#[must_use]
pub fn open(address: &str) -> bool {
    let mut command = Command::new("xdg-open");
    command.arg(address);
    start(command)
}

fn start(mut command: Command) -> bool {
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Whatever this was started with leave to come forward by is not the
        // browser's.
        .env_remove("DESKTOP_STARTUP_ID")
        .env_remove("XDG_ACTIVATION_TOKEN")
        .spawn();
    let Ok(mut child) = child else {
        return false;
    };
    // It hands the address to the one that is open and ends. Somebody has to
    // see that it did.
    std::thread::spawn(move || child.wait());
    true
}

/// The parts of the command a browser was started with that say whose it is.
fn profile(running: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut words = running.iter().skip(1);
    while let Some(word) = words.next() {
        let has_value = |name: &str| {
            word.strip_prefix(name)
                .is_some_and(|rest| rest.starts_with('='))
        };
        if has_value("--user-data-dir") || has_value("--profile-directory") {
            out.push(word.clone());
        } else if matches!(word.as_str(), "-P" | "-profile" | "--profile") {
            if let Some(value) = words.next() {
                out.extend([word.clone(), value.clone()]);
            }
        }
    }
    out
}

/// What the file that a process is run from is called.
#[must_use]
pub fn file(process: u32) -> Option<String> {
    let file = fs::read_link(format!("/proc/{process}/exe")).ok()?;
    Some(file.file_name()?.to_string_lossy().into_owned())
}

/// How a program that is running was started.
#[must_use]
pub fn started(process: u32) -> Vec<String> {
    let line = fs::read(format!("/proc/{process}/cmdline")).unwrap_or_default();
    let line = String::from_utf8_lossy(&line);
    // One that has written over its own name has spaces between the parts.
    let mark = if line.trim_end_matches('\0').contains('\0') {
        '\0'
    } else {
        ' '
    };
    line.split(mark)
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The PDFs a process has open, or was started with.
#[must_use]
pub fn documents(process: u32) -> Vec<PathBuf> {
    let held = fs::read_dir(format!("/proc/{process}/fd"))
        .into_iter()
        .flatten();
    let held = held
        .filter_map(Result::ok)
        .filter_map(|file| fs::read_link(file.path()).ok());
    let folder = fs::read_link(format!("/proc/{process}/cwd")).unwrap_or_default();
    let named = started(process).into_iter().skip(1).map(|word| {
        let path = word.strip_prefix("file://").map(unescaped);
        folder.join(path.unwrap_or(word))
    });
    let mut out: Vec<PathBuf> = Vec::new();
    for file in held.chain(named) {
        let is_pdf = file
            .extension()
            .is_some_and(|ending| ending.eq_ignore_ascii_case("pdf"));
        if is_pdf && file.is_file() && !out.contains(&file) {
            out.push(file);
        }
    }
    out
}

/// The word processor's document that a window with this title has open. It is
/// not kept open itself: the program was started with it, or it is among the
/// ones its owner opened lately.
#[must_use]
pub fn written_in(process: u32, title: &str) -> Option<PathBuf> {
    let folder = fs::read_link(format!("/proc/{process}/cwd")).unwrap_or_default();
    let named = started(process).into_iter().skip(1).map(|word| {
        let path = word.strip_prefix("file://").map(unescaped);
        folder.join(path.unwrap_or(word))
    });
    let lately = data_folder().join("recently-used.xbel");
    let lately = lately_opened(&fs::read_to_string(lately).unwrap_or_default());
    let is_it = |file: &PathBuf| {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let stem = file.file_stem().unwrap_or_default().to_string_lossy();
        // A program leaves this beside a document for as long as it has it.
        let mark = file.with_file_name(format!(".~lock.{name}#"));
        title.starts_with(&*name) || title == stem && mark.exists()
    };
    named
        .chain(lately)
        .find(|file| office::is_known(file) && is_it(file) && file.is_file())
}

/// The files in the list that programs keep of what was opened, the last one
/// first.
fn lately_opened(list: &str) -> Vec<PathBuf> {
    let Ok(list) = roxmltree::Document::parse(list) else {
        return Vec::new();
    };
    let marks = list
        .descendants()
        .filter(|node| node.has_tag_name("bookmark"));
    let mut files: Vec<(&str, PathBuf)> = marks
        .filter_map(|mark| {
            let path = mark.attribute("href")?.strip_prefix("file://")?;
            let times = ["modified", "visited"].map(|name| mark.attribute(name));
            let when = times.into_iter().flatten().max()?;
            Some((when, PathBuf::from(unescaped(path))))
        })
        .collect();
    files.sort_by(|(one, _), (other, _)| other.cmp(one));
    files.into_iter().map(|(_, file)| file).collect()
}

/// A command as it is written in a note, in its parts.
fn parts(command: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut part = String::new();
    let mut is_quoted = false;
    let mut is_part = false;
    let mut letters = command.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '"' => {
                is_quoted = !is_quoted;
                is_part = true;
            }
            '\\' => part.extend(letters.next()),
            letter if letter.is_whitespace() && !is_quoted => {
                if is_part {
                    out.push(std::mem::take(&mut part));
                }
                is_part = false;
            }
            letter => {
                part.push(letter);
                is_part = true;
            }
        }
    }
    if is_part {
        out.push(part);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = "[Desktop Entry]\nName=Firefox\nName[de]=Firefox\n\
                        Exec=env BAMF_DESKTOP_FILE_HINT=/x.desktop /snap/bin/firefox %u\n\
                        StartupWMClass=firefox_firefox\n\
                        MimeType=text/html;x-scheme-handler/http;x-scheme-handler/https;\n\
                        [Desktop Action new-window]\nExec=/snap/bin/firefox -new-window\n";

    #[test]
    fn the_last_file_opened_is_the_first_in_the_list() {
        let list = r#"<xbel version="1.0">
            <bookmark href="file:///home/a/old.odt" modified="2026-01-02T00:00:00Z" visited="2026-01-03T00:00:00Z"/>
            <bookmark href="file:///home/a/On%20Herons.odt" modified="2026-02-02T00:00:00Z"/>
            <bookmark href="https://example.org/a" modified="2026-03-02T00:00:00Z"/></xbel>"#;
        let files = lately_opened(list);
        assert_eq!(
            files,
            [
                PathBuf::from("/home/a/On Herons.odt"),
                PathBuf::from("/home/a/old.odt")
            ]
        );
    }

    #[test]
    fn a_browser_is_known_by_what_it_opens_and_goes_by_all_its_names() {
        let browser = Installed::from("firefox_firefox", NOTE).unwrap();
        assert!(browser.is("firefox") && browser.is("Firefox") && browser.is("firefox_firefox"));
        assert!(!browser.is("env") && !browser.is("") && !browser.is("Files"));
        assert_eq!(browser.command.last().unwrap(), "/snap/bin/firefox");
        assert_eq!(browser.name, "Firefox");
        assert!(browser.is_browser);
        let editor = NOTE.replace("x-scheme-handler/http", "x-scheme-handler/trash");
        assert!(!Installed::from("editor", &editor).unwrap().is_browser);
    }

    #[test]
    fn a_command_in_a_note_is_taken_apart_where_it_says() {
        assert_eq!(
            parts("\"/opt/My Browser/run\" --class=\"a b\" %U"),
            ["/opt/My Browser/run", "--class=a b", "%U"]
        );
        let sandboxed = NOTE.replace(
            "env BAMF_DESKTOP_FILE_HINT=/x.desktop /snap/bin/firefox %u",
            "/usr/bin/flatpak run --file-forwarding org.mozilla.firefox @@u %u @@",
        );
        let browser = Installed::from("org.mozilla.firefox", &sandboxed).unwrap();
        assert_eq!(
            browser.command,
            [
                "/usr/bin/flatpak",
                "run",
                "--file-forwarding",
                "org.mozilla.firefox"
            ]
        );
        assert!(!browser.is("flatpak"));
    }

    #[test]
    fn a_browser_is_known_by_the_file_it_runs_from() {
        let entry = "[Desktop Entry]\nName=Firefox\nExec=firefox %u\n\
                     MimeType=x-scheme-handler/https;\n";
        let browser = Installed::from("firefox", entry).unwrap();
        assert!(browser.is_run_from(Path::new("/home/a/firefox/firefox-bin")));
        assert!(browser.is_run_from(Path::new("/usr/lib/firefox/firefox")));
        assert!(!browser.is_run_from(Path::new("/opt/google/chrome/chrome")));
        assert!(!browser.is_run_from(Path::new("/")));
    }

    #[test]
    fn an_address_goes_to_the_profile_that_is_open() {
        let words = |line: &str| line.split(' ').map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(
            profile(&words(
                "chrome --user-data-dir=/a --no-first-run --profile-directory=Work b"
            )),
            ["--user-data-dir=/a", "--profile-directory=Work"]
        );
        assert_eq!(
            profile(&words("firefox --profile /p x")),
            ["--profile", "/p"]
        );
        assert!(profile(&words("firefox")).is_empty());
    }
}
