//! `kobo mirror`: puts a page in front of whoever is reading.
//!
//! Mirror on the reader shows whatever this computer last handed the
//! Sidekick helper. `show` hands over one page. `feed` hands over page after
//! page for a program that watches the screen, which is how the Mac app uses
//! it: it says what is in front, and this makes the book, fetches its
//! pictures and sends as little as the reader needs.

mod feed;
mod helper;
mod ocr;
mod page;
#[cfg(windows)]
mod startup;
#[cfg(any(target_os = "linux", windows))]
mod watch;

use helper::Helper;
use kobo_mirror_format::{Header, Kind};
use std::fs;
use std::path::Path;

const USAGE: &str = "usage: kobo mirror on|off\n\
                     \x20      kobo mirror hold|follow\n\
                     \x20      kobo mirror never|allow [APP]...\n\
                     \x20      kobo mirror show FILE|URL\n\
                     \x20      kobo mirror clear\n\
                     \x20      kobo mirror ocr [get|remove|--json]\n\
                     \x20      kobo mirror status\n\
                     \x20      kobo mirror watch\n\
                     \x20      kobo mirror feed\n\n\
                     Shows what is open on this computer on the reader, in Mirror. Open Mirror\n\
                     on the reader first. The reader has to be paired, which kobo sidekick init\n\
                     does.\n\n\
                     on      Follows this computer's screen: the article, document or PDF in\n\
                     \x20       front is on the reader too, and changes with it. It starts again\n\
                     \x20       whenever you log in. The screen is read only while Mirror is open\n\
                     \x20       on the reader. A Mac needs Cobalt for Mac, which has the same\n\
                     \x20       switch in its window.\n\
                     off     Stops following the screen.\n\
                     hold    Keeps the page that is on the reader, whatever happens here.\n\
                     follow  Goes back to following the screen after hold.\n\
                     never   Leaves an app out, by its name. Lists the apps left out when no\n\
                     \x20       app is named. Password managers and private browser windows are\n\
                     \x20       always left out.\n\
                     allow   Undoes never.\n\
                     show    A web address, or an EPUB, PDF, Word, OpenDocument, HTML,\n\
                     \x20       Markdown, text, PNG or JPEG file. PDF files need Cobalt for Mac,\n\
                     \x20       or poppler-utils on Linux. Text becomes pages in the reader's own\n\
                     \x20       type. A picture is shown as it is.\n\
                     clear   Takes the page away. The reader keeps a page that is open.\n\
                     ocr     Reads scanned pages, formulas and tables in PDFs, on this Mac.\n\
                     \x20       get downloads the model it uses (658 MB) and remove deletes it.\n\
                     \x20       A download that was stopped goes on from there.\n\
                     \x20       Without it, clean scans are still read, and formulas and tables\n\
                     \x20       are shown as pictures. Needs a Mac with Apple silicon.\n\
                     status  Whether Mirror is on here, and open on the reader.\n\
                     watch   What on starts, on Linux and Windows. Follows the screen until it\n\
                     \x20       is stopped, for a system that will not start it by itself.\n\
                     feed    For programs. Reads one JSON object on each line of its input,\n\
                     \x20       shows what it names, and writes what happens on the reader the\n\
                     \x20       same way. docs/mirror.md lists the objects.\n";

pub fn command(arguments: &[String]) -> Result<(), String> {
    if super::wants_help(arguments) {
        return super::print_command_help(USAGE);
    }
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["show", source] => show(source),
        [word @ ("on" | "off" | "hold" | "follow")] => {
            let said = tell(&[*word])?;
            print!("{}", if said.is_empty() { done(word) } else { &said });
            Ok(())
        }
        ["never", ..] | ["allow", _, ..] => {
            print!("{}", tell(&words)?);
            Ok(())
        }
        ["clear"] => {
            Helper::paired()?.clear()?;
            println!("Mirror has nothing new to show. A page open on the reader stays open.");
            Ok(())
        }
        ["ocr", rest @ ..] => ocr::command(rest),
        ["status"] => status(),
        ["feed"] => feed::run(),
        #[cfg(any(target_os = "linux", windows))]
        ["watch"] => watch::run(),
        #[cfg(not(any(target_os = "linux", windows)))]
        ["watch"] => {
            Err("On a Mac, Cobalt for Mac follows the screen. Run kobo mirror on.".to_owned())
        }
        _ => Err(USAGE.to_owned()),
    }
}

/// What there is to say when the Mac app has done as it was told.
fn done(word: &str) -> &'static str {
    match word {
        "on" => "Mirror is on. Open Mirror on the reader to see what is open here.\n",
        "off" => "Mirror is off.\n",
        "hold" => "Keeping this page on the reader.\n",
        _ => "Following this Mac again.\n",
    }
}

#[cfg(any(target_os = "linux", windows))]
use watch::tell;

/// Has the Mac app change what it is doing, and gives back what it said.
#[cfg(not(any(target_os = "linux", windows)))]
fn tell(words: &[&str]) -> Result<String, String> {
    let program = watcher().ok_or(if cfg!(target_os = "macos") {
        "Following the screen needs Cobalt for Mac, which was not found beside this command.\nkobo mirror show works without it."
    } else {
        "Following the screen needs macOS, Linux or Windows.\nkobo mirror show works on this computer."
    })?;
    let said = std::process::Command::new(program)
        .arg("tell")
        .args(words)
        .output()
        .map_err(|error| format!("start Cobalt for Mac: {error}"))?;
    let words = String::from_utf8_lossy(&said.stdout).into_owned();
    if said.status.success() {
        Ok(words)
    } else {
        Err(words.trim().to_owned())
    }
}

/// The Mac app's own word for what it is doing, in a sentence. Anywhere else
/// it is one already.
fn here(state: &str) -> &str {
    match state.trim() {
        "on" => "Mirror is on, following this Mac's screen.",
        "held" => "Mirror is on, keeping one page.",
        "closed" => "Mirror is on, and Cobalt for Mac is closed. Run kobo mirror on to open it.",
        "off" => "Mirror is off on this Mac.",
        said => said,
    }
}

fn status() -> Result<(), String> {
    if let Ok(state) = tell(&["state"]) {
        println!("{}", here(&state).trim_end());
    }
    let news = Helper::paired()?.news(0, 0)?;
    println!(
        "{}",
        match (news.watching, news.holding) {
            (true, true) => "Mirror is open on the reader and showing a page.",
            (true, false) => "Mirror is open on the reader, with nothing to show.",
            (false, _) => "Mirror is not open on the reader.",
        }
    );
    Ok(())
}

fn show(source: &str) -> Result<(), String> {
    let helper = Helper::paired()?;
    let shown = if kobo_article::address::is_web_address(source) {
        let made = super::clip::make(
            &super::clip::Source::Address(source.to_owned()),
            &page::options(true),
        )?;
        made.into()
    } else {
        from_file(Path::new(source))?
    };
    let header = Header {
        id: page::digest(&shown.bytes),
        key: source.to_owned(),
        title: shown.title.clone(),
        kind: shown.kind,
        ..Header::default()
    };
    helper.show(&header, &shown.bytes)?;
    println!("Showing {} in Mirror.", shown.title);
    if !helper.news(0, 0)?.watching {
        println!("Open Mirror on the reader to see it.");
    }
    Ok(())
}

fn from_file(path: &Path) -> Result<page::Made, String> {
    let bytes = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = path
        .extension()
        .map(|extension| extension.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let words = || {
        String::from_utf8(bytes.clone())
            .map_err(|_| format!("{} is not written in UTF-8", path.display()))
    };
    match extension.as_str() {
        "epub" => Ok(page::Made {
            file_name: format!("{stem}.epub"),
            title: stem,
            kind: Kind::Book,
            bytes,
        }),
        "pdf" => pdf(path, &stem),
        _ if kobo_screen::office::is_known(path) => saved(path, &stem),
        "png" | "jpg" | "jpeg" => page::picture(&bytes, &stem, Kind::Picture),
        "html" | "htm" => page::from_html(&words()?, &stem, "", &kobo_article::Web, true, &[]),
        "md" | "markdown" | "txt" => page::from_html(
            &page::markdown(&words()?),
            &stem,
            "",
            &kobo_article::Web,
            true,
            &[],
        ),
        _ => Err(format!(
            "Mirror shows EPUB, PDF, Word, OpenDocument, HTML, Markdown, text, PNG and JPEG files, and {} is none of them.",
            path.display()
        )),
    }
}

/// Reads a word processor's document.
fn saved(path: &Path, stem: &str) -> Result<page::Made, String> {
    let folder = std::env::temp_dir().join(format!("cobalt-mirror-saved-{}", std::process::id()));
    fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let made = kobo_screen::office::read(path, &folder)
        .ok_or_else(|| format!("{} could not be read.", path.display()))
        .and_then(|written| page::from_folder(&written.html, stem, &folder));
    let _ = fs::remove_dir_all(&folder);
    made
}

/// Reads a PDF as the program that watches the screen does, so a paper looks
/// the same shown either way.
fn pdf(path: &Path, stem: &str) -> Result<page::Made, String> {
    let program = watcher();
    if program.is_none() && !kobo_screen::pdf::is_here() {
        return Err(NO_READER.to_owned());
    }
    println!("Reading {}", path.display());
    let folder = std::env::temp_dir().join(format!("cobalt-mirror-pdf-{}", std::process::id()));
    let made = match program {
        Some(program) => pdf_by(&program, path, stem, &folder),
        None => fs::create_dir_all(&folder)
            .map_err(|error| error.to_string())
            .and_then(|()| pdf_here(path, &folder)),
    };
    let _ = fs::remove_dir_all(&folder);
    made
}

/// Said when there is nothing here to read a PDF with.
const NO_READER: &str = if cfg!(target_os = "macos") {
    "Mirror reads PDF files with Cobalt for Mac, which was not found beside this command."
} else if cfg!(windows) {
    "Mirror cannot read PDF files on Windows. To send the original, run kobo send FILE --to books."
} else {
    "To read PDF files, Mirror needs the pdftohtml program. On Debian and Ubuntu it is in the \
     poppler-utils package."
};

/// Pages of a document that go in one book, the most the reader takes.
const MOST_PAGES: usize = 200;

/// Reads a PDF with the tools for it that Linux desktops have.
fn pdf_here(path: &Path, folder: &Path) -> Result<page::Made, String> {
    let made = kobo_screen::pdf::Reader::open(path)
        .and_then(|mut reader| reader.read(0..MOST_PAGES, folder, &|| false))
        .ok_or_else(|| format!("{} could not be read as a PDF.", path.display()))?;
    page::from_folder(&made.written.html, &made.title, folder)
}

/// Reads a PDF with the Mac's own reader of them.
fn pdf_by(program: &Path, path: &Path, stem: &str, folder: &Path) -> Result<page::Made, String> {
    std::process::Command::new(program)
        .arg("pdf")
        .arg(path)
        .arg("--out")
        .arg(folder)
        // A page with no words in it is a scan, and is read by looking.
        .arg("--look")
        .output()
        .map_err(|error| error.to_string())
        .and_then(|run| {
            if !run.status.success() {
                return Err(format!("{} could not be read as a PDF.", path.display()));
            }
            let read = |name: &str| {
                fs::read_to_string(folder.join(name)).map_err(|error| error.to_string())
            };
            let title = read("title.txt").unwrap_or_else(|_| stem.to_owned());
            page::from_folder(&read("page.html")?, title.trim(), folder)
        })
}

/// The Mac program that reads the screen, beside this command or inside the
/// app beside it.
fn watcher() -> Option<std::path::PathBuf> {
    let program = std::env::current_exe().ok()?;
    let folder = program.parent()?;
    [
        folder.join("cobalt-mirror"),
        folder.join("Cobalt.app/Contents/MacOS/cobalt-mirror"),
    ]
    .into_iter()
    .find(|program| program.is_file())
}

#[cfg(test)]
mod tests {
    use super::here;

    #[test]
    fn what_the_mac_app_is_doing_is_said_in_a_sentence() {
        assert_eq!(here("on\n"), "Mirror is on, following this Mac's screen.");
        assert_eq!(here("held\n"), "Mirror is on, keeping one page.");
        assert!(here("closed").contains("kobo mirror on"));
        assert_eq!(here("off"), "Mirror is off on this Mac.");
    }
}
