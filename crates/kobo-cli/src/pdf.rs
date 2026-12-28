//! Local PDF import. Only a completed, checked EPUB enters the normal sender.
use kobo_doc::epub::{self, Page, Publication, Resource};
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

struct Scratch(PathBuf);
impl Scratch {
    fn create() -> Result<Self, String> {
        let folder = std::env::temp_dir().join(format!(
            "cobalt-pdf-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        #[cfg(unix)]
        let created = {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&folder)
        };
        #[cfg(not(unix))]
        let created = fs::create_dir(&folder);
        created.map_err(|e| e.to_string())?;
        Ok(Self(folder))
    }
}

/// The sender copies the book before returning, including when queued.
pub fn send_copy(
    input: &Path,
    send: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let scratch = Scratch::create()?;
    let output = scratch
        .0
        .join(input.file_name().ok_or("Missing PDF filename")?)
        .with_extension("epub");
    convert(input, &output)?;
    send(&output)
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn xml(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || c.is_whitespace())
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn join_lines(lines: &[&str]) -> Vec<String> {
    let mut paragraphs = Vec::new();
    let mut current = String::new();
    for line in lines {
        let line = line.trim();
        if line.is_empty() {
            if !current.is_empty() {
                paragraphs.push(std::mem::take(&mut current));
            }
            continue;
        }
        if current.ends_with('-') && line.starts_with(char::is_lowercase) {
            current.pop();
        } else if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(line);
        if line.ends_with(['.', '!', '?', ':', '”', '"', '。']) {
            paragraphs.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        paragraphs.push(current);
    }
    paragraphs
}

const STYLES: &str = concat!(
    "body{line-height:1.4} h1{font-size:1.35em;margin:1.5em 0 1em}",
    "p{margin:0;text-indent:1.2em} h1+p,body>p:first-child{text-indent:0}",
    "img{max-width:100%;height:auto}",
);

fn content_lines(pages: &[Value], i: usize) -> Result<Vec<&str>, String> {
    let page = &pages[i];
    let mut lines = page["lines"]
        .as_array()
        .ok_or("Missing page text")?
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .collect::<Vec<_>>();
    if pages.len() >= 3 && lines.len() > 2 {
        // Suppress running heads only when they repeat on adjacent pages.
        let other = &pages[if i == 0 { 1 } else { i - 1 }]["lines"];
        let clean = |line: &str| {
            line.trim_matches(|ch: char| ch.is_numeric() || ch.is_whitespace())
                .to_owned()
        };
        if lines.first().zip(other[0].as_str()).is_some_and(|(a, b)| {
            !clean(a).is_empty()
                && clean(a) == clean(b)
                && a.len() < 80
                && !a.ends_with(['.', '!', '?'])
        }) {
            lines.remove(0);
        }
    }
    if lines
        .last()
        .is_some_and(|s| s.parse::<usize>().ok() == Some(i + 1))
    {
        lines.pop();
    }
    Ok(lines)
}

fn publication(
    source: &Value,
    folder: &Path,
    input: &Path,
) -> Result<(Publication, String), String> {
    use std::fmt::Write as _;
    let title = source["title"]
        .as_str()
        .filter(|s| !s.eq_ignore_ascii_case("untitled") && !s.is_empty())
        .unwrap_or_else(|| {
            input
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Document")
        });
    let mut book = Publication {
        title: title.into(),
        author: source["author"]
            .as_str()
            .filter(|s| !s.eq_ignore_ascii_case("anonymous"))
            .map(str::to_owned),
        modified: source["modified"]
            .as_str()
            .ok_or("Missing document date")?
            .into(),
        stylesheet: Some(STYLES.into()),
        ..Publication::default()
    };
    let mut originals = Vec::new();
    let pages = source["pages"].as_array().ok_or("No pages found")?;
    let mut preview = String::new();
    let mut scans = 0;
    for (i, page) in pages.iter().enumerate() {
        let mut lines = content_lines(pages, i)?;
        let mut body = String::new();
        let mut heading = format!("Page {}", i + 1);
        if let Some(&first) = lines.first().filter(|s| {
            s.chars().count() < 46
                && !s.is_empty()
                && !s.ends_with(['.', '!', '?', ','])
                && lines.len() > 1
        }) {
            first.clone_into(&mut heading);
            let _ = write!(body, "<h1>{}</h1>", xml(first));
            lines.remove(0);
        }
        let paras = join_lines(&lines);
        for para in &paras {
            let _ = write!(body, "<p>{}</p>", xml(para));
        }
        if preview.is_empty() && !paras.is_empty() {
            preview = paras.join("\n\n").chars().take(650).collect();
        }
        if page["scanned"] == true {
            scans += 1;
        }
        if page["illustration"] == true {
            let name = format!("images/page-{i}.jpg");
            let bytes =
                fs::read(folder.join(format!("{i}.jpg"))).map_err(|_| "A page image is missing")?;
            // Keep a reference copy without interrupting each paragraph
            // of OCR text with the same words in a picture.
            let title = format!("Original page {}", i + 1);
            let plate = Page {
                body: format!(r#"<figure><img src="{name}" alt="{title}"/></figure>"#),
                title,
            };
            if body.is_empty() {
                book.pages.push(plate);
            } else {
                originals.push(plate);
            }
            book.resources.push(Resource {
                name,
                bytes,
                media_type: "image/jpeg".into(),
                cover: false,
            });
        }
        if !body.is_empty() {
            book.pages.push(Page {
                title: heading,
                body,
            });
        }
    }
    if book.pages.is_empty() || preview.is_empty() {
        return Err("No readable text was found. Send the original PDF instead.".into());
    }
    book.pages.extend(originals);
    let summary = format!(
        "Pages {} · Scanned {} · Original images {}\n\n{preview}",
        pages.len(),
        scans,
        book.resources.len()
    );
    Ok((book, summary))
}

/// The browser offers PDF conversion only if this command's helper is installed.
pub(crate) fn extraction_helper(bin: &Path) -> Option<PathBuf> {
    let dir = bin.parent()?;
    [
        dir.join("cobalt-extract"),
        dir.join("Cobalt.app/Contents/MacOS/cobalt-extract"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

pub fn convert(input: &Path, output: &Path) -> Result<String, String> {
    if !input
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("pdf"))
        || !output
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("epub"))
    {
        return Err("Choose a PDF and a new .epub filename.".into());
    }
    if output.exists() {
        return Err("An EPUB with this name already exists. Choose another name.".into());
    }
    let bin = std::env::current_exe().map_err(|e| e.to_string())?;
    let helper = extraction_helper(&bin)
        .ok_or("Local PDF conversion needs Cobalt for Mac. You can still send the original PDF.")?;
    let scratch = Scratch::create()?;
    let folder = &scratch.0;
    let result = Command::new(helper)
        .arg(input)
        .arg(folder)
        .output()
        .map_err(|e| e.to_string())?;
    if !result.status.success() {
        return Err(format!(
            "{} Send the original PDF instead.",
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }
    let data = fs::read(folder.join("book.json")).map_err(|e| e.to_string())?;
    let source = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    let (book, summary) = publication(&source, folder, input)?;
    let bytes = epub::write_publication(&book)
        .map_err(|_| "This book is too large. Send the original PDF instead.")?;
    if bytes.len() > 32 * 1024 * 1024 || epub::parse(&bytes).is_err() {
        return Err("Books could not open the conversion. Send the original PDF instead.".into());
    }
    let mut file = fs::File::create_new(output).map_err(|e| e.to_string())?;
    if let Err(e) = file.write_all(&bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(output);
        return Err(e.to_string());
    }
    Ok(summary)
}

pub fn command(args: &[String]) -> Result<(), String> {
    if super::wants_help(args) {
        return super::print_command_help("usage: kobo convert FILE.pdf --out BOOK.epub");
    }
    match args {
        [file, flag, out] if flag == "--out" => {
            println!("{}", convert(Path::new(file), Path::new(out))?);
            Ok(())
        }
        _ => Err("Usage: kobo convert FILE.pdf --out BOOK.epub".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conversion_rejoins_hyphens_and_escapes_the_page() {
        let doc = serde_json::json!({"title":"The coast","modified":"2026-01-01T00:00:00Z","pages":[{"lines":["A < B","A light-","house & a boat."]}]});
        let (book, preview) = publication(&doc, Path::new("."), Path::new("coast.pdf")).unwrap();
        assert!(preview.contains("lighthouse & a boat."));
        assert!(book.pages[0]
            .body
            .contains("<h1>A &lt; B</h1><p>A lighthouse &amp; a boat.</p>"));
        assert!(epub::parse(&epub::write_publication(&book).unwrap()).is_ok());
    }
}
