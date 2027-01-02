//! One shelf-backed transfer at a time. Runtime owns paths and atomic publication.
//!
//! A file is kept as soon as somebody asks for it, and the page they asked on
//! stays where it is: nobody is asked whether they meant it, as no browser
//! asks. What became of the file stands in one line over the bar, which
//! [`Downloads::note`] words, with a way to open it.
use crate::jar;
use crate::reader_mode::{Places, ReaderMode, Step};
use crate::scripted::{wanted_whole, Kept};
use kobo_paint::careful::or_none;
use kobo_sdk::ScreenBuilder;
use kobo_web_document::Url;
use std::sync::atomic::{AtomicU64, Ordering};
static SERIAL: AtomicU64 = AtomicU64::new(0);

pub const MAX_BYTES: usize = 32 * 1024 * 1024;
pub const CHUNK: usize = 256 * 1024;
const DELETING: &str = "Deleting…";
const MAX_WAITING: usize = 8;
/// How much of what pages made may wait its turn: it is held in memory.
const MAX_HELD: usize = 8 * 1024 * 1024;
pub(crate) const BOOK_LIMIT: usize = 4 * 1024 * 1024;
const IMAGE_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Format {
    Pdf,
    Epub,
    Text,
    Png,
    Jpeg,
    /// Text that is no book: a table, a record of something, what a page
    /// wrote out. It is kept as it came, under the ending it came with.
    Data(&'static str),
}

/// The endings of text that is kept as it came.
const DATA: [&str; 7] = ["json", "csv", "md", "xml", "html", "htm", "log"];

impl Format {
    fn of(url: &Url) -> Option<Self> {
        let file = url.path().split(['?', '#']).next()?.rsplit('/').next()?;
        let (stem, extension) = file.rsplit_once('.')?;
        if stem.trim_matches('.').is_empty() {
            return None;
        }
        Self::of_ending(extension).filter(|kind| !matches!(kind, Self::Data(_)))
    }

    /// What a file with a name that ends like this is.
    fn of_ending(ending: &str) -> Option<Self> {
        let ending = ending.to_ascii_lowercase();
        match ending.as_str() {
            "epub" => Some(Self::Epub),
            "txt" => Some(Self::Text),
            "pdf" => Some(Self::Pdf),
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "markdown" => Some(Self::Data("md")),
            _ => DATA
                .iter()
                .find(|kind| **kind == ending)
                .map(|kind| Self::Data(kind)),
        }
    }

    /// What a file is that a page or a server says is of this type.
    fn of_type(kind: &str) -> Option<Self> {
        let kind = kind.split(';').next().unwrap_or_default().trim();
        match kind.to_ascii_lowercase().as_str() {
            "application/pdf" => Some(Self::Pdf),
            "application/epub+zip" => Some(Self::Epub),
            "image/png" => Some(Self::Png),
            "image/jpeg" => Some(Self::Jpeg),
            "text/plain" => Some(Self::Text),
            "application/json" => Some(Self::Data("json")),
            "text/csv" => Some(Self::Data("csv")),
            "text/markdown" => Some(Self::Data("md")),
            "application/xml" | "text/xml" => Some(Self::Data("xml")),
            "text/html" => Some(Self::Data("html")),
            _ => None,
        }
    }

    /// What a file is that begins like this, when it is one of those that say
    /// so themselves.
    fn of_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(b"%PDF-") {
            Some(Self::Pdf)
        } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Self::Png)
        } else if bytes.starts_with(b"\xff\xd8\xff") {
            Some(Self::Jpeg)
        } else if bytes.starts_with(b"PK\x03\x04")
            && bytes.get(30..58) == Some(b"mimetypeapplication/epub+zip")
        {
            Some(Self::Epub)
        } else {
            None
        }
    }

    /// What a whole file is that nothing has named: one of those above, or
    /// text, of which only the plainest kinds are told apart.
    fn of_whole(bytes: &[u8]) -> Option<Self> {
        if let Some(kind) = Self::of_bytes(bytes) {
            return Some(kind);
        }
        let text = std::str::from_utf8(bytes).ok()?.trim();
        let wraps = |open: char, close: char| text.starts_with(open) && text.ends_with(close);
        if wraps('{', '}') || wraps('[', ']') {
            Some(Self::Data("json"))
        } else if kobo_browser_core::fetch::sniff(bytes) == kobo_browser_core::fetch::Kind::Plain {
            Some(Self::Text)
        } else {
            Some(Self::Data("html"))
        }
    }

    /// How the name of a kept file of this kind ends. A picture is kept as a
    /// book of one page.
    fn ending(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Png | Self::Jpeg | Self::Epub => "epub",
            Self::Text => "txt",
            Self::Data(ending) => ending,
        }
    }

    fn limit(self) -> usize {
        match self {
            Self::Pdf => MAX_BYTES,
            Self::Png | Self::Jpeg => IMAGE_LIMIT,
            Self::Epub | Self::Text | Self::Data(_) => BOOK_LIMIT,
        }
    }

    fn prepare(self, name: &str, bytes: Vec<u8>) -> Option<Vec<u8>> {
        if bytes.is_empty() || bytes.len() > self.limit() {
            return None;
        }
        match self {
            Self::Text => {
                let text = std::str::from_utf8(&bytes).ok()?;
                if text.trim().is_empty()
                    || text.chars().any(|c| c.is_control() && !c.is_whitespace())
                    || kobo_browser_core::fetch::sniff(&bytes)
                        != kobo_browser_core::fetch::Kind::Plain
                {
                    return None;
                }
            }
            Self::Epub => {
                // EPUB requires an uncompressed first mimetype member.
                let header = bytes.get(..58)?;
                if !header.starts_with(b"PK\x03\x04")
                    || header[8..10] != [0, 0]
                    || header[26..30] != [8, 0, 0, 0]
                    || &header[30..] != b"mimetypeapplication/epub+zip"
                {
                    return None;
                }
                let archive = kobo_doc::zip::Archive::open(&bytes).ok()?;
                if !archive.names().any(|name| name == "meta-inf/container.xml")
                    || !archive.names().any(|name| has_extension(name, "opf"))
                {
                    return None;
                }
            }
            Self::Png | Self::Jpeg => {
                let png = self == Self::Png;
                let format = if png {
                    image::ImageFormat::Png
                } else {
                    image::ImageFormat::Jpeg
                };
                if image::guess_format(&bytes).ok()? != format {
                    return None;
                }
                or_none(|| kobo_image::decode(&bytes).ok())?;
                return kobo_doc::epub::write_picture(name, bytes, png).ok();
            }
            Self::Data(_) => {
                let text = std::str::from_utf8(&bytes).ok()?;
                if text.trim().is_empty()
                    || text.chars().any(|c| c.is_control() && !c.is_whitespace())
                {
                    return None;
                }
            }
            Self::Pdf => return None, // PDFs stream to the shelf.
        }
        Some(bytes)
    }
}

/// Whether a kept file is one the reader opens as words.
fn is_read(name: &str) -> bool {
    has_extension(name, "epub")
        || has_extension(name, "txt")
        || DATA.iter().any(|ending| has_extension(name, ending))
}

/// The name a kept file is opened under. A table or a record is shown as it is
/// written, also when something in it looks like a page or a heading.
fn read_as(name: &str) -> String {
    let is_data = ["json", "csv", "xml", "log"];
    if is_data.iter().any(|ending| has_extension(name, ending)) {
        format!("{name}.txt")
    } else {
        name.to_owned()
    }
}

fn has_extension(name: &str, extension: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case(extension))
}

/// Whether a link to this is followed to read it, and not to have it.
pub fn is_read_when_here(url: &Url) -> bool {
    Format::of(url) == Some(Format::Pdf)
}

pub fn supported(url: &Url) -> bool {
    Format::of(url).is_some()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Phase {
    Reserving,
    Fetching,
    Saving,
    Removing,
    Complete,
    OpenFailed(String),
    Failed(String),
    Cancelled,
}
#[derive(Clone, Debug)]
pub struct Transfer {
    pub url: Url,
    pub key: String,
    pub done: usize,
    pub phase: Phase,
    format: Option<Format>,
    article: Option<String>,
    buffered: usize,
    last: bool,
}

/// What the line over the bar says of a file somebody asked for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Note {
    /// It is on its way, with so many bytes of it here.
    Saving(String, usize),
    Saved(String),
    /// It is not kept, and this is why.
    Refused(String),
}

/// Opens the file the line is about.
pub const OPEN_KEPT: &str = "open-kept";
/// Gives up a file that is still on its way.
pub const STOP_KEEPING: &str = "stop-keeping";
const NO_SUCH_KIND: &str = "Browse cannot keep this kind of file.";
const TOO_LARGE: &str = "This file is too large.";
const NOT_AS_NAMED: &str = "This file does not match its format.";
const TOO_MANY: &str = "Too many files at once. Try again when these are saved.";
const NOT_STARTED: &str = "The download could not start. Try again.";
const NOT_HERE: &str = "The download failed. Check the connection and try again.";

impl Note {
    pub fn words(&self) -> String {
        match self {
            // In whole steps, so that a long file does not redraw the line
            // with every piece that comes.
            Self::Saving(name, bytes) if *bytes < 1 << 20 => format!("Saving {name}"),
            Self::Saving(name, bytes) => format!("Saving {name}, {} MiB", bytes >> 20),
            Self::Saved(name) => format!("Saved {name}"),
            Self::Refused(why) => why.clone(),
        }
    }
    /// The one thing to do about it, and what the button says.
    pub fn action(&self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Saving(..) => Some((STOP_KEEPING, "Cancel")),
            Self::Saved(_) => Some((OPEN_KEPT, "Open")),
            Self::Refused(_) => None,
        }
    }
}

/// A file somebody asked for, until the shelf has said which names are taken.
struct Wish {
    from: Source,
    /// The name the page gave it, or the end of its address.
    name: String,
    format: Option<Format>,
    /// Whether it has the screen while it comes, as what is followed to be
    /// read at once has, and not the page with a line over its bar.
    in_front: bool,
}
enum Source {
    /// The page made it, and this is all of it.
    Here(Vec<u8>),
    There(Url, Option<Site>),
}
impl Wish {
    /// How much of it is held in memory while it waits.
    fn held(&self) -> usize {
        match &self.from {
            Source::Here(bytes) => bytes.len(),
            Source::There(..) => 0,
        }
    }
}

/// How a site is asked for a file it gives only to those it knows: with its
/// cookies, and with who leads there, as it is asked for a page. An answer of
/// this kind comes whole, so that one too long for a page is asked for once
/// more in pieces, without them.
pub(crate) struct Site {
    pub(crate) errand: Box<jar::Errand>,
    pub(crate) kept: Kept,
}

/// What of a whole file is written to the shelf. `None` when it is not what it
/// is said to be.
fn whole(kind: Format, title: &str, bytes: Vec<u8>) -> Option<Vec<u8>> {
    match kind {
        Format::Pdf => (bytes.starts_with(b"%PDF-") && bytes.trim_ascii_end().ends_with(b"%%EOF"))
            .then_some(bytes),
        kind => kind.prepare(title, bytes),
    }
}

/// The first second of 2027, before which no name said when its file came.
const FIRST_DATED: u64 = 1_798_761_600;
/// What tells two files of one name apart. It begins with the second the file
/// came in, so that the newest can be listed first in every later session too.
fn tag_now() -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed).rotate_left(30);
    (now.as_secs() << 32) | (u64::from(now.subsec_nanos()) ^ (serial & u64::from(u32::MAX)))
}
/// When a kept file came, by its tag. The tags of older files were made of
/// their addresses and say nothing, nor do those of a reader whose clock was
/// not set.
fn dated(key: &str) -> Option<u64> {
    let stem = key.rsplit_once('.').map_or(key, |(stem, _)| stem);
    let (_, tag) = stem.rsplit_once('-')?;
    let tag = (tag.len() == 16).then(|| u64::from_str_radix(tag, 16).ok())??;
    (FIRST_DATED..=tag_now() >> 32)
        .contains(&(tag >> 32))
        .then_some(tag)
}

/// Whether the beginning of a file may be text: a letter cut in two at the
/// end of it is one that the rest brings.
fn may_be_text(bytes: &[u8]) -> bool {
    let whole = match std::str::from_utf8(bytes) {
        Ok(_) => true,
        Err(cut) => cut.error_len().is_none(),
    };
    whole && !bytes.contains(&0)
}

/// The name of a file without what it ends in, in the letters a kept file may
/// have. A dot in it would be taken for the beginning of its ending.
fn stem_of(name: &str) -> String {
    let tail = name.split(['?', '#']).next().unwrap_or_default();
    let tail = tail.rsplit(['/', '\\']).next().unwrap_or_default();
    let tail = tail.trim_start_matches('.');
    let stem = match tail.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() && ending.len() <= 8 => stem,
        _ => tail,
    };
    let stem: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .take(24)
        .collect();
    if stem.trim_matches('_').is_empty() {
        "file".into()
    } else {
        stem
    }
}
/// What a name ends in, when it ends in anything.
fn ending_of(name: &str) -> Option<&str> {
    let tail = name.split(['?', '#']).next()?.rsplit(['/', '\\']).next()?;
    let (stem, ending) = tail.rsplit_once('.')?;
    (!stem.trim_matches('.').is_empty()).then_some(ending)
}

#[cfg(test)]
pub fn filename(url: &Url) -> String {
    filename_seed(url, 0)
}
fn filename_seed(url: &Url, salt: u64) -> String {
    let serialized = url.to_string();
    let mut hash = 0xcbf2_9ce4_8422_2325u64 ^ salt;
    for byte in serialized.bytes() {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
    }
    let path = url.path().split(['?', '#']).next().unwrap_or("");
    let tail = path.rsplit('/').next().unwrap_or("");
    let mut stem: String = tail
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .take(1024)
        .collect();
    while stem.starts_with('.') {
        stem.remove(0);
    }
    if stem.is_empty() {
        stem.push_str("file");
    }
    let (base, ext) = stem
        .rsplit_once('.')
        .filter(|(_, e)| !e.is_empty() && e.len() <= 8)
        .unwrap_or((&stem, ""));
    let base = &base[..base.len().min(24)];
    let ext = match Format::of(url) {
        Some(Format::Png | Format::Jpeg | Format::Epub) => "epub",
        Some(Format::Pdf) => "pdf",
        Some(Format::Text) => "txt",
        Some(Format::Data(_)) | None => ext,
    };
    format!(
        "download-{base}-{hash:016x}{}{}",
        if ext.is_empty() { "" } else { "." },
        ext
    )
}
pub(crate) fn download_label(key: &str) -> String {
    let name = download_name(key);
    match name.rsplit_once('.') {
        Some((title, ext)) => format!("{}.{ext}", title.chars().take(24).collect::<String>()),
        None => name.chars().take(30).collect(),
    }
}
/// The same in full, as somebody else is given the file.
pub(crate) fn download_name(key: &str) -> String {
    let name = key.strip_prefix("download-").unwrap_or(key);
    let untagged = |stem: &str| {
        stem.rsplit_once('-')
            .filter(|(_, id)| id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()))
            .map_or(stem, |(title, _)| title)
            .to_owned()
    };
    // One that is still on its way may not have said what it is.
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return untagged(name);
    };
    format!("{}.{ext}", untagged(stem))
}

impl Transfer {
    pub fn new(url: Url) -> Self {
        let format = Format::of(&url);
        Self::with_format(url, format)
    }
    fn with_format(url: Url, format: Option<Format>) -> Self {
        // Separate attempts never overwrite or remove an earlier completed download.
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |v| {
                v.as_secs().rotate_left(32) ^ u64::from(v.subsec_nanos())
            });
        let key = filename_seed(
            &url,
            stamp ^ SERIAL.fetch_add(1, Ordering::Relaxed).rotate_left(32),
        );
        let key = if Format::of(&url).is_none() {
            match format {
                Some(Format::Pdf) => format!("{key}.pdf"),
                Some(Format::Png | Format::Jpeg | Format::Epub) => format!("{key}.epub"),
                _ => key,
            }
        } else {
            key
        };
        Self {
            format,
            article: None,
            key,
            url,
            done: 0,
            phase: Phase::Reserving,
            buffered: 0,
            last: false,
        }
    }
    /// One that is kept under a name that was chosen for it. Its ending waits
    /// for the file when nothing says yet what it is.
    fn named(url: Url, stem: &str, format: Option<Format>) -> Self {
        let mut named = Self::with_format(url, format);
        let tag = format!("{:016x}", tag_now());
        named.key = format!("download-{stem}-{tag}");
        if let Some(kind) = format {
            named.key = format!("{}.{}", named.key, kind.ending());
        }
        named
    }
    /// Says what the file turned out to be, which its name then ends in.
    fn settle(&mut self, kind: Format) {
        if self.format.is_none() {
            self.key = format!("{}.{}", self.key, kind.ending());
        }
        self.format = Some(kind);
    }
    pub fn reserve(&mut self) {
        self.phase = Phase::Reserving;
    }
    pub fn reserved(&mut self) {
        if self.phase == Phase::Reserving {
            self.phase = Phase::Fetching;
        }
    }
    /// Returns whether the chunk may be sent to the shelf. Never acknowledges bytes before disk does.
    pub fn received(&mut self, bytes: usize) -> bool {
        if self.phase != Phase::Fetching
            || bytes > CHUNK
            || self.done.saturating_add(bytes) > MAX_BYTES
        {
            self.fail("Download exceeds the 32 MiB limit.");
            return false;
        }
        if bytes == 0 && self.done == 0 {
            self.fail("The file was empty.");
            return false;
        }
        self.buffered = bytes;
        self.last = bytes < CHUNK;
        self.phase = Phase::Saving;
        true
    }
    pub fn saved(&mut self, size: usize) -> bool {
        if self.phase != Phase::Saving || size != self.done + self.buffered {
            self.fail("The saved size did not match the download.");
            return false;
        }
        self.done = size;
        self.buffered = 0;
        self.phase = if self.last {
            Phase::Complete
        } else {
            Phase::Fetching
        };
        true
    }
    pub fn is_last(&self) -> bool {
        self.last
    }
    pub fn fail(&mut self, reason: &str) {
        self.phase = Phase::Failed(reason.into());
        self.buffered = 0;
    }
    pub fn cancel(&mut self) {
        self.phase = Phase::Cancelled;
        self.buffered = 0;
    }
    fn title(&self) -> &str {
        if let Some(title) = &self.article {
            return title;
        }
        self.key
            .strip_prefix("download-")
            .and_then(|s| s.rsplit_once('-'))
            .map_or(self.key.as_str(), |(title, _)| title)
    }
    fn header(&self) -> ScreenBuilder {
        if let Some(title) = &self.article {
            return ScreenBuilder::new("browser-download")
                .top_bar("Export to Reader")
                .owns_back(true)
                .text(title)
                .secondary(self.url.host());
        }
        let mut s = ScreenBuilder::new("browser-download")
            .top_bar("Download")
            .owns_back(true)
            .text(download_label(&self.key));
        if self.url.host() != "downloads.invalid" {
            s = s.secondary(self.url.host());
        }
        s
    }

    pub fn screen(&self) -> ScreenBuilder {
        let s = self.header();
        if self.article.is_some() {
            match &self.phase {
                Phase::Saving => {
                    return s
                        .heading("Saving article")
                        .secondary("Adding the EPUB to Books.")
                }
                Phase::Complete => {
                    return s
                        .heading("Article saved")
                        .text("Read it offline in Books or Browse downloads.")
                        .button("download-open", "Open in Reader")
                        .button("download-done", "Done")
                }
                Phase::Failed(reason) => {
                    return s
                        .heading("Article not saved")
                        .text(reason)
                        .button("download-done", "Back to page")
                }
                _ => {}
            }
        }
        self.transfer_screen(s)
    }

    fn transfer_screen(&self, mut s: ScreenBuilder) -> ScreenBuilder {
        match &self.phase {
            Phase::Reserving => {
                s = s
                    .heading("Checking storage")
                    .secondary("Checking available space before the download starts.")
                    .button("download-cancel", "Cancel");
            }
            Phase::Fetching | Phase::Saving => {
                s = s
                    .heading("Downloading")
                    .text(format!(
                        "{} KiB saved. Total size not yet known.",
                        self.done / 1024
                    ))
                    .button("download-cancel", "Cancel download");
            }
            Phase::Complete if has_extension(&self.key, "pdf") => {
                s = s
                    .heading("PDF saved")
                    .text("The original PDF is in Books.")
                    .action_bar([("download-open", "Open PDF"), ("download-done", "Done")]);
            }
            Phase::Complete => {
                s = s
                    .heading("Download saved")
                    .text(format!("{} bytes saved.", self.done))
                    .button("download-open", "Open in Cobalt reader")
                    .button("download-done", "Done");
            }
            Phase::OpenFailed(reason) => {
                s = s
                    .heading("File saved, reader could not open it")
                    .text(reason)
                    .button("download-open", "Try opening again")
                    .button("download-done", "Done");
            }
            Phase::Failed(reason) => {
                s = s
                    .heading("Download not saved")
                    .text(reason)
                    .button("download-retry", "Try again")
                    .button("download-done", "Done");
            }
            Phase::Removing => {
                s = s
                    .heading("Cancelling download")
                    .secondary("Removing the incomplete file.");
            }
            Phase::Cancelled => {
                s = s
                    .heading("Download cancelled")
                    .text("The incomplete file was removed.")
                    .button("download-done", "Done");
            }
        }
        s
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// Hears from the shelf that nothing is kept yet, which is what a file
    /// waits for before it takes a name.
    fn named(downloads: &mut Downloads, c: &mut kobo_sdk::Context) {
        assert!(downloads.hear_list(c, &kobo_sdk::StoreResult::Shelf(Vec::new())));
    }

    #[test]
    fn only_a_pdf_that_was_linked_to_opens_and_only_after_the_final_write() {
        use kobo_sdk::{Context, StoreResult, TaskOutcome};
        for open in [true, false] {
            let mut downloads = Downloads::default();
            let mut c = Context::default();
            let url = Url::parse("https://example.org/guide.pdf").unwrap();
            downloads.keep_from(&mut c, &url, None, open);
            if !open {
                named(&mut downloads, &mut c);
            }
            // The one that is read has the screen, and the other only a line.
            assert_eq!(downloads.visible, open);
            assert_eq!(downloads.note().is_some(), !open);
            let task = downloads.task.unwrap();
            let bytes = b"%PDF-1.4\n%%EOF".to_vec();
            let size = u32::try_from(bytes.len()).unwrap();
            assert!(downloads.task(&mut c, task, &TaskOutcome::Completed(bytes)));
            assert!(downloads.pdf.is_none());
            let key = downloads.transfer.as_ref().unwrap().key.clone();
            assert!(downloads.shelf(
                &mut c,
                &key,
                &StoreResult::ShelfWritten {
                    name: key.clone(),
                    size
                }
            ));
            assert_eq!(downloads.pdf.is_some(), open);
        }
    }

    #[test]
    fn saved_pdf_opens_from_its_private_download_and_back_closes_it() {
        use kobo_sdk::{action_id, ActionId, Command, Context, Task};
        let mut downloads = Downloads::default();
        let mut c = Context::default();
        let url = Url::parse("https://example.org/Guide.pdf").unwrap();
        downloads.keep_from(&mut c, &url, None, true);
        downloads.transfer.as_mut().unwrap().phase = Phase::Complete;
        assert!(downloads.action(&mut c, action_id("download-open")));
        assert!(c.take_commands().iter().any(|cmd| matches!(
            cmd,
            Command::Spawn {
                work: Task::PdfPage {
                    shelf: true,
                    page: 0,
                    ..
                },
                ..
            }
        )));
        assert!(downloads.action(&mut c, ActionId::BACK));
        assert!(downloads.pdf.is_none());
        assert!(downloads.visible);
    }

    /// Keeps a file a page made, and gives back what is written to the shelf.
    fn made(downloads: &mut Downloads, name: &str, kind: Option<&str>, bytes: &[u8]) -> Vec<u8> {
        use kobo_sdk::{Command, Context, StoreRequest, StoreResult};
        let mut c = Context::default();
        downloads.keep(&mut c, name, kind, bytes.to_vec());
        if downloads.wish.is_none() {
            return Vec::new();
        }
        let taken = downloads
            .names
            .iter()
            .map(|name| (format!("download-{name}"), 1))
            .collect();
        assert!(downloads.hear_list(&mut c, &StoreResult::Shelf(taken)));
        let mut written = Vec::new();
        for command in c.take_commands() {
            if let Command::Store(StoreRequest::ShelfWrite { name, bytes, .. }) = command {
                written.extend_from_slice(&bytes);
                let size = u32::try_from(written.len()).unwrap();
                let wrote = StoreResult::ShelfWritten {
                    name: name.clone(),
                    size,
                };
                assert!(downloads.shelf(&mut c, &name, &wrote));
            }
        }
        written
    }

    #[test]
    fn a_file_a_page_made_is_kept_at_once_under_its_name_with_a_line_to_open_it() {
        let mut downloads = Downloads::default();
        let table = b"a,b\n1,2\n";
        assert_eq!(
            made(&mut downloads, "Results.JSON", None, b"{\"score\": 1}"),
            b"{\"score\": 1}"
        );
        assert!(!downloads.visible, "the page stays in front");
        assert_eq!(downloads.note(), Some(Note::Saved("results.json".into())));
        assert_eq!(
            downloads.note().unwrap().action(),
            Some((OPEN_KEPT, "Open"))
        );
        let key = downloads.transfer.as_ref().unwrap().key.clone();
        assert!(key.starts_with("download-results-") && has_extension(&key, "json"));
        // The next touch takes the line away, and the file stays.
        assert!(downloads.let_go_of_note());
        assert_eq!(downloads.note(), None);
        // What it is called by nobody, it says itself, or its type does.
        assert_eq!(
            made(&mut downloads, "", Some("text/csv; charset=utf-8"), table),
            table
        );
        assert_eq!(downloads.note(), Some(Note::Saved("file.csv".into())));
        assert_eq!(made(&mut downloads, "", None, b"[1, 2]"), b"[1, 2]");
        assert_eq!(downloads.note(), Some(Note::Saved("file.json".into())));
    }

    #[test]
    fn a_second_file_of_a_name_takes_a_number_and_not_the_place_of_the_first() {
        let mut downloads = Downloads {
            names: vec!["results.json".into(), "results-2.json".into()],
            ..Downloads::default()
        };
        made(&mut downloads, "results.json", None, b"{}");
        assert_eq!(downloads.note(), Some(Note::Saved("results-3.json".into())));
        // Another kind of the same name is another file.
        made(&mut downloads, "results.csv", None, b"a,b");
        assert_eq!(downloads.note(), Some(Note::Saved("results.csv".into())));
    }

    #[test]
    fn a_file_of_a_kind_that_cannot_be_kept_is_refused_in_a_line_and_nothing_is_written() {
        let mut downloads = Downloads::default();
        assert!(made(
            &mut downloads,
            "tool.exe",
            Some("application/octet-stream"),
            &[0, 159, 146, 150]
        )
        .is_empty());
        assert_eq!(downloads.note(), Some(Note::Refused(NO_SUCH_KIND.into())));
        assert_eq!(downloads.note().unwrap().action(), None);
        assert!(downloads.let_go_of_note());
        // A name is no proof of what is in the file.
        assert!(made(&mut downloads, "table.csv", None, &[0, 1, 2]).is_empty());
        assert_eq!(downloads.note(), Some(Note::Refused(NOT_AS_NAMED.into())));
        assert!(made(
            &mut downloads,
            "long.json",
            None,
            &vec![b' '; BOOK_LIMIT + 1]
        )
        .is_empty());
        assert_eq!(downloads.note(), Some(Note::Refused(TOO_LARGE.into())));
    }

    #[test]
    fn a_file_at_an_address_that_says_nothing_of_its_kind_is_told_by_what_comes() {
        use kobo_sdk::{Context, TaskOutcome};
        let url = Url::parse("https://example.org/export?id=7").unwrap();
        for (bytes, ending) in [
            (b"{\"rows\": []}".as_slice(), Some(".json")),
            (b"Plain words.".as_slice(), Some(".txt")),
            (b"%PDF-1.7\n%%EOF".as_slice(), Some(".pdf")),
            (b"MZ\x90\x00\x03\x00\xff\xfe".as_slice(), None),
        ] {
            let mut downloads = Downloads::default();
            let mut c = Context::default();
            downloads.keep_from(&mut c, &url, Some("export"), false);
            assert_eq!(downloads.note(), Some(Note::Saving("export".into(), 0)));
            named(&mut downloads, &mut c);
            let task = downloads.task.unwrap();
            assert!(downloads.task(&mut c, task, &TaskOutcome::Completed(bytes.to_vec())));
            let t = downloads.transfer.as_ref().unwrap();
            match ending {
                Some(ending) => {
                    assert!(t.key.ends_with(ending), "{} for {ending}", t.key);
                    assert!(matches!(t.phase, Phase::Saving));
                }
                None => assert_eq!(downloads.note(), Some(Note::Refused(NO_SUCH_KIND.into()))),
            }
        }
    }

    #[test]
    fn the_line_can_be_put_away_while_a_file_comes_and_says_when_it_is_here() {
        use kobo_sdk::{Context, StoreResult, TaskOutcome};
        let mut downloads = Downloads::default();
        let mut c = Context::default();
        let url = Url::parse("https://example.org/manual.pdf").unwrap();
        downloads.keep_from(&mut c, &url, None, false);
        named(&mut downloads, &mut c);
        assert!(matches!(downloads.note(), Some(Note::Saving(..))));
        assert_eq!(
            downloads.note().unwrap().action(),
            Some((STOP_KEEPING, "Cancel"))
        );
        assert!(
            !downloads.is_in_the_way(),
            "the reader may go on to other pages"
        );
        assert!(downloads.let_go_of_note());
        assert_eq!(downloads.note(), None);
        let task = downloads.task.unwrap();
        let bytes = b"%PDF-1.4\n%%EOF".to_vec();
        let size = u32::try_from(bytes.len()).unwrap();
        assert!(downloads.task(&mut c, task, &TaskOutcome::Completed(bytes)));
        let key = downloads.transfer.as_ref().unwrap().key.clone();
        let wrote = StoreResult::ShelfWritten {
            name: key.clone(),
            size,
        };
        assert!(downloads.shelf(&mut c, &key, &wrote));
        assert_eq!(downloads.note(), Some(Note::Saved("manual.pdf".into())));
        assert!(
            downloads.pdf.is_none(),
            "one that was asked to be kept is not opened unasked"
        );
    }

    /// Says that all that was written since has reached the shelf, and gives
    /// back the files of it by the names they are shown under.
    fn written(downloads: &mut Downloads, c: &mut kobo_sdk::Context) -> Vec<(String, Vec<u8>)> {
        use kobo_sdk::{Command, StoreRequest, StoreResult};
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        for command in c.take_commands() {
            if let Command::Store(StoreRequest::ShelfWrite { name, bytes, .. }) = command {
                let size = u32::try_from(bytes.len()).unwrap();
                files.push((download_name(&name), bytes));
                let wrote = StoreResult::ShelfWritten {
                    name: name.clone(),
                    size,
                };
                assert!(downloads.shelf(c, &name, &wrote));
            }
        }
        files
    }

    #[test]
    fn files_that_wait_keep_their_names_and_what_the_page_made_and_come_in_order() {
        use kobo_sdk::{Context, TaskOutcome};
        let mut downloads = Downloads::default();
        let mut c = Context::default();
        let url = |path: &str| Url::parse(&format!("https://example.org{path}")).unwrap();
        downloads.keep_from(&mut c, &url("/export?id=1"), Some("one.csv"), false);
        named(&mut downloads, &mut c);
        downloads.keep(&mut c, "two.json", None, b"{}".to_vec());
        downloads.keep_from(&mut c, &url("/export?id=3"), Some("three.csv"), false);
        // One that cannot be kept says so and stops nothing that is coming.
        downloads.keep(&mut c, "tool.exe", None, vec![0, 159]);
        assert_eq!(downloads.note(), Some(Note::Refused(NO_SUCH_KIND.into())));
        assert!(downloads.let_go_of_note());
        assert_eq!(downloads.note(), Some(Note::Saving("one.csv".into(), 0)));
        let _ = c.take_commands();
        let task = downloads.task.unwrap();
        assert!(downloads.task(&mut c, task, &TaskOutcome::Completed(b"1".to_vec())));
        assert_eq!(
            written(&mut downloads, &mut c),
            [("one.csv".to_owned(), b"1".to_vec())]
        );
        named(&mut downloads, &mut c);
        assert_eq!(
            written(&mut downloads, &mut c),
            [("two.json".to_owned(), b"{}".to_vec())]
        );
        assert_eq!(downloads.note(), Some(Note::Saving("three.csv".into(), 0)));
    }

    #[test]
    fn more_than_may_wait_is_refused_in_a_line_and_the_rest_still_comes() {
        let mut downloads = Downloads::default();
        let mut c = kobo_sdk::Context::default();
        let url = Url::parse("https://example.org/one.pdf").unwrap();
        downloads.keep_from(&mut c, &url, None, false);
        named(&mut downloads, &mut c);
        let long = vec![b'a'; BOOK_LIMIT];
        for name in ["a.txt", "b.txt"] {
            downloads.keep(&mut c, name, None, long.clone());
            assert!(matches!(downloads.note(), Some(Note::Saving(..))));
        }
        downloads.keep(&mut c, "c.txt", None, b"c".to_vec());
        assert_eq!(downloads.note(), Some(Note::Refused(TOO_MANY.into())));
        assert_eq!(downloads.waiting.len(), 2);
        assert!(downloads.busy());
    }

    #[test]
    fn giving_up_a_file_that_waits_for_its_name_begins_the_next() {
        let mut downloads = Downloads::default();
        let mut c = kobo_sdk::Context::default();
        downloads.keep(&mut c, "one.json", None, b"{}".to_vec());
        downloads.keep(&mut c, "two.json", None, b"[]".to_vec());
        downloads.stop_keeping(&mut c);
        assert_eq!(downloads.note(), Some(Note::Saving("two.json".into(), 0)));
        let _ = c.take_commands();
        named(&mut downloads, &mut c);
        assert_eq!(
            written(&mut downloads, &mut c),
            [("two.json".to_owned(), b"[]".to_vec())]
        );
    }

    #[test]
    fn a_marked_link_is_kept_as_what_its_address_says_when_the_page_gives_no_name() {
        let url = Url::parse("https://example.org/data/report.json").unwrap();
        let marked = Downloads::wish_at(&url, Some(""), None, false);
        assert_eq!(marked.format, Some(Format::Data("json")));
        // One that is only followed is a page until its server says otherwise.
        assert_eq!(Downloads::wish_at(&url, None, None, false).format, None);
    }

    #[test]
    fn a_name_is_taken_from_when_its_file_is_kept_and_by_files_of_earlier_days() {
        use kobo_sdk::{Context, StoreResult, TaskOutcome};
        let mut downloads = Downloads::default();
        let mut c = Context::default();
        let url = Url::parse("https://example.org/guide.pdf").unwrap();
        // This one has the screen at once. The shelf says meanwhile that there
        // is one of its name already.
        downloads.keep_from(&mut c, &url, None, true);
        let older = "download-guide-00000000000000aa.pdf".to_owned();
        assert!(!downloads.hear_list(&mut c, &StoreResult::Shelf(vec![(older, 1)])));
        let task = downloads.task.unwrap();
        let _ = c.take_commands();
        let pdf = TaskOutcome::Completed(b"%PDF-1.4\n%%EOF".to_vec());
        assert!(downloads.task(&mut c, task, &pdf));
        assert_eq!(written(&mut downloads, &mut c)[0].0, "guide-2.pdf");
        assert!(downloads.names.contains(&"guide-2.pdf".to_owned()));
    }

    #[test]
    fn the_newest_file_is_listed_first_in_a_later_session_too() {
        use kobo_sdk::{Context, StoreResult};
        let now = tag_now() >> 32;
        let file = |name: &str, tag: u64| (format!("download-{name}-{tag:016x}.pdf"), 1);
        let shelf = vec![
            file("hashed", u64::MAX - 5),
            file("first", (now - 90) << 32),
            file("last", (now - 2) << 32),
            file("unset", 1_000 << 32),
            file("second", (now - 60) << 32),
        ];
        let mut downloads = Downloads::default();
        downloads.hear_list(&mut Context::default(), &StoreResult::Shelf(shelf));
        let names: Vec<_> = downloads
            .files
            .iter()
            .map(|f| download_name(&f.0))
            .collect();
        let order = ["last", "second", "first", "hashed", "unset"];
        assert_eq!(names, order.map(|name| format!("{name}.pdf")));
        let (a, b) = (tag_now(), tag_now());
        assert!(a != b && a >> 32 >= now);
    }

    #[test]
    fn an_answer_about_something_else_does_not_begin_a_file() {
        use kobo_sdk::{Context, StoreError, StoreResult};
        let mut downloads = Downloads::default();
        let mut c = Context::default();
        downloads.keep(&mut c, "one.json", None, b"{}".to_vec());
        let other = StoreResult::Forgotten {
            key: "bookmarks".into(),
        };
        assert!(!downloads.hear_list(&mut c, &other));
        assert!(downloads.wish.is_some());
        // Without a list it is kept all the same.
        assert!(downloads.hear_list(&mut c, &StoreResult::Denied(StoreError::Unwritable)));
        assert!(downloads.upload.is_some());
    }

    #[test]
    fn a_table_or_a_record_is_opened_as_it_is_written() {
        let log = b"<html><p>Line one</p>";
        let words = |name: &str| format!("{:?}", kobo_doc::read(&read_as(name), log).unwrap());
        for name in ["a.json", "a.csv", "a.xml", "a.LOG"] {
            assert!(words(name).contains("<p>"), "{name}");
        }
        assert!(!words("a.html").contains("<p>"));
    }

    #[test]
    fn a_file_opened_from_the_line_leads_back_to_the_page_when_it_is_closed() {
        use kobo_sdk::{ActionId, Context};
        let mut downloads = Downloads::default();
        let mut c = Context::default();
        let url = Url::parse("https://example.org/manual.pdf").unwrap();
        downloads.keep_from(&mut c, &url, None, false);
        named(&mut downloads, &mut c);
        downloads.transfer.as_mut().unwrap().phase = Phase::Complete;
        downloads.open_kept(&mut c);
        assert!(downloads.visible && downloads.pdf.is_some());
        assert!(downloads.action(&mut c, ActionId::BACK));
        assert!(!downloads.visible && downloads.note().is_none());
    }

    #[test]
    fn real_epubs_and_image_books_open_in_the_reader() {
        let book = kobo_doc::epub::write(
            "Harbour",
            None,
            &[kobo_doc::epub::Chapter {
                title: "Pier".into(),
                body: "Morning tide".into(),
            }],
        )
        .unwrap();
        assert_eq!(
            Format::Epub.prepare("harbour.epub", book.clone()).unwrap(),
            book
        );
        let pixels = kobo_image::encode_png_grey(2, 2, &[0, 85, 170, 255]).unwrap();
        assert!(Format::Jpeg.prepare("cover.jpg", pixels.clone()).is_none());
        let picture = Format::Png.prepare("cover.png", pixels).unwrap();
        assert_eq!(kobo_doc::epub::parse(&picture).unwrap().images.len(), 1);
    }

    #[test]
    fn refuse_disguised_files_and_over_limit_text() {
        for path in [
            "tool.exe",
            "manual.pdf.html",
            "file.zip",
            "download?name=x.epub",
        ] {
            assert!(!supported(
                &Url::parse(&format!("https://example.com/{path}")).unwrap()
            ));
        }
        assert!(Format::Epub
            .prepare("broken.epub", b"PK\x03\x04".to_vec())
            .is_none());
        assert!(Format::Text.prepare("binary.txt", vec![0, 1, 2]).is_none());
        assert!(Format::Text
            .prepare("large.txt", vec![b'a'; BOOK_LIMIT + 1])
            .is_none());
    }

    fn transfer() -> Transfer {
        let mut t =
            Transfer::new(Url::parse("https://archive.org/download/book/book.epub").unwrap());
        t.reserve();
        t.reserved();
        t
    }
    #[test]
    fn filename_is_confined_ascii_bounded_and_keeps_extension() {
        for path in [
            "/../.hidden.epub",
            "/%2f..%2fbook.epub?x=y",
            "/中文.epub",
            "/",
            "/file.exe",
        ] {
            let key = filename(&Url::parse(&format!("https://example.com{path}")).unwrap());
            assert!(key.starts_with("download-"));
            assert!(key.len() <= 64);
            assert!(!key.contains('/'));
            assert!(!key.contains('\\'));
            assert!(key
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-_".contains(&b)));
        }
        assert!(has_extension(&transfer().key, "epub"));
        assert_ne!(transfer().key, transfer().key);
        assert!(transfer().key.len() <= 64);
        let long = Url::parse(&format!("https://example.org/{}.epub", "a".repeat(100))).unwrap();
        assert!(has_extension(&filename(&long), "epub"));
    }
    #[test]
    fn chunk_acknowledgement_controls_progress_and_publication() {
        let mut t = transfer();
        assert!(t.received(CHUNK));
        assert_eq!(t.done, 0);
        assert!(!t.is_last());
        assert!(t.saved(CHUNK));
        assert!(t.received(17));
        assert!(t.is_last());
        assert!(t.saved(CHUNK + 17));
        assert_eq!(t.phase, Phase::Complete);
    }
    #[test]
    fn oversized_empty_and_wrong_saved_size_fail() {
        let mut t = transfer();
        assert!(!t.received(CHUNK + 1));
        let mut t = transfer();
        assert!(!t.received(0));
        let mut t = transfer();
        assert!(t.received(12));
        assert!(!t.saved(11));
    }
    #[test]
    fn cap_is_not_silently_truncated() {
        let mut t = transfer();
        t.done = MAX_BYTES;
        assert!(!t.received(1));
        let mut t = transfer();
        t.done = MAX_BYTES;
        assert!(t.received(0));
        assert!(t.saved(MAX_BYTES));
        assert_eq!(t.phase, Phase::Complete);
    }
    #[test]
    fn cancel_retires_unacknowledged_bytes() {
        let mut t = transfer();
        assert!(t.received(12));
        t.cancel();
        assert_eq!(t.done, 0);
        assert_eq!(t.phase, Phase::Cancelled);
    }
}

/// Runtime wiring is kept separate from the pure acknowledgement state above.
#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "list, viewer and transfer states can change independently"
)]
pub struct Downloads {
    pub transfer: Option<Transfer>,
    /// A file that waits to hear which names are taken.
    wish: Option<Wish>,
    /// The names the kept files are shown under.
    names: Vec<String>,
    /// Whether the file in hand is kept behind the page, with only a line
    /// over the bar to say so.
    quiet: bool,
    /// Why a file was not kept, when it never came as far as a transfer.
    refused: Option<&'static str>,
    /// The reader has put the line away while the file is still coming.
    hushed: bool,
    /// The file is open from the line on the page, which is where closing it
    /// leads back to.
    from_note: bool,
    /// The file kept last, which the list begins with.
    newest: Option<String>,
    /// What was asked for while another file was on its way, in that order.
    waiting: std::collections::VecDeque<Wish>,
    /// How the file in hand is asked for, if its site is to know who asks.
    site: Option<Site>,
    /// The page or the address gave it this name, and its number waits for
    /// the shelf to say which names are taken.
    called: Option<String>,
    overflow: bool,
    task: Option<kobo_sdk::TaskId>,
    local: Option<kobo_sdk::ShelfDownload>,
    pub book: kobo_bookview::BookView,
    pub pdf: Option<kobo_bookview::pdf::Pdf>,
    open_pdf: bool,
    pub visible: bool,
    pub previewing_pdf: bool,
    pub preview_failed: bool,
    pub listing: bool,
    pub files: Vec<(String, u32)>,
    /// The first file on the page of the list, and where the pages before it
    /// began. How many go on one depends on the panel and the text size.
    list_from: usize,
    list_back: Vec<usize>,
    delete: Option<Deletion>,
    opening: bool,
    retry_wait: bool,
    chunk_retries: u8,
    total_retries: u8,
    incoming: Vec<u8>,
    upload: Option<kobo_sdk::ShelfUpload>,
    pdf_tail: Vec<u8>,
    /// The article of the page in front, while it is shown as a book.
    article: Option<ReaderMode>,
    /// The book made of it, for as long as it is open and not saved.
    unsaved: Option<Book>,
    /// Its way to the shelf, under this name.
    saving: Option<(String, kobo_sdk::ShelfUpload)>,
    places: Places,
}
enum Deletion {
    Confirm(String),
    Pending(String),
    Failed,
}

impl Downloads {
    /// Nothing under way, with only what is remembered of articles.
    pub fn anew(self) -> Self {
        Self {
            places: self.places,
            ..Self::default()
        }
    }

    /// Opens the article of a page in the reader, without saving it.
    pub fn read_article(
        &mut self,
        c: &mut kobo_sdk::Context,
        page: &super::Loaded,
        scripted: Option<&mut super::scripted::Scripted>,
        colour: bool,
    ) {
        if self.visible || self.busy() {
            return;
        }
        let html = article_html(page, scripted);
        self.article = Some(ReaderMode::new(c, &page.url, html, colour));
        self.visible = true;
        self.listing = false;
    }

    /// Goes back to the page from its article. False when none is open.
    pub fn leave_article(&mut self, c: &mut kobo_sdk::Context) -> bool {
        let Some(mut article) = self.article.take() else {
            return false;
        };
        if let Some(memory) = self.book.memory() {
            self.places.keep(article.address(), memory);
        }
        article.end(c);
        self.book.close(c);
        self.unsaved = None;
        self.visible = false;
        true
    }

    /// Puts the open article on the shelf, where Books finds it too. It goes
    /// there piece by piece while its reader reads on.
    fn keep_article(&mut self, c: &mut kobo_sdk::Context) {
        let Some(article) = &self.article else {
            return;
        };
        if self.saving.is_some() {
            return;
        }
        let Some(book) = &self.unsaved else {
            return;
        };
        let key = shelf_name(article.address(), &book.title);
        let mut upload = kobo_sdk::ShelfUpload::new(key.clone(), book.epub.clone());
        upload.start(c);
        self.saving = Some((key, upload));
        self.book.offer_keeping(true);
    }

    /// Hears how far that is. False when the answer is about something else.
    fn article_saved(
        &mut self,
        c: &mut kobo_sdk::Context,
        name: &str,
        result: &kobo_sdk::StoreResult,
    ) -> bool {
        let Some((key, upload)) = &mut self.saving else {
            return false;
        };
        if name != key {
            return false;
        }
        match upload.advance(c, result) {
            kobo_sdk::ShelfProgress::Done => {
                self.saving = None;
                self.unsaved = None;
            }
            kobo_sdk::ShelfProgress::Failed(_) => {
                self.saving = None;
                self.book.offer_keeping(false);
                self.book
                    .say("Could not save this article. Check the available space.");
            }
            _ => {}
        }
        true
    }

    fn article_task(
        &mut self,
        c: &mut kobo_sdk::Context,
        id: kobo_sdk::TaskId,
        outcome: &kobo_sdk::TaskOutcome,
    ) -> bool {
        let Some(article) = &mut self.article else {
            return false;
        };
        match article.task(c, id, outcome) {
            Step::Elsewhere => return false,
            Step::Waiting => {}
            Step::Ready(made) => {
                let memory = self.places.of(article.address());
                if self
                    .book
                    .open_bytes(c, "article.epub", &made.epub, memory)
                    .is_ok()
                {
                    self.book.set_web_source(&article.address().to_string());
                    self.book.offer_keeping(false);
                    self.unsaved = Some(made);
                } else {
                    article.refuse("Cobalt could not open this article.");
                }
            }
        }
        true
    }

    /// The paired computer's answer for the article [`Self::await_article`]
    /// shows. A whole book is saved as Browse saves its own. Anything else,
    /// or none, and Browse makes the book from the page, as it would have
    /// with no computer; the owner is told nothing about the computer.
    pub fn article_arrived(
        &mut self,
        c: &mut kobo_sdk::Context,
        page: Option<&super::Loaded>,
        scripted: Option<&mut super::scripted::Scripted>,
        book: Option<Vec<u8>>,
        colour: bool,
    ) {
        let Some(t) = &self.transfer else {
            return;
        };
        if t.article.is_none() || t.phase != Phase::Saving || self.upload.is_some() {
            return;
        }
        let url = t.url.clone();
        let fallback = page.map(|page| page.title.as_str());
        let made = book
            .and_then(|bytes| Format::Epub.prepare("", bytes))
            .and_then(|epub| {
                // The book's own title names the file, as it does for a book
                // made here, so exporting the page again replaces it.
                let title = kobo_doc::epub::names(&epub)
                    .ok()
                    .and_then(|about| about.title)
                    .filter(|title| !title.trim().is_empty())
                    .or_else(|| fallback.map(str::to_owned))?;
                Some(Book { title, epub })
            });
        let book = match (made, page) {
            (Some(book), _) => Ok(book),
            (None, Some(page)) => article(page, scripted, colour),
            (None, None) => Err(UNAVAILABLE.to_owned()),
        };
        self.save_article(c, &url, book);
    }

    /// Starts an export only if no other transfer is on screen.
    pub fn await_article(&mut self, page: &super::Loaded) -> bool {
        if self.visible || self.busy() {
            return false;
        }
        let mut t = Transfer::with_format(page.url.without_fragment(), Some(Format::Epub));
        t.article = Some(page.title.clone());
        t.phase = Phase::Saving;
        self.transfer = Some(t);
        self.preview_failed = false;
        self.open_pdf = false;
        self.visible = true;
        self.listing = false;
        true
    }

    // Re-exporting the same article replaces the finished book only on the
    // final acknowledged write. A failed update must never delete that book.
    fn save_article(
        &mut self,
        c: &mut kobo_sdk::Context,
        address: &Url,
        book: Result<Book, String>,
    ) {
        let Some(t) = &mut self.transfer else {
            return;
        };
        let url = address.without_fragment();
        match book {
            Ok(book) => {
                t.key = shelf_name(&url, &book.title);
                t.article = Some(book.title);
                t.phase = Phase::Saving;
                let mut upload = kobo_sdk::ShelfUpload::new(t.key.clone(), book.epub);
                upload.start(c);
                self.upload = Some(upload);
            }
            Err(reason) => t.fail(&reason),
        }
    }

    /// Keeps what came in place of a page, when it is a file that says so
    /// itself. It is asked for again from where it came, piece by piece, so
    /// that one too long for a page is still whole.
    pub fn keep_instead_of_page(
        &mut self,
        c: &mut kobo_sdk::Context,
        url: &Url,
        bytes: &[u8],
    ) -> bool {
        if self.visible {
            return false;
        }
        let Some(kind) = Format::of_bytes(bytes) else {
            return false;
        };
        self.take_up(
            c,
            Wish {
                from: Source::There(url.clone(), None),
                name: url.path().to_owned(),
                format: Some(kind),
                in_front: kind == Format::Pdf,
            },
        );
        true
    }

    /// Keeps a file that is at hand whole: one a page made, or one a server
    /// sent to be kept. The name is what either called it, and may be empty.
    pub fn keep(
        &mut self,
        c: &mut kobo_sdk::Context,
        name: &str,
        kind: Option<&str>,
        bytes: Vec<u8>,
    ) {
        let format = ending_of(name)
            .and_then(Format::of_ending)
            .or_else(|| kind.and_then(Format::of_type))
            .or_else(|| Format::of_whole(&bytes));
        let Some(format) = format else {
            return self.refuse(NO_SUCH_KIND);
        };
        if bytes.len() > format.limit() {
            return self.refuse(TOO_LARGE);
        }
        self.take_up(
            c,
            Wish {
                from: Source::Here(bytes),
                name: name.to_owned(),
                format: Some(format),
                in_front: false,
            },
        );
    }

    /// Keeps the file at an address, under the name the page gave it if it
    /// gave one. One that is `in_front` has the screen while it comes: a PDF
    /// that was only linked to, which is followed to be read and is opened
    /// when it is here, and a file asked for where no page of Browse's own is
    /// shown to put a line over.
    pub fn keep_from(
        &mut self,
        c: &mut kobo_sdk::Context,
        url: &Url,
        name: Option<&str>,
        in_front: bool,
    ) {
        let wish = Self::wish_at(url, name, None, in_front);
        self.take_up(c, wish);
    }
    /// The same for a file a page marks to be kept, which its site gives only
    /// to those it knows.
    pub(crate) fn keep_from_site(
        &mut self,
        c: &mut kobo_sdk::Context,
        url: &Url,
        name: &str,
        site: Option<Site>,
    ) {
        self.take_up(c, Self::wish_at(url, Some(name), site, false));
    }
    fn wish_at(url: &Url, name: Option<&str>, site: Option<Site>, in_front: bool) -> Wish {
        // A file that is asked for to be kept is kept as what its address says
        // it is. An address that was only followed may end like a table and
        // lead to a page about one.
        let format = match name {
            Some(name) => ending_of(name)
                .and_then(Format::of_ending)
                .or_else(|| ending_of(url.path()).and_then(Format::of_ending)),
            None => Format::of(url),
        };
        let name = name.filter(|name| !name.trim().is_empty());
        Wish {
            from: Source::There(url.clone(), site),
            name: name.unwrap_or(url.path()).to_owned(),
            format,
            in_front,
        }
    }

    /// Begins with a file, or lets it wait behind one that is on its way.
    /// Behind a screen of Browse's own nothing would ever take it up again.
    fn take_up(&mut self, c: &mut kobo_sdk::Context, wish: Wish) {
        if self.engaged() {
            self.line_up(wish);
        } else if !self.visible {
            self.refused = None;
            self.wish_for(c, wish);
        }
    }
    /// Lets a file wait its turn as it was asked for, with what the page made
    /// of it. It comes behind the page then, which its reader has gone on with.
    fn line_up(&mut self, mut wish: Wish) {
        let held: usize = self.waiting.iter().map(Wish::held).sum();
        if self.waiting.len() >= MAX_WAITING || held + wish.held() > MAX_HELD {
            self.overflow = true;
            return self.refuse(TOO_MANY);
        }
        wish.in_front = false;
        self.waiting.push_back(wish);
    }
    /// Begins with the next file that waits. True when there was one.
    fn start_next(&mut self, c: &mut kobo_sdk::Context) -> bool {
        let next = self.waiting.pop_front();
        let is_one = next.is_some();
        if let Some(wish) = next {
            self.wish_for(c, wish);
        }
        is_one
    }

    /// Whether a file is on its way or waits for its name.
    fn engaged(&self) -> bool {
        self.wish.is_some() || self.busy()
    }
    /// Says why a file is not kept. One that is on its way goes on coming.
    fn refuse(&mut self, why: &'static str) {
        self.refused = Some(why);
        if self.engaged() {
            return;
        }
        self.transfer = None;
        self.quiet = true;
        self.hushed = false;
    }
    /// Asks which names are taken before the file is given one. One that has
    /// the screen is begun at once under the names that are known, so that
    /// there is something on it.
    fn wish_for(&mut self, c: &mut kobo_sdk::Context, wish: Wish) {
        self.transfer = None;
        self.hushed = false;
        self.from_note = false;
        self.quiet = !wish.in_front;
        self.visible = wish.in_front;
        self.listing = false;
        if wish.in_front {
            self.called = Some(wish.name.clone());
            self.begin(c, wish);
        } else {
            self.wish = Some(wish);
        }
        c.shelf().list();
    }
    /// A name nobody has yet: the second file of a name is told from the
    /// first by a number, and neither takes the place of the other.
    fn free_stem(&self, name: &str, format: Option<Format>) -> String {
        let stem = stem_of(name);
        let is_taken = |stem: &str| {
            self.names.iter().any(|taken| match format {
                Some(kind) => *taken == format!("{stem}.{}", kind.ending()),
                None => taken.rsplit_once('.').map_or(taken.as_str(), |(s, _)| s) == stem,
            })
        };
        if !is_taken(&stem) {
            return stem;
        }
        (2..1000)
            .map(|n| {
                let number = format!("-{n}");
                let room = 24_usize.saturating_sub(number.len()).min(stem.len());
                format!("{}{number}", &stem[..room])
            })
            .find(|stem| !is_taken(stem))
            .unwrap_or(stem)
    }
    fn begin(&mut self, c: &mut kobo_sdk::Context, wish: Wish) {
        let Wish {
            from,
            name,
            format,
            in_front,
        } = wish;
        let stem = self.free_stem(&name, format);
        let url = match &from {
            Source::There(url, _) => url.clone(),
            Source::Here(_) => Url::parse("https://downloads.invalid/local").unwrap(),
        };
        let mut t = Transfer::named(url, &stem, format);
        self.clear_buffers();
        self.chunk_retries = 0;
        self.total_retries = 0;
        self.retry_wait = false;
        self.preview_failed = false;
        self.open_pdf = in_front && format == Some(Format::Pdf);
        match from {
            Source::There(_, site) => {
                t.reserved();
                self.transfer = Some(t);
                self.site = site;
                self.fetch(c);
            }
            Source::Here(bytes) => {
                // One that a page made is all here, and is not streamed.
                let data = format.and_then(|kind| whole(kind, t.title(), bytes));
                let Some(data) = data else {
                    self.refuse(NOT_AS_NAMED);
                    self.start_next(c);
                    return;
                };
                t.phase = Phase::Saving;
                let mut upload = kobo_sdk::ShelfUpload::new(t.key.clone(), data);
                upload.start(c);
                self.upload = Some(upload);
                self.transfer = Some(t);
            }
        }
    }

    /// What the line over the bar says, while the page is in front.
    pub fn note(&self) -> Option<Note> {
        if self.visible || !self.quiet {
            return None;
        }
        if let Some(why) = self.refused {
            return Some(Note::Refused(why.into()));
        }
        if let Some(wish) = self.wish.as_ref().filter(|_| !self.hushed) {
            let name = match wish.format {
                Some(kind) => format!("{}.{}", stem_of(&wish.name), kind.ending()),
                None => stem_of(&wish.name),
            };
            return Some(Note::Saving(name, 0));
        }
        let t = self.transfer.as_ref()?;
        let name = download_label(&t.key);
        match &t.phase {
            Phase::Reserving | Phase::Fetching | Phase::Saving if !self.hushed => {
                Some(Note::Saving(name, t.done + self.incoming.len()))
            }
            Phase::Complete => Some(Note::Saved(name)),
            Phase::Failed(why) => Some(Note::Refused(why.clone())),
            _ => None,
        }
    }
    /// Puts the line away, as the next touch of the page does. A file that is
    /// still coming goes on coming, and says so again when it is here. True
    /// when there was a line.
    pub fn let_go_of_note(&mut self) -> bool {
        let Some(note) = self.note() else {
            return false;
        };
        if matches!(note, Note::Saving(..)) {
            self.hushed = true;
        } else if self.engaged() {
            self.refused = None;
        } else {
            self.transfer = None;
            self.refused = None;
            self.quiet = false;
        }
        true
    }
    /// Opens the file the line says is saved.
    pub fn open_kept(&mut self, c: &mut kobo_sdk::Context) {
        if self
            .note()
            .is_some_and(|note| matches!(note, Note::Saved(_)))
        {
            self.quiet = false;
            self.visible = true;
            self.from_note = true;
            self.action(c, kobo_sdk::action_id("download-open"));
        }
    }
    /// Gives up the file that is on its way, and what is here of it.
    pub fn stop_keeping(&mut self, c: &mut kobo_sdk::Context) {
        if self.wish.take().is_some() {
            self.quiet = false;
            self.start_next(c);
            return;
        }
        if self.quiet && self.busy() {
            self.visible = true;
            self.action(c, kobo_sdk::action_id("download-cancel"));
            self.visible = false;
        }
    }
    /// A file that was opened from the line on the page leaves no screen of
    /// its own behind when it is closed.
    fn back_to_page(&mut self) {
        let rests = self
            .transfer
            .as_ref()
            .is_some_and(|t| t.phase == Phase::Complete);
        if self.from_note
            && self.visible
            && rests
            && !self.opening
            && !self.listing
            && self.pdf.is_none()
            && !self.book.is_open()
            && !self.book.preparing_cover()
        {
            self.from_note = false;
            self.visible = false;
            self.transfer = None;
        }
    }
    /// The next file that waited, once the one before it is done with.
    fn next_in_line(&mut self, c: &mut kobo_sdk::Context) {
        let done = self.transfer.as_ref().is_some_and(|t| {
            matches!(
                t.phase,
                Phase::Complete | Phase::Failed(_) | Phase::Cancelled
            )
        });
        if !done {
            return;
        }
        let kept = self.transfer.as_ref();
        let kept = kept.filter(|t| t.phase == Phase::Complete && t.key.starts_with("download-"));
        if let Some(name) = kept.map(|t| download_name(&t.key)) {
            // The next of this name is another file, also when the shelf has
            // not been looked at since.
            if !self.names.contains(&name) {
                self.names.push(name);
            }
        }
        if !self.quiet {
            return;
        }
        self.hushed = false;
        if let Some(t) = self
            .transfer
            .as_ref()
            .filter(|t| t.phase == Phase::Complete)
        {
            self.newest = Some(t.key.clone());
        }
        if self
            .transfer
            .as_ref()
            .is_some_and(|t| t.phase == Phase::Cancelled)
        {
            self.transfer = None;
            self.quiet = false;
        }
        self.start_next(c);
    }

    fn delete_action(&mut self, c: &mut kobo_sdk::Context, a: kobo_sdk::ActionId) -> bool {
        use kobo_sdk::action_id;
        if matches!(self.delete, Some(Deletion::Pending(_))) {
            return true;
        }
        if let Some(state) = self.delete.take() {
            if let Deletion::Confirm(key) = state {
                if a == action_id("delete-file") && self.files.iter().any(|(name, _)| name == &key)
                {
                    c.shelf().remove(key.clone());
                    self.delete = Some(Deletion::Pending(key));
                }
            }
            return true;
        }
        let asked = self
            .listed(&c.metrics())
            .find(|i| a == action_id(&format!("delete-file-{i}")));
        if let Some(i) = asked {
            self.delete = Some(Deletion::Confirm(self.files[i].0.clone()));
            return true;
        }
        false
    }

    // Keep only URLs in memory. Nothing of the next file is fetched while
    // the one before it is on its way, so it cannot interrupt a shelf write.
    pub fn enqueue(&mut self, url: &Url) -> bool {
        if !self.visible
            || self.listing
            || self.article.is_some()
            || self.transfer.is_none()
            || !supported(url)
        {
            return false;
        }
        if self.waiting.len() < MAX_WAITING {
            self.waiting
                .push_back(Self::wish_at(url, None, None, false));
        } else {
            self.overflow = true;
        }
        true
    }
    fn advance_queue(&mut self, c: &mut kobo_sdk::Context) {
        self.visible = false;
        self.overflow = false;
        self.transfer = None;
        self.start_next(c);
    }
    pub fn list(&mut self, c: &mut kobo_sdk::Context) {
        if self.busy() || !self.waiting.is_empty() {
            return;
        }
        self.visible = true;
        self.listing = true;
        self.list_from = 0;
        self.list_back.clear();
        c.shelf().list();
    }
    /// Hears what is on the shelf. A file that waited for its name is begun
    /// now, and that is the true this returns.
    pub fn hear_list(&mut self, c: &mut kobo_sdk::Context, result: &kobo_sdk::StoreResult) -> bool {
        if let kobo_sdk::StoreResult::Shelf(files) = result {
            let kept = |name: &str| name.starts_with("download-");
            self.names = files
                .iter()
                .filter(|(name, _)| kept(name))
                .map(|(name, _)| download_name(name))
                .collect();
            self.files = files
                .iter()
                .filter(|(name, _)| kept(name) && (is_read(name) || has_extension(name, "pdf")))
                .cloned()
                .collect();
            // Stable, so that those which do not say when they came stay as
            // the shelf has them, behind those which do.
            self.files.sort_by_key(|(name, _)| {
                let is_newest = self.newest.as_ref() == Some(name);
                (!is_newest, std::cmp::Reverse(dated(name)))
            });
            self.number();
        } else if !matches!(result, kobo_sdk::StoreResult::Denied(_)) {
            // It is about something else that was asked of the storage.
            return false;
        }
        // No list is an answer as well: a name that may be taken is better
        // than a file that never comes.
        match self.wish.take() {
            Some(wish) => {
                self.begin(c, wish);
                true
            }
            None => false,
        }
    }
    /// Gives a file that was begun before the shelf had answered a name nobody
    /// has, as long as nothing of it is written.
    fn number(&mut self) {
        let Some(name) = self.called.take() else {
            return;
        };
        let begun = |t: &&Transfer| t.phase == Phase::Fetching && t.done == 0;
        if let Some(t) = self.transfer.as_ref().filter(begun) {
            let (url, format) = (t.url.clone(), t.format);
            let stem = self.free_stem(&name, format);
            let key = Transfer::named(url, &stem, format).key;
            if let Some(t) = &mut self.transfer {
                t.key = key;
            }
        }
    }
    /// Whether a file holds the screen and may not be left: one that is kept
    /// behind the page is in nobody's way.
    pub fn is_in_the_way(&self) -> bool {
        self.visible && self.busy()
    }
    pub fn busy(&self) -> bool {
        self.opening
            || self.transfer.as_ref().is_some_and(|t| {
                matches!(
                    t.phase,
                    Phase::Reserving | Phase::Fetching | Phase::Saving | Phase::Removing
                )
            })
    }
    fn fetch(&mut self, c: &mut kobo_sdk::Context) {
        if let Some(site) = self.site.take() {
            let most = super::page_length(c);
            let task = site.errand.task(&mut site.kept.cookies(), most);
            let task = task.map(|task| wanted_whole(task, most));
            match task.map(|task| site.errand.send(c, task)) {
                Some(jar::Sent::As(task)) => {
                    self.task = Some(task);
                    self.site = Some(site);
                    return;
                }
                Some(jar::Sent::Crowded) => return self.fail(c, NOT_STARTED),
                Some(jar::Sent::Never) | None => {}
            }
        }
        let Some(t) = &self.transfer else {
            return;
        };
        self.task = c.spawn(kobo_sdk::Task::Fetch {
            url: t.url.to_string(),
            offset: u32::try_from(t.done + self.incoming.len()).expect("bounded by MAX_BYTES"),
            max_bytes: u32::try_from(CHUNK).expect("chunk fits the fetch limit"),
            credential: None,
            headers: Vec::new(),
        });
        if self.task.is_none() {
            self.fail(c, NOT_STARTED);
        }
    }
    fn clear_buffers(&mut self) {
        self.incoming = Vec::new();
        self.upload = None;
        self.site = None;
        self.pdf_tail.clear();
    }
    /// Takes one step with a file that its site is asked for as a page is.
    fn hear_site(
        &mut self,
        c: &mut kobo_sdk::Context,
        site: Site,
        outcome: &kobo_sdk::TaskOutcome,
    ) {
        if matches!(outcome, kobo_sdk::TaskOutcome::Cancelled) {
            return self.fail(c, "The download stopped before it was saved.");
        }
        let Site { errand, kept } = site;
        let led = errand.answered(&mut kept.cookies(), outcome);
        if jar::are_on() {
            let _ = kept.cookies().keep(c);
        }
        match led {
            jar::Led::On(errand) => {
                self.site = Some(Site { errand, kept });
                self.fetch(c);
            }
            // Nothing has gone out yet, and it is asked for as it always was.
            jar::Led::Older(_) => self.fetch(c),
            jar::Led::Done(answer) => self.site_sent(c, answer),
            jar::Led::Failed(_) | jar::Led::Stopped(_) | jar::Led::Who(..) => {
                self.fail(c, NOT_HERE);
            }
        }
    }
    /// Keeps what a site has sent in answer to that.
    fn site_sent(&mut self, c: &mut kobo_sdk::Context, answer: jar::Answer) {
        if !(200..=299).contains(&answer.status) {
            return self.fail(c, NOT_HERE);
        }
        // One that fills all an answer may hold is likely cut off there.
        if u32::try_from(answer.body.len()).map_or(true, |long| long >= super::page_length(c)) {
            return self.fetch(c);
        }
        let Some(t) = &self.transfer else {
            return;
        };
        let attached = answer.attached();
        let says = answer.kind();
        // Whoever has to sign in first is shown a page to do it on.
        let is_page = says.and_then(Format::of_type) == Some(Format::Data("html"));
        if is_page && attached.is_none() && t.format.is_some_and(|k| k != Format::Data("html")) {
            return self.fail(c, NOT_AS_NAMED);
        }
        let called = attached.map(|(name, _)| name).unwrap_or_default();
        let kind = t
            .format
            .or_else(|| ending_of(&called).and_then(Format::of_ending))
            .or_else(|| says.and_then(Format::of_type))
            .or_else(|| Format::of_whole(&answer.body));
        let Some(kind) = kind else {
            return self.fail(c, NO_SUCH_KIND);
        };
        if answer.body.len() > kind.limit() {
            return self.fail(c, TOO_LARGE);
        }
        if t.format.is_none() {
            let (url, title) = (t.url.clone(), t.title().to_owned());
            let called = if called.is_empty() { title } else { called };
            let stem = self.free_stem(&called, Some(kind));
            let mut named = Transfer::named(url, &stem, Some(kind));
            named.reserved();
            self.transfer = Some(named);
        }
        let Some(t) = &mut self.transfer else {
            return;
        };
        match whole(kind, t.title(), answer.body) {
            Some(data) => {
                t.phase = Phase::Saving;
                let mut upload = kobo_sdk::ShelfUpload::new(t.key.clone(), data);
                upload.start(c);
                self.upload = Some(upload);
            }
            None => self.fail(c, NOT_AS_NAMED),
        }
    }
    fn fail(&mut self, c: &mut kobo_sdk::Context, reason: &str) {
        self.clear_buffers();
        if let Some(t) = &mut self.transfer {
            if t.article.is_none() {
                c.shelf().remove(t.key.clone());
            }
            t.fail(reason);
        }
    }
    pub fn task(
        &mut self,
        c: &mut kobo_sdk::Context,
        id: kobo_sdk::TaskId,
        outcome: &kobo_sdk::TaskOutcome,
    ) -> bool {
        let taken = self.hear_task(c, id, outcome);
        if taken {
            self.next_in_line(c);
        }
        taken
    }
    #[expect(
        clippy::too_many_lines,
        reason = "one arm for each way a piece of a file can come or fail to"
    )]
    fn hear_task(
        &mut self,
        c: &mut kobo_sdk::Context,
        id: kobo_sdk::TaskId,
        outcome: &kobo_sdk::TaskOutcome,
    ) -> bool {
        if self.book.woke(c, id, outcome) != kobo_bookview::Step::Elsewhere {
            return true;
        }
        if self.article_task(c, id, outcome) {
            return true;
        }
        if self.task != Some(id) {
            return false;
        }
        self.task = None;
        if self.retry_wait {
            self.retry_wait = false;
            if !matches!(outcome, kobo_sdk::TaskOutcome::Cancelled) {
                self.fetch(c);
            }
            return true;
        }
        if let Some(site) = self.site.take() {
            self.hear_site(c, site, outcome);
            return true;
        }
        match outcome {
            kobo_sdk::TaskOutcome::Completed(bytes) => {
                let Some(t) = &mut self.transfer else {
                    return true;
                };
                self.chunk_retries = 0;
                // What nothing has named says what it is as it comes: at once
                // when it begins as its kind does, and as text when it has
                // all come. What begins as neither is not waited for.
                if t.format.is_none() && t.done == 0 && self.incoming.is_empty() {
                    if let Some(kind) = Format::of_bytes(bytes) {
                        t.settle(kind);
                    } else if !may_be_text(bytes) {
                        self.fail(c, NO_SUCH_KIND);
                        return true;
                    }
                }
                let limit = t.format.map_or(BOOK_LIMIT, Format::limit);
                if bytes.len() > CHUNK || t.done + self.incoming.len() + bytes.len() > limit {
                    self.fail(c, TOO_LARGE);
                    return true;
                }
                if t.format != Some(Format::Pdf) {
                    self.incoming.extend_from_slice(bytes);
                    if bytes.len() == CHUNK {
                        self.fetch(c);
                        return true;
                    }
                    let all = std::mem::take(&mut self.incoming);
                    let Some(kind) = t.format.or_else(|| Format::of_whole(&all)) else {
                        self.fail(c, NO_SUCH_KIND);
                        return true;
                    };
                    t.settle(kind);
                    if let Some(data) = kind.prepare(t.title(), all) {
                        t.phase = Phase::Saving;
                        let mut upload = kobo_sdk::ShelfUpload::new(t.key.clone(), data);
                        upload.start(c);
                        self.upload = Some(upload);
                    } else {
                        self.fail(c, NOT_AS_NAMED);
                    }
                    return true;
                }
                if t.done == 0 && !bytes.starts_with(b"%PDF-") {
                    self.fail(c, "This file is not a PDF.");
                    return true;
                }
                // The last marker can straddle two chunks. An older revision's
                // EOF inside a truncated incremental update is not the end.
                self.pdf_tail
                    .extend_from_slice(&bytes[bytes.len().saturating_sub(1024)..]);
                self.pdf_tail
                    .drain(..self.pdf_tail.len().saturating_sub(1024));
                if bytes.len() < CHUNK && !self.pdf_tail.trim_ascii_end().ends_with(b"%%EOF") {
                    self.fail(c, "The PDF is incomplete.");
                    return true;
                }
                if t.received(bytes.len()) {
                    c.shelf().write(
                        t.key.clone(),
                        u32::try_from(t.done).expect("bounded by MAX_BYTES"),
                        bytes.clone(),
                        t.is_last(),
                    );
                } else {
                    c.shelf().remove(t.key.clone());
                }
            }
            kobo_sdk::TaskOutcome::Failed(
                kobo_sdk::TaskError::Unreachable | kobo_sdk::TaskError::TimedOut,
            ) if self.chunk_retries < 2 && self.total_retries < 8 => {
                self.chunk_retries += 1;
                self.total_retries += 1;
                self.retry_wait = true;
                self.task = c.spawn(kobo_sdk::Task::Sleep {
                    seconds: u32::from(self.chunk_retries) * 2,
                });
                if self.task.is_none() {
                    self.retry_wait = false;
                    self.fail(c, NOT_HERE);
                }
            }
            kobo_sdk::TaskOutcome::Failed(_) => self.fail(c, NOT_HERE),
            kobo_sdk::TaskOutcome::Cancelled => {
                self.fail(c, "The download stopped before it was saved.");
            }
        }
        true
    }
    pub fn action(&mut self, c: &mut kobo_sdk::Context, a: kobo_sdk::ActionId) -> bool {
        let taken = self.act(c, a);
        if taken {
            self.back_to_page();
        }
        taken
    }
    #[expect(
        clippy::too_many_lines,
        reason = "keep the download action dispatch in one place"
    )]
    fn act(&mut self, c: &mut kobo_sdk::Context, a: kobo_sdk::ActionId) -> bool {
        use kobo_sdk::action_id;
        if !self.visible {
            return false;
        }
        if self.transfer.as_ref().is_some_and(|t| {
            t.article.is_some() && (t.phase == Phase::Saving || a == action_id("download-retry"))
        }) {
            return true;
        }
        if let Some(pdf) = &mut self.pdf {
            if pdf.act(c, a) {
                if let Some(done) = self.pdf.take() {
                    done.close(c);
                }
            }
            return true;
        }
        if self.listing {
            if self.delete_action(c, a) {
                return true;
            }
            if a == action_id("download-list-next") {
                let next = self.listed(&c.metrics()).end;
                if next < self.files.len() {
                    self.list_back.push(self.list_from);
                    self.list_from = next;
                }
                return true;
            }
            if a == action_id("download-list-prev") {
                self.list_from = self.list_back.pop().unwrap_or(0);
                return true;
            }
            let chosen = self
                .listed(&c.metrics())
                .find(|i| a == action_id(&format!("download-file-{i}")))
                .map(|i| self.files[i].clone());
            if let Some((key, size)) = chosen {
                let mut t = Transfer::new(Url::parse("https://downloads.invalid/local").unwrap());
                t.key = key;
                t.done = size as usize;
                t.phase = Phase::Complete;
                if has_extension(&t.key, "pdf") {
                    self.pdf = Some(kobo_bookview::pdf::Pdf::open(
                        c,
                        t.key.clone(),
                        t.title().into(),
                        true,
                        0,
                    ));
                }
                self.transfer = Some(t);
                self.listing = false;
                return true;
            }
            if a == kobo_sdk::ActionId::BACK
                || a == action_id("back")
                || a == action_id("download-done")
            {
                self.visible = false;
                self.listing = false;
            }
            return true;
        }
        if self.book.is_open() {
            if a == action_id(kobo_read::action::KEEP) {
                self.keep_article(c);
                return true;
            }
            if a == action_id("download-cancel") && self.book.preparing_cover() {
                self.book.close(c);
                return true;
            }
            let leaves = match self.book.act(c, a) {
                Some(kobo_read::Outcome::Close) => true,
                Some(kobo_read::Outcome::Light(level)) => {
                    c.device().set_frontlight(level);
                    false
                }
                None => a == kobo_sdk::ActionId::BACK || a == action_id("back"),
                _ => false,
            };
            if leaves && !self.leave_article(c) {
                self.book.close(c);
            }
            return true;
        }
        if self.article.is_some() {
            if a == action_id("leave-reader-mode")
                || a == kobo_sdk::ActionId::BACK
                || a == action_id("back")
            {
                self.leave_article(c);
            }
            return true;
        }
        if a == action_id("download-retry") {
            let Some(t) = &self.transfer else {
                return true;
            };
            if !matches!(t.phase, Phase::Failed(_)) || t.format.is_none() {
                return true;
            }
            let mut next = Transfer::with_format(t.url.clone(), t.format);
            self.clear_buffers();
            next.reserve();
            next.reserved();
            self.transfer = Some(next);
            self.chunk_retries = 0;
            self.total_retries = 0;
            self.retry_wait = false;
            self.fetch(c);
            return true;
        }
        if a == action_id("download-open") {
            if let Some(t) = &self.transfer {
                if t.phase == Phase::Complete && has_extension(&t.key, "pdf") {
                    self.pdf = Some(kobo_bookview::pdf::Pdf::open(
                        c,
                        t.key.clone(),
                        t.title().into(),
                        true,
                        0,
                    ));
                    return true;
                }
                if matches!(t.phase, Phase::Complete | Phase::OpenFailed(_)) && is_read(&t.key) {
                    if self.opening {
                        return true;
                    }
                    let mut local = kobo_sdk::ShelfDownload::new(t.key.clone()).at_most(MAX_BYTES);
                    local.start(c);
                    self.local = Some(local);
                    self.opening = true;
                }
            }
            return true;
        }
        if a == action_id("download-cancel")
            || a == action_id("back")
            || a == kobo_sdk::ActionId::BACK
        {
            self.local = None;
            self.opening = false;
            self.clear_buffers();
            if let Some(task) = self.task.take() {
                c.cancel(task);
            }
            if let Some(t) = &mut self.transfer {
                if matches!(
                    t.phase,
                    Phase::Complete | Phase::OpenFailed(_) | Phase::Cancelled | Phase::Failed(_)
                ) {
                    self.advance_queue(c);
                } else {
                    c.shelf().remove(t.key.clone());
                    t.phase = Phase::Removing;
                }
            }
            return true;
        }
        if a == action_id("download-done") {
            if self.transfer.as_ref().is_some_and(|t| {
                matches!(
                    t.phase,
                    Phase::Fetching | Phase::Saving | Phase::Reserving | Phase::Removing
                )
            }) || self.opening
            {
                return true;
            }
            self.advance_queue(c);
            return true;
        }
        true
    }
    fn deleted(
        &mut self,
        c: &mut kobo_sdk::Context,
        name: &str,
        result: &kobo_sdk::StoreResult,
    ) -> bool {
        if matches!(&self.delete,Some(Deletion::Pending(key)) if key==name) {
            match result {
                kobo_sdk::StoreResult::ShelfRemoved { name: removed } if removed == name => {
                    self.files.retain(|(key, _)| key != name);
                    if self.list_from >= self.files.len() {
                        self.list_from = self.list_back.pop().unwrap_or(0);
                    }
                    self.delete = None;
                    c.shelf().list();
                }
                kobo_sdk::StoreResult::Denied(_) => self.delete = Some(Deletion::Failed),
                _ => {}
            }
            return true;
        }
        false
    }
    pub fn shelf(
        &mut self,
        c: &mut kobo_sdk::Context,
        name: &str,
        result: &kobo_sdk::StoreResult,
    ) -> bool {
        let taken = self.hear_shelf(c, name, result);
        if taken {
            self.next_in_line(c);
        }
        taken
    }
    fn hear_shelf(
        &mut self,
        c: &mut kobo_sdk::Context,
        name: &str,
        result: &kobo_sdk::StoreResult,
    ) -> bool {
        if self.deleted(c, name, result) || self.article_saved(c, name, result) {
            return true;
        }
        let Some(t) = &self.transfer else {
            return false;
        };
        if name != t.key {
            return name.starts_with("download-");
        }
        if let Some(upload) = &mut self.upload {
            match upload.advance(c, result) {
                kobo_sdk::ShelfProgress::Done => {
                    if let kobo_sdk::StoreResult::ShelfWritten { size, .. } = result {
                        let t = self.transfer.as_mut().unwrap();
                        t.done = *size as usize;
                        t.phase = Phase::Complete;
                    }
                    self.upload = None;
                }
                kobo_sdk::ShelfProgress::Failed(_) => {
                    self.fail(c, "Could not save this file. Check the available space.");
                }
                _ => {}
            }
            return true;
        }
        if let Some(local) = &mut self.local {
            match local.advance(c, result) {
                kobo_sdk::ShelfProgress::Done => {
                    let bytes = self.local.take().unwrap().take();
                    self.opening = false;
                    let key = self.transfer.as_ref().unwrap().key.clone();
                    // Leave a direct Back target on a newly exported article.
                    let mut memory = kobo_read::Memory::default();
                    if self.transfer.as_ref().is_some_and(|t| t.article.is_some()) {
                        memory.full_page = false;
                    }
                    if !is_read(&key)
                        || (has_extension(&key, "epub") && !bytes.starts_with(b"PK\x03\x04"))
                        || self
                            .book
                            .open_bytes(c, &read_as(&key), &bytes, memory)
                            .is_err()
                    {
                        if let Some(t) = &mut self.transfer {
                            t.phase = Phase::OpenFailed(
                                "The file is saved, but Cobalt could not open it. Check that the book is complete and DRM-free.".into(),
                            );
                        }
                    }
                }
                kobo_sdk::ShelfProgress::Failed(_) => {
                    self.local = None;
                    self.opening = false;
                    if let Some(t) = &mut self.transfer {
                        t.phase = Phase::OpenFailed(
                            "The saved file could not be read. It has not been deleted.".into(),
                        );
                    }
                }
                _ => {}
            }
            return true;
        }
        let t = self.transfer.as_mut().expect("matched transfer");
        match result {
            kobo_sdk::StoreResult::ShelfRemoved { .. } if t.phase == Phase::Removing => t.cancel(),
            kobo_sdk::StoreResult::Denied(_) if t.phase == Phase::Removing => {
                t.fail("The download stopped. Check free space before trying again.");
            }
            kobo_sdk::StoreResult::ShelfWritten { size, .. } if t.phase == Phase::Saving => {
                if !t.saved(*size as usize) {
                    c.shelf().remove(t.key.clone());
                } else if t.phase == Phase::Complete
                    && self.open_pdf
                    && has_extension(&t.key, "pdf")
                {
                    self.pdf = Some(kobo_bookview::pdf::Pdf::open(
                        c,
                        t.key.clone(),
                        t.title().into(),
                        true,
                        0,
                    ));
                } else if t.phase == Phase::Fetching {
                    self.fetch(c);
                }
            }
            kobo_sdk::StoreResult::Denied(_)
                if matches!(t.phase, Phase::Reserving | Phase::Saving) =>
            {
                self.fail(c, "Could not save this file. Check the available space.");
            }
            _ => {}
        }
        true
    }
    // Preview the public source, never a file from the reader's shelf.
    pub fn pdf_source(&self) -> Option<&Url> {
        let t = self.transfer.as_ref()?;
        (self.visible
            && !self.listing
            && !self.previewing_pdf
            && matches!(
                t.phase,
                Phase::Reserving | Phase::Fetching | Phase::Saving | Phase::Complete
            )
            && t.format == Some(Format::Pdf))
        .then_some(&t.url)
    }

    /// The files on the page of the list being looked at: as many as the panel
    /// holds at this text size, and never fewer than one.
    fn listed(&self, metrics: &kobo_sdk::DisplayMetrics) -> std::ops::Range<usize> {
        let from = self.list_from.min(self.files.len());
        let most = (self.files.len() - from).min(kobo_sdk::MAX_ROWS);
        // Measured with the line a deletion adds, so that deleting a file
        // does not push the last one off the panel.
        let fits = |count: usize| {
            let page = self.list_screen(from..from + count).secondary(DELETING);
            kobo_web_layout::fits(&page.build(), metrics)
        };
        // The last page has no button for a next one, so what is left may fit
        // where one file fewer and the button would not.
        if most <= 1 || fits(most) {
            return from..from + most;
        }
        let (mut good, mut bad) = (1, most);
        while bad - good > 1 {
            let middle = good + (bad - good) / 2;
            if fits(middle) {
                good = middle;
            } else {
                bad = middle;
            }
        }
        from..from + good
    }

    fn list_screen(&self, shown: std::ops::Range<usize>) -> ScreenBuilder {
        let mut s = ScreenBuilder::new("browser-downloads")
            .top_bar("Downloads")
            .owns_back(true)
            .top_bar_action("download-done", "Done")
            .secondary("Open Books to find your downloads.");
        if self.files.is_empty() {
            return s.text("No downloads saved yet.");
        }
        s = s.rows_with_trailing(shown.clone().map(|i| {
            let (name, size) = &self.files[i];
            (
                format!("download-file-{i}"),
                download_label(name),
                "",
                kobo_sdk::Glyph::Reader,
                format!("{} KiB", size.div_ceil(1024)),
            )
        }));
        // Before the buttons under the list: these go on the rows just added.
        for i in shown.clone() {
            s = s.row_button(
                format!("download-file-{i}"),
                format!("delete-file-{i}"),
                "Delete",
            );
        }
        if shown.start > 0 {
            s = s.button("download-list-prev", "Previous");
        }
        if shown.end < self.files.len() {
            s = s.button("download-list-next", "Next");
        }
        s
    }

    pub fn screen(
        &self,
        metrics: &kobo_sdk::DisplayMetrics,
        preview_available: bool,
    ) -> Option<kobo_sdk::Screen> {
        if !self.visible {
            return None;
        }
        if self.listing {
            let s = self.list_screen(self.listed(metrics));
            let s = match &self.delete {
                Some(Deletion::Confirm(key)) => {
                    s.dialog("Delete download?", "keep-file", |panel| {
                        panel
                            .text(format!(
                                "Remove {} from Downloads and Books?",
                                download_label(key)
                            ))
                            .buttons([("keep-file", "Cancel"), ("delete-file", "Delete")])
                    })
                }
                Some(Deletion::Pending(_)) => s.secondary(DELETING),
                Some(Deletion::Failed) => s.dialog("Could not delete file", "keep-file", |panel| {
                    panel.button("keep-file", "Dismiss")
                }),
                None => s,
            };
            return Some(s.build());
        }
        if let Some(pdf) = &self.pdf {
            return Some(pdf.screen());
        }
        if let Some(article) = self.article.as_ref().filter(|a| !a.is_open()) {
            return Some(article.screen().build());
        }
        if self.opening || self.book.preparing_cover() {
            return Some(
                ScreenBuilder::new("browser-download-open")
                    .top_bar("Cobalt reader")
                    .owns_back(true)
                    .heading("Opening saved file")
                    .secondary("Preparing the first page.")
                    .button("download-cancel", "Cancel")
                    .build(),
            );
        }
        let name = if self.article.is_some() {
            "Reader mode"
        } else {
            "Cobalt reader"
        };
        if let Some(mut screen) = self.book.screen(name) {
            screen.owns_back = true;
            return Some(screen);
        }
        self.transfer.as_ref().map(|t| {
            let mut screen = t.screen();
            if preview_available {
                if self.preview_failed {
                    screen = screen.secondary("Preview unavailable. Check Wi-Fi and Sidekick.");
                }
                screen = screen.button("preview-pdf", "Preview PDF with computer");
            }
            if self.overflow {
                screen = screen.secondary("Queue full. Reopen any files that did not fit.");
            } else if !self.waiting.is_empty() {
                screen = screen.secondary(format!("Waiting for review: {}", self.waiting.len()));
            }
            screen.build()
        })
    }
}

#[test]
fn a_file_in_place_of_a_page_keeps_the_original_url_and_deletion_waits_for_confirmation() {
    use kobo_sdk::{action_id, Context, StoreResult};
    let mut c = Context::default();
    let mut d = Downloads::default();
    let url = Url::parse("https://example.org/export?id=7").unwrap();
    assert!(!d.keep_instead_of_page(&mut c, &url, b"PK\x03\x04"));
    assert!(d.keep_instead_of_page(&mut c, &url, b"%PDF-1.7"));
    let t = d.transfer.as_ref().unwrap();
    assert_eq!(t.url, url);
    assert!(has_extension(&t.key, "pdf"));
    assert_eq!(t.phase, Phase::Fetching);
    let mut d = Downloads::default();
    d.list(&mut c);
    let key = "download-test.pdf".to_owned();
    d.hear_list(
        &mut c,
        &StoreResult::Shelf(vec![(key.clone(), 256), ("page-private".into(), 1)]),
    );
    d.action(&mut c, action_id("delete-file-0"));
    d.action(&mut c, action_id("keep-file"));
    d.action(&mut c, action_id("delete-file"));
    assert!(d.delete.is_none());
    d.action(&mut c, action_id("delete-file-0"));
    d.action(&mut c, action_id("delete-file"));
    assert_eq!(d.files.len(), 1);
    d.shelf(
        &mut c,
        &key,
        &StoreResult::ShelfRemoved { name: key.clone() },
    );
    assert!(d.files.is_empty());
}

// Send to Kobo accepts a supplied page and a Fetch implementation. Only
// offer images already in the current page cache. Local export must never
// replay a POST or fetch another page.
struct LoadedPictures<'a>(&'a super::Loaded);

impl kobo_article::Fetch for LoadedPictures<'_> {
    fn fetch(&self, request: &kobo_article::Request<'_>) -> Result<kobo_article::Answer, String> {
        if request.kind == kobo_article::Kind::Picture {
            for (src, body) in &self.0.linked_images {
                if body.len() <= request.max_bytes
                    && self
                        .0
                        .url
                        .join(src)
                        .is_ok_and(|u| u.without_fragment().to_string() == request.address)
                    && crate::decoder::size(body)
                        .is_some_and(|(w, h)| u64::from(w) * u64::from(h) <= 1_048_576)
                {
                    return Ok(kobo_article::Answer {
                        body: body.clone(),
                        address: request.address.to_owned(),
                    });
                }
            }
        }
        Err("This resource is not on the reader.".into())
    }
}

/// Said when the page's own source is not there to make a book from.
const UNAVAILABLE: &str =
    "The complete page is unavailable. Use Send to Kobo on your computer for this article.";

/// An article made into a book, here or on the paired computer.
pub(crate) struct Book {
    pub(crate) title: String,
    pub(crate) epub: Vec<u8>,
}

/// The name an article has on the shelf. The same page always has the same, so
/// that saving it again replaces it.
fn shelf_name(address: &Url, title: &str) -> String {
    let id = kobo_article::identifier(&address.without_fragment().to_string(), None);
    let stem: String = title
        .split_whitespace()
        .flat_map(|word| {
            word.chars()
                .filter(char::is_ascii_alphanumeric)
                .map(|c| c.to_ascii_lowercase())
                .chain(std::iter::once('-'))
        })
        .take(23)
        .collect();
    let stem = stem.trim_matches('-');
    let label = if stem.is_empty() { "article" } else { stem };
    format!("download-{label}-{}.epub", &id[id.len() - 16..])
}

/// Use the same document for Reader mode and local export. The layout
/// snapshot can be partial and carries tap targets in place of real links.
fn article_html(
    page: &super::Loaded,
    scripted: Option<&mut super::scripted::Scripted>,
) -> Result<String, String> {
    if let Some(live) = scripted {
        return live.article_html().ok_or_else(|| {
            "The page is still loading. Wait for it to finish, then try again.".to_owned()
        });
    }
    let bytes = page
        .page_source
        .as_deref()
        .or(page.article_source.as_deref())
        .ok_or(UNAVAILABLE)?;
    kobo_article::page_text(bytes).map_err(|e| e.to_string())
}

fn article(
    page: &super::Loaded,
    scripted: Option<&mut super::scripted::Scripted>,
    colour: bool,
) -> Result<Book, String> {
    let html = article_html(page, scripted)?;
    let options = kobo_article::Options {
        colour,
        pictures: !page.linked_images.is_empty(),
        max_pictures: 8,
        max_picture_bytes: IMAGE_LIMIT,
        max_book_bytes: BOOK_LIMIT,
        ..kobo_article::Options::default()
    };
    kobo_article::clip(
        &html,
        &page.url.without_fragment().to_string(),
        &LoadedPictures(page),
        &options,
    )
    .map(|clipping| Book {
        title: clipping.title,
        epub: clipping.epub,
    })
    .map_err(|e| e.to_string())
}
