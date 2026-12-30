//! The programs whose windows are on the screen.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What programs are called, by the files they are run from, where that is not
/// what their owner knows them by.
const CALLED: &[(&str, &str)] = &[
    ("acrobat", "Adobe Acrobat"),
    ("acrord32", "Adobe Acrobat"),
    ("brave", "Brave"),
    ("chrome", "Google Chrome"),
    ("cmd", "Terminal"),
    ("code", "Visual Studio Code"),
    ("conhost", "Terminal"),
    ("excel", "Excel"),
    ("explorer", "File Explorer"),
    ("firefox", "Firefox"),
    ("librewolf", "LibreWolf"),
    ("msedge", "Microsoft Edge"),
    ("notepad", "Notepad"),
    ("olk", "Outlook"),
    ("onenote", "OneNote"),
    ("openconsole", "Terminal"),
    ("opera", "Opera"),
    ("outlook", "Outlook"),
    ("powerpnt", "PowerPoint"),
    ("powershell", "Terminal"),
    ("pwsh", "Terminal"),
    ("soffice.bin", "LibreOffice"),
    ("sumatrapdf", "SumatraPDF"),
    ("vivaldi", "Vivaldi"),
    ("windowsterminal", "Terminal"),
    ("winword", "Word"),
    ("wordpad", "WordPad"),
];

const BROWSERS: &[&str] = &[
    "brave",
    "chrome",
    "chromium",
    "firefox",
    "librewolf",
    "msedge",
    "opera",
    "vivaldi",
    "waterfox",
    "zen",
];

/// The program that has the windows of others that came from the store.
const HOST: &str = "applicationframehost";

/// The programs that are running, by their numbers.
#[derive(Debug, Default)]
pub struct Programs {
    files: HashMap<u32, String>,
}

impl Programs {
    /// The file a program is run from, without its folder and its ending.
    pub fn file(&mut self, process: u32) -> String {
        if !self.files.contains_key(&process) {
            self.files = running();
            // One that cannot be found is not looked for every time.
            self.files.entry(process).or_default();
        }
        self.files.get(&process).cloned().unwrap_or_default()
    }
}

#[must_use]
pub fn is_browser(file: &str) -> bool {
    BROWSERS.contains(&file)
}

/// Whether the last part of a window's name is its program's, which may have
/// its maker's before it, or after it which of several programs in one it is.
#[must_use]
pub fn is_own_name(last: &str, app: &str) -> bool {
    ["", "Mozilla ", "Microsoft "].iter().any(|maker| {
        let name = last.strip_prefix(maker);
        name.is_some_and(|name| {
            let after = name.strip_prefix(app);
            crate::scene::is_same(name, app) || after.is_some_and(|after| after.starts_with(' '))
        })
    })
}

/// A page's name without what one browser puts after it: how many more are
/// open in the window, and whose browser it is.
#[must_use]
pub fn without_count(name: &str) -> &str {
    let bare = name.rsplit_once(" - ").filter(|(_, whose)| {
        let number = whose.strip_prefix("Profile ").map(str::parse::<u32>);
        matches!(*whose, "Personal" | "Work") || matches!(number, Some(Ok(_)))
    });
    let bare = bare.map_or(name, |(page, _)| page);
    bare.strip_suffix(" more pages")
        .or_else(|| bare.strip_suffix(" more page"))
        .and_then(|rest| rest.rsplit_once(" and "))
        .filter(|(_, count)| count.parse::<u32>().is_ok())
        .map_or(bare, |(page, _)| page)
}

/// What a program is called, by its file and the name of its window.
#[must_use]
pub fn called(file: &str, title: &str) -> String {
    if file.is_empty() || file == HOST {
        let last = title.rsplit(" - ").next().unwrap_or(title);
        return last.trim().to_owned();
    }
    let known = CALLED.iter().find(|(own, _)| *own == file);
    known.map_or_else(|| file.to_owned(), |(_, name)| (*name).to_owned())
}

fn running() -> HashMap<u32, String> {
    let answer = quiet("tasklist").args(["/FO", "CSV", "/NH"]).output();
    let answer = answer.map(|answer| answer.stdout).unwrap_or_default();
    listed(&String::from_utf8_lossy(&answer))
}

fn listed(list: &str) -> HashMap<u32, String> {
    let read = |line: &str| {
        let mut parts = line.trim().trim_matches('"').split("\",\"");
        let file = parts.next()?.to_lowercase();
        let file = file.strip_suffix(".exe").unwrap_or(&file).to_owned();
        Some((parts.next()?.parse().ok()?, file))
    };
    list.lines().filter_map(read).collect()
}

/// A command that opens no window of its own.
#[must_use]
pub fn quiet(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(NO_WINDOW);
    }
    command
}

/// Whether an address is safe to give to another program: a web address, and
/// nothing in it that a command would take for something else.
fn is_plain(address: &str) -> bool {
    let is_web = address.starts_with("https://") || address.starts_with("http://");
    is_web
        && address
            .chars()
            .all(|letter| letter.is_ascii_graphic() && !matches!(letter, '"' | '\\' | '<' | '>'))
}

/// Opens an address in a browser, or in its owner's own when that cannot be
/// found, and says whether it could.
#[must_use]
pub fn open(address: &str, browser: Option<&str>) -> bool {
    if !is_plain(address) {
        return false;
    }
    let mut command = if let Some(file) = browser.and_then(installed) {
        quiet(file)
    } else {
        let mut command = quiet("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    };
    command.arg(address).stdout(Stdio::null()).spawn().is_ok()
}

/// Where a program is, which Windows keeps a list of.
fn installed(file: &str) -> Option<PathBuf> {
    ["HKCU", "HKLM"].iter().find_map(|root| {
        let place =
            format!("{root}\\Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{file}.exe");
        let answer = quiet("reg").args(["query", &place, "/ve"]).output().ok()?;
        kept(&String::from_utf8_lossy(&answer.stdout)).filter(|file| file.is_file())
    })
}

/// The value in an answer of Windows' own to what it keeps in a place.
fn kept(answer: &str) -> Option<PathBuf> {
    let value = answer
        .lines()
        .find_map(|line| line.split_once("REG_SZ"))?
        .1
        .trim()
        .trim_matches('"');
    (!value.is_empty()).then(|| PathBuf::from(value))
}

/// The document with this name that was opened last. Windows keeps a note of
/// where each one is.
#[must_use]
pub fn lately_opened(name: &str) -> Option<PathBuf> {
    let notes = PathBuf::from(std::env::var_os("APPDATA")?).join("Microsoft\\Windows\\Recent");
    let bare = Path::new(name).file_stem()?.to_str()?;
    // A note has the document's ending in its name only where Windows shows
    // endings, and says in itself which document it is of.
    [name, bare].iter().find_map(|note| {
        let note = std::fs::read(notes.join(format!("{note}.lnk"))).ok()?;
        leads_to(&note).filter(|file| {
            let own = file.file_name();
            own.is_some_and(|own| own.eq_ignore_ascii_case(name)) && file.is_file()
        })
    })
}

/// Where a note of that kind leads: a number for what is in it, sometimes a
/// list of folders, and then the address in one of two spellings.
fn leads_to(note: &[u8]) -> Option<PathBuf> {
    const HEAD: usize = 76;
    let whole = |at: usize| -> Option<usize> {
        let bytes = note.get(at..at + 4)?;
        let number = u32::from_le_bytes(bytes.try_into().ok()?);
        usize::try_from(number).ok()
    };
    if whole(0)? != HEAD {
        return None;
    }
    let flags = whole(20)?;
    let has_list = flags & 1 != 0;
    if flags & 2 == 0 {
        return None;
    }
    let list = if has_list {
        let bytes = note.get(HEAD..HEAD + 2)?;
        2 + usize::from(u16::from_le_bytes(bytes.try_into().ok()?))
    } else {
        0
    };
    let place = HEAD + list;
    // Only what is on this computer has its whole address here.
    if whole(place + 8)? & 1 == 0 {
        return None;
    }
    let narrow = |at: usize| -> Option<String> {
        let words = note.get(at..)?.split(|byte| *byte == 0).next()?;
        Some(words.iter().map(|byte| char::from(*byte)).collect())
    };
    let wide = |at: usize| -> Option<String> {
        let words = note.get(at..)?.chunks_exact(2);
        let letters: Vec<u16> = words
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .take_while(|letter| *letter != 0)
            .collect();
        String::from_utf16(&letters).ok()
    };
    let path = if whole(place + 4)? >= 0x24 {
        wide(place + whole(place + 28)?)? + &wide(place + whole(place + 32)?)?
    } else {
        narrow(place + whole(place + 16)?)? + &narrow(place + whole(place + 24)?)?
    };
    Some(PathBuf::from(path))
}

/// The names a document may have for a window with this title.
#[must_use]
pub fn names(title: &str) -> Vec<String> {
    let name = [" - ", " \u{2014} "]
        .iter()
        .fold(title, |name, end| name.split(end).next().unwrap_or(name))
        .trim();
    if crate::office::is_known(Path::new(name)) {
        return vec![name.to_owned()];
    }
    // Windows leaves the ending out when its owner has it do so.
    [".docx", ".docm", ".odt"]
        .iter()
        .map(|ending| format!("{name}{ending}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_programs_that_are_running_are_known_by_their_files() {
        let list = "\"System Idle Process\",\"0\",\"Services\",\"0\",\"8 K\"\r\n\
                    \"chrome.exe\",\"4242\",\"Console\",\"1\",\"123,456 K\"\r\n\
                    INFO: nothing\r\n";
        let known = listed(list);
        assert_eq!(known.get(&4242).map(String::as_str), Some("chrome"));
        assert_eq!(known.len(), 2);
        assert_eq!(called("chrome", "Herons - Google Chrome"), "Google Chrome");
        assert_eq!(called("applicationframehost", "Settings"), "Settings");
        assert!(crate::scene::is_secret(&called("", "Settings")));
    }

    #[test]
    fn windows_that_commands_are_typed_in_are_not_for_reading() {
        for file in ["cmd", "conhost", "explorer", "pwsh", "windowsterminal"] {
            assert!(crate::scene::is_worked_in(&called(file, "Heron")), "{file}");
        }
        assert!(!crate::scene::is_worked_in(&called("winword", "Heron")));
    }

    #[test]
    fn a_program_is_known_at_the_end_of_a_name_with_or_without_its_maker() {
        assert!(is_own_name("Mozilla Firefox", "Firefox"));
        assert!(is_own_name("Microsoft\u{200b} Edge", "Microsoft Edge"));
        assert!(is_own_name("Word", "Word"));
        assert!(is_own_name("LibreOffice Writer", "LibreOffice"));
        assert!(!is_own_name("Wikipedia", "Firefox"));
    }

    #[test]
    fn how_many_more_pages_are_open_is_no_part_of_the_name_of_one() {
        for name in [
            "Herons and 2 more pages - Personal",
            "Herons and 1 more page - Work",
            "Herons - Personal",
            "Herons",
        ] {
            assert_eq!(without_count(name), "Herons", "{name}");
        }
        let own = "Herons and many more pages";
        assert_eq!(without_count(own), own);
    }

    #[test]
    fn only_a_web_address_is_given_to_a_browser() {
        assert!(is_plain("https://example.org/a?b=1&c=%20d#e"));
        for address in [
            "file:///C:/Windows",
            "C:\\Windows\\notepad.exe",
            "https://example.org/\" --run",
            "https://example.org/a b",
            "--help",
        ] {
            assert!(!is_plain(address), "{address}");
        }
    }

    #[test]
    fn where_a_browser_is_is_read_from_what_windows_answers() {
        let answer = "\r\nHKEY_LOCAL_MACHINE\\Software\\x\r\n    (Default)    REG_SZ    \
                      C:\\Program Files\\Google\\chrome.exe\r\n\r\n";
        let file = PathBuf::from("C:\\Program Files\\Google\\chrome.exe");
        assert_eq!(kept(answer), Some(file));
        assert_eq!(kept("ERROR: not there"), None);
    }

    /// A note of where a document is, as Windows writes one.
    fn note(path: &str, is_wide: bool) -> Vec<u8> {
        let number = |value: usize| u32::try_from(value).unwrap().to_le_bytes();
        let mut out = vec![0; 76];
        out[..4].copy_from_slice(&number(76));
        out[20..24].copy_from_slice(&number(3));
        out.extend([4, 0, 9, 9, 9, 9]);
        let head: usize = if is_wide { 0x24 } else { 0x1c };
        let narrow: Vec<u8> = path.bytes().chain([0]).collect();
        let wide = head + narrow.len() + 1;
        let end = wide + 2 * (path.encode_utf16().count() + 1);
        for value in [end + 2, head, 1, 0, head, 0, head + narrow.len()] {
            out.extend(number(value));
        }
        if is_wide {
            out.extend(number(wide));
            out.extend(number(end));
        }
        out.extend(narrow);
        out.push(0);
        if is_wide {
            for letter in path.encode_utf16().chain([0, 0]) {
                out.extend(letter.to_le_bytes());
            }
        }
        out
    }

    #[test]
    fn a_document_is_found_by_the_note_windows_keeps_of_it() {
        let path = "C:\\Users\\a\\Reiher \u{fc}ber alles.docx";
        assert_eq!(leads_to(&note(path, true)), Some(PathBuf::from(path)));
        let path = "C:\\Users\\a\\Herons.docx";
        assert_eq!(leads_to(&note(path, false)), Some(PathBuf::from(path)));
        // One cut short anywhere leads nowhere, or to a shorter address.
        let whole = note(path, true);
        for end in 0..whole.len() {
            let _ = leads_to(&whole[..end]);
        }
        assert_eq!(leads_to(b"not a note"), None);
    }

    #[test]
    fn a_document_is_known_by_its_window_with_or_without_its_ending() {
        assert_eq!(names("Herons.docx - Saved - Word"), ["Herons.docx"]);
        let writer = "Herons.odt \u{2014} LibreOffice Writer";
        assert_eq!(names(writer), ["Herons.odt"]);
        assert_eq!(
            names("Herons - Word"),
            ["Herons.docx", "Herons.docm", "Herons.odt"]
        );
    }
}
