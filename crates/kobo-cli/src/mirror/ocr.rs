//! `kobo mirror ocr`: the model that reads scanned pages, formulas and tables.
//!
//! The words of most PDFs are in the file, and the Mac can read a clean scan
//! by itself. Neither gets a formula or a table right. A small model does, on
//! this Mac and without the page leaving it, but it is larger than Cobalt is,
//! so it is fetched only when somebody asks for it.
//!
//! What is fetched is named here down to its digest. The files come from other
//! people's servers, and one of them is a program: anything but these exact
//! bytes is thrown away unopened.

use std::fs;
use std::io::{IsTerminal as _, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// A file to fetch, and what it has to be.
struct Part {
    name: &'static str,
    address: &'static str,
    bytes: u64,
    digest: &'static str,
}

/// The program that runs the model, the model, and the part of it that sees.
const PARTS: [Part; 3] = [
    Part {
        name: "program.tar.gz",
        address: "https://github.com/ggml-org/llama.cpp/releases/download/b11669/llama-b11669-bin-macos-arm64.tar.gz",
        bytes: 12_191_582,
        digest: "dbed55493d72bc1ba2babc8770d669c2289b5bc4ee9fb2a4dfc158d45b7d13fd",
    },
    Part {
        name: "mmproj.gguf",
        address: "https://huggingface.co/mradermacher/OvisOCR3-GGUF/resolve/041e883c46e3fe2bbe0a8d7d9bdc73571f6f769a/OvisOCR3.mmproj-Q8_0.gguf",
        bytes: 115_923_712,
        digest: "53ab114eac83f99c8043c190b36c2e622cb8795400429575b8a27cb4915dca63",
    },
    Part {
        name: "model.gguf",
        address: "https://huggingface.co/mradermacher/OvisOCR3-GGUF/resolve/041e883c46e3fe2bbe0a8d7d9bdc73571f6f769a/OvisOCR3.Q4_K_M.gguf",
        bytes: 529_297_952,
        digest: "ccc8c8eb20ea2f195679d12a6ff2aaffb3543dde51d529d9ab0c670017233338",
    },
];

/// The program's own name once it is out of its archive.
const PROGRAM: &str = "llama-server";

/// Free space wanted past the files themselves, so that fetching them never
/// fills the disk.
const ROOM: u64 = 1024 * 1024 * 1024;

pub fn command(words: &[&str]) -> Result<(), String> {
    let folder = folder()?;
    match words {
        [] => {
            println!("{}", said(&folder));
            Ok(())
        }
        ["--json"] => {
            let size: u64 = PARTS.iter().map(|part| part.bytes).sum();
            let fetched: u64 = PARTS.iter().map(|part| fetched(&folder, part)).sum();
            crate::console::Console::print_json(
                "mirror ocr",
                &serde_json::json!({
                    "here": is_here(&folder),
                    "percent": fetched * 100 / size.max(1),
                    "megabytes": megabytes(size),
                }),
            );
            Ok(())
        }
        ["get"] => get(&folder, &PARTS),
        ["remove"] => {
            remove(&folder)?;
            println!("Removed. PDFs open as before, with formulas and tables as pictures.");
            Ok(())
        }
        _ => Err("usage: kobo mirror ocr [get|remove|--json]".to_owned()),
    }
}

/// Where the Mac app looks for it.
fn folder() -> Result<PathBuf, String> {
    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return Err("Reading scans and formulas needs a Mac with Apple silicon.".to_owned());
    }
    if let Some(told) = std::env::var_os("COBALT_PAGE_MODEL").filter(|told| !told.is_empty()) {
        return Ok(told.into());
    }
    kobo_abi::home_directory()
        .map(|home| home.join("Library/Application Support/Cobalt/Page Model"))
        .ok_or_else(|| "no home folder".to_owned())
}

fn megabytes(bytes: u64) -> u64 {
    bytes.div_ceil(1_000_000)
}

fn is_here(folder: &Path) -> bool {
    [PROGRAM, "model.gguf", "mmproj.gguf"]
        .iter()
        .all(|name| folder.join(name).is_file())
}

fn said(folder: &Path) -> String {
    let size = megabytes(PARTS.iter().map(|part| part.bytes).sum());
    if is_here(folder) {
        format!("The OCR model is on this Mac and uses {size} MB. Remove it with kobo mirror ocr remove.")
    } else {
        format!("The OCR model is not on this Mac. kobo mirror ocr get downloads it ({size} MB).")
    }
}

fn get(folder: &Path, parts: &[Part]) -> Result<(), String> {
    if is_here(folder) {
        println!("The OCR model is already on this Mac.");
        return Ok(());
    }
    fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    let all: u64 = parts.iter().map(|part| part.bytes).sum();
    let here: u64 = parts.iter().map(|part| fetched(folder, part)).sum();
    if let Some(free) = free_space(folder) {
        let wanted = all.saturating_sub(here) + ROOM;
        if free < wanted {
            return Err(format!(
                "Not enough free space: this needs {} MB and {} MB is free.",
                megabytes(wanted),
                megabytes(free)
            ));
        }
    }
    let mut before = 0;
    for part in parts {
        let is_archive = part.name == parts[0].name;
        let have = folder.join(if is_archive { PROGRAM } else { part.name });
        if !have.is_file() {
            fetch(folder, part, before, all)?;
            if is_archive {
                unpack(folder, &folder.join(part.name))?;
            }
        }
        before += part.bytes;
    }
    if std::io::stdout().is_terminal() {
        println!();
    }
    println!("Scanned pages, formulas and tables in PDFs are now read on this Mac.");
    Ok(())
}

/// How much of a part is here, whether or not all of it is.
fn fetched(folder: &Path, part: &Part) -> u64 {
    // The archive is gone once the program is out of it.
    if part.name == PARTS[0].name && folder.join(PROGRAM).is_file() {
        return part.bytes;
    }
    let size = |path: PathBuf| fs::metadata(path).map(|file| file.len()).ok();
    size(folder.join(part.name))
        .or_else(|| size(partial(folder, part)))
        .unwrap_or(0)
}

fn partial(folder: &Path, part: &Part) -> PathBuf {
    folder.join(format!("{}.part", part.name))
}

/// Tries in a row that brought nothing before a download is given up.
const TRIES: u32 = 8;

/// Fetches one file, going on from where a broken download stopped, and keeps
/// it only when it is exactly the file it should be.
fn fetch(folder: &Path, part: &Part, before: u64, all: u64) -> Result<(), String> {
    let partial = partial(folder, part);
    let mut last = None;
    let mut idle = 0;
    loop {
        let have = fs::metadata(&partial).map_or(0, |file| file.len());
        if have >= part.bytes {
            break;
        }
        let why = go_on(&partial, part, have, |here| {
            let share = (before + here) * 100 / all.max(1);
            if last != Some(share) {
                last = Some(share);
                progress(share, all);
            }
        })?;
        let now = fs::metadata(&partial).map_or(0, |file| file.len());
        idle = if now > have { 0 } else { idle + 1 };
        if idle >= TRIES {
            return Err(format!(
                "The download stopped: {why}\nRun kobo mirror ocr get again to go on from there."
            ));
        }
        if now < part.bytes {
            std::thread::sleep(Duration::from_secs(2));
        }
    }
    let digest = digest_of(&partial)?;
    if digest != part.digest {
        let _ = fs::remove_file(&partial);
        return Err(format!(
            "{} is not the file it should be, so it was thrown away. Run kobo mirror ocr get to try again.",
            part.name
        ));
    }
    fs::rename(&partial, folder.join(part.name)).map_err(|error| error.to_string())
}

/// Adds as much of the rest of a file as comes before the connection breaks,
/// and says why it broke.
///
/// The bytes pass through here instead of curl writing them itself, so that
/// stopping this command stops the download: curl has nobody left to write
/// to and ends.
fn go_on(
    partial: &Path,
    part: &Part,
    from: u64,
    mut arrived: impl FnMut(u64),
) -> Result<String, String> {
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(partial)
        .map_err(|error| format!("{}: {error}", partial.display()))?;
    let mut curl = Command::new("curl")
        .args(["--silent", "--show-error", "--location", "--fail"])
        .args([
            "--connect-timeout",
            "20",
            "--speed-limit",
            "1",
            "--speed-time",
            "60",
        ])
        .arg("--continue-at")
        .arg(from.to_string())
        .arg(part.address)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("start curl: {error}"))?;
    let mut here = from;
    if let Some(bytes) = curl.stdout.take() {
        // One byte more than there should be is enough to know it is wrong.
        let mut bytes = bytes.take(part.bytes - from + 1);
        let mut piece = vec![0; 256 * 1024];
        while let Ok(read) = bytes.read(&mut piece) {
            if read == 0 {
                break;
            }
            file.write_all(&piece[..read])
                .map_err(|error| format!("{}: {error}", partial.display()))?;
            here += read as u64;
            arrived(here);
        }
    }
    let ended = curl.wait_with_output().map_err(|error| error.to_string())?;
    Ok(String::from_utf8_lossy(&ended.stderr)
        .lines()
        .last()
        .unwrap_or("the connection was closed")
        .trim()
        .to_owned())
}

fn progress(share: u64, all: u64) {
    let mut out = std::io::stdout();
    let line = format!("Downloading {} MB: {share}%", megabytes(all));
    let _ = if out.is_terminal() {
        write!(out, "\r{line}")
    } else {
        writeln!(out, "{line}")
    };
    let _ = out.flush();
}

/// The digest of a file read a piece at a time: the model is larger than
/// this should ever hold.
fn digest_of(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
    let mut piece = vec![0; 1024 * 1024];
    loop {
        match file.read(&mut piece).map_err(|error| error.to_string())? {
            0 => break,
            read => digest.update(&piece[..read]),
        }
    }
    let digest = digest.finish();
    Ok(digest
        .as_ref()
        .iter()
        .fold(String::new(), |out, byte| out + &format!("{byte:02x}")))
}

fn is_library(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|kind| kind == "dylib")
}

/// Takes the program and the libraries beside it out of their archive, and
/// nothing else that is in there.
fn unpack(folder: &Path, archive: &Path) -> Result<(), String> {
    let out = folder.join("unpacked");
    let _ = fs::remove_dir_all(&out);
    fs::create_dir_all(&out).map_err(|error| error.to_string())?;
    let done = Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(&out)
        .output()
        .map_err(|error| format!("start tar: {error}"))?;
    if !done.status.success() {
        return Err(format!(
            "open the download: {}",
            String::from_utf8_lossy(&done.stderr).trim()
        ));
    }
    let mut inside = vec![out.clone()];
    let mut program = None;
    while let Some(next) = inside.pop() {
        for entry in fs::read_dir(&next).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                inside.push(path);
            } else if name == PROGRAM {
                program = Some(path);
            } else if is_library(&name) {
                fs::rename(&path, folder.join(&name)).map_err(|error| error.to_string())?;
            }
        }
    }
    // Last, because its being there is what says that all of this was done.
    let program = program.ok_or("The download did not have the program in it.")?;
    fs::rename(program, folder.join(PROGRAM)).map_err(|error| error.to_string())?;
    fs::remove_dir_all(&out).map_err(|error| error.to_string())?;
    // It is not needed again: what is missing later is fetched again.
    fs::remove_file(archive).map_err(|error| error.to_string())
}

/// Removes what [`get`] puts there, and the folder once it is empty. Anything
/// somebody else has put in it is not this command's to delete.
fn remove(folder: &Path) -> Result<(), String> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let ours = PARTS
            .iter()
            .any(|part| name == part.name || name == format!("{}.part", part.name))
            || name == PROGRAM
            || is_library(&name);
        if ours {
            fs::remove_file(entry.path()).map_err(|error| format!("{name}: {error}"))?;
        } else if name == "unpacked" {
            fs::remove_dir_all(entry.path()).map_err(|error| format!("{name}: {error}"))?;
        }
    }
    let _ = fs::remove_dir(folder);
    Ok(())
}

/// Free space where `folder` is, when it can be told.
fn free_space(folder: &Path) -> Option<u64> {
    let out = Command::new("df").arg("-k").arg(folder).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let kilobytes: u64 = text
        .lines()
        .nth(1)?
        .split_whitespace()
        .nth(3)?
        .parse()
        .ok()?;
    Some(kilobytes * 1024)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("cobalt-ocr-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a folder");
        folder
    }

    /// A part served from a file, which is as good as a server to curl.
    fn part(from: &Path, name: &'static str, digest: Option<&'static str>) -> Part {
        let digest = digest
            .unwrap_or_else(|| Box::leak(digest_of(from).expect("a digest").into_boxed_str()));
        Part {
            name,
            address: Box::leak(format!("file://{}", from.display()).into_boxed_str()),
            bytes: fs::metadata(from).expect("a file").len(),
            digest,
        }
    }

    #[test]
    fn a_file_that_is_not_the_one_named_is_thrown_away() {
        let folder = folder("wrong");
        let from = folder.join("served");
        fs::write(&from, b"something else").expect("a file");
        let wrong = part(&from, "model.gguf", Some("00"));
        let refused = fetch(&folder, &wrong, 0, 100).expect_err("refused");
        assert!(refused.contains("thrown away"), "{refused}");
        assert!(!folder.join("model.gguf").exists());
        assert!(!folder.join("model.gguf.part").exists());
        fs::remove_dir_all(folder).expect("cleared");
    }

    #[test]
    fn a_download_goes_on_from_where_it_stopped() {
        let folder = folder("resumed");
        let from = folder.join("served");
        fs::write(&from, b"the whole of the file").expect("a file");
        let whole = part(&from, "model.gguf", None);
        fs::write(folder.join("model.gguf.part"), b"the whole").expect("half of it");
        fetch(&folder, &whole, 0, 100).expect("fetched");
        assert_eq!(
            fs::read(folder.join("model.gguf")).expect("the file"),
            b"the whole of the file"
        );
        fs::remove_dir_all(folder).expect("cleared");
    }

    #[test]
    fn everything_fetched_is_ready_to_run_and_removing_leaves_other_files() {
        let folder = folder("whole");
        let source = folder.join("source/build/bin");
        fs::create_dir_all(&source).expect("a folder");
        fs::write(source.join(PROGRAM), b"program").expect("a file");
        fs::write(source.join("libggml.dylib"), b"library").expect("a file");
        fs::write(source.join("llama-bench"), b"another").expect("a file");
        let archive = folder.join("served.tar.gz");
        assert!(Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(folder.join("source"))
            .arg("build")
            .status()
            .expect("tar runs")
            .success());
        fs::write(folder.join("served"), b"weights").expect("a file");
        let model = folder.join("model");
        let parts = [
            part(&archive, "program.tar.gz", None),
            part(&folder.join("served"), "mmproj.gguf", None),
            part(&folder.join("served"), "model.gguf", None),
        ];
        get(&model, &parts).expect("fetched");
        assert!(is_here(&model));
        assert!(model.join("libggml.dylib").is_file());
        assert!(!model.join("llama-bench").exists());
        assert!(!model.join("program.tar.gz").exists());

        fs::write(model.join("notes.txt"), b"mine").expect("a file");
        remove(&model).expect("removed");
        assert!(!is_here(&model));
        assert_eq!(fs::read(model.join("notes.txt")).expect("kept"), b"mine");
        fs::remove_dir_all(folder).expect("cleared");
    }
}
