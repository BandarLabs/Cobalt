//! One shelf-backed transfer at a time. Runtime owns paths and atomic publication.
use crate::reader_mode::{Places, ReaderMode, Step};
use kobo_paint::careful::or_none;
use kobo_sdk::ScreenBuilder;
use kobo_web_document::Url;
use std::sync::atomic::{AtomicU64, Ordering};
static SERIAL: AtomicU64 = AtomicU64::new(0);

pub const MAX_BYTES: usize = 32 * 1024 * 1024;
pub const CHUNK: usize = 256 * 1024;
const LIST_ROWS: usize = 2;
const MAX_WAITING: usize = 8;
pub(crate) const BOOK_LIMIT: usize = 4 * 1024 * 1024;
const IMAGE_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Format {
    Pdf,
    Epub,
    Text,
    Png,
    Jpeg,
}

impl Format {
    fn of(url: &Url) -> Option<Self> {
        let file = url.path().split(['?', '#']).next()?.rsplit('/').next()?;
        let (stem, extension) = file.rsplit_once('.')?;
        if stem.trim_matches('.').is_empty() {
            return None;
        }
        match extension.to_ascii_lowercase().as_str() {
            "epub" => Some(Self::Epub),
            "txt" => Some(Self::Text),
            "pdf" => Some(Self::Pdf),
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            _ => None,
        }
    }

    fn limit(self) -> usize {
        match self {
            Self::Pdf => MAX_BYTES,
            Self::Png | Self::Jpeg => IMAGE_LIMIT,
            Self::Epub | Self::Text => BOOK_LIMIT,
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
            Self::Pdf => return None, // PDFs stream to the shelf.
        }
        Some(bytes)
    }
}

fn has_extension(name: &str, extension: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case(extension))
}

pub fn supported(url: &Url) -> bool {
    Format::of(url).is_some()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Phase {
    Confirm,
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
        None => ext,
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
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return name.to_owned();
    };
    let title = stem
        .rsplit_once('-')
        .filter(|(_, id)| id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .map_or(stem, |(title, _)| title);
    format!("{title}.{ext}")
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
            phase: Phase::Confirm,
            buffered: 0,
            last: false,
        }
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
            .text(
                if self.phase == Phase::Confirm
                    && matches!(self.format, Some(Format::Png | Format::Jpeg))
                {
                    format!(
                        "{}.{}",
                        self.title(),
                        if self.format == Some(Format::Png) {
                            "png"
                        } else {
                            "jpg"
                        }
                    )
                } else {
                    download_label(&self.key)
                },
            );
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
            Phase::Confirm if self.format == Some(Format::Pdf) => {
                s = s
                    .heading("PDF")
                    .secondary("Opening also saves a copy in Books. Up to 32 MiB.")
                    .action_bar([
                        ("download-read", "Open PDF"),
                        ("download-start", "Save only"),
                        ("download-cancel", "Cancel"),
                    ]);
            }
            Phase::Confirm => {
                let detail = match self.format {
                    Some(Format::Pdf) => "PDF up to 32 MiB. Books stores the original file.",
                    Some(Format::Png | Format::Jpeg) => {
                        "Images up to 2 MiB are saved as a one-page EPUB for Books."
                    }
                    Some(Format::Epub) => "EPUB book up to 4 MiB. Open it in Books.",
                    Some(Format::Text) => "UTF-8 text up to 4 MiB. Open it in Books.",
                    None => "Unsupported file type.",
                };
                s = s
                    .heading("Save to Books?")
                    .text(detail)
                    .button("download-start", "Save")
                    .button("download-cancel", "Cancel");
            }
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

    #[test]
    fn only_open_pdf_starts_the_viewer_and_only_after_the_final_write() {
        use kobo_sdk::{action_id, Context, StoreResult, TaskOutcome};
        for (choice, open) in [("download-read", true), ("download-start", false)] {
            let mut downloads = Downloads::default();
            let mut c = Context::default();
            downloads.offer(Url::parse("https://example.org/guide.pdf").unwrap());
            assert!(downloads.action(&mut c, action_id(choice)));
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
        downloads.offer(Url::parse("https://example.org/Guide.pdf").unwrap());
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
    waiting: std::collections::VecDeque<Url>,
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
    list_page: usize,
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

    pub fn offer_binary(&mut self, url: &Url, bytes: &[u8]) -> bool {
        if self.visible || self.busy() {
            return false;
        }
        let kind = if bytes.starts_with(b"%PDF-") {
            Format::Pdf
        } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Format::Png
        } else if bytes.starts_with(b"\xff\xd8\xff") {
            Format::Jpeg
        } else if bytes.starts_with(b"PK\x03\x04")
            && bytes.get(30..58) == Some(b"mimetypeapplication/epub+zip")
        {
            Format::Epub
        } else {
            return false;
        };
        // This is an offer only. Approval re-fetches the original URL and
        // applies the same size and content validation as a named download.
        self.preview_failed = false;
        self.open_pdf = false;
        self.transfer = Some(Transfer::with_format(url.clone(), Some(kind)));
        self.visible = true;
        self.listing = false;
        true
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
        if let Some((_, (key, _))) = self
            .files
            .iter()
            .enumerate()
            .skip(self.list_page * LIST_ROWS)
            .take(LIST_ROWS)
            .find(|(i, _)| a == action_id(&format!("delete-file-{i}")))
        {
            self.delete = Some(Deletion::Confirm(key.clone()));
            return true;
        }
        false
    }

    // Keep only URLs in memory. No bytes are fetched until the reader approves
    // each file, and the next file cannot interrupt an outstanding shelf write.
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
            self.waiting.push_back(url.clone());
        } else {
            self.overflow = true;
        }
        true
    }
    fn advance_queue(&mut self) {
        if let Some(url) = self.waiting.pop_front() {
            self.offer(url);
        } else {
            self.visible = false;
            self.overflow = false;
        }
    }
    pub fn list(&mut self, c: &mut kobo_sdk::Context) {
        if self.busy() || !self.waiting.is_empty() {
            return;
        }
        self.visible = true;
        self.listing = true;
        self.list_page = 0;
        c.shelf().list();
    }
    pub fn hear_list(&mut self, result: &kobo_sdk::StoreResult) {
        if let kobo_sdk::StoreResult::Shelf(files) = result {
            self.files = files
                .iter()
                .filter(|(name, _)| {
                    name.starts_with("download-")
                        && [".epub", ".txt", ".pdf"]
                            .iter()
                            .any(|ext| name.ends_with(ext))
                })
                .cloned()
                .collect();
        }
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
    pub fn offer(&mut self, url: Url) {
        if !supported(&url) || self.busy() {
            return;
        }
        self.preview_failed = false;
        self.open_pdf = false;
        self.transfer = Some(Transfer::new(url));
        self.visible = true;
        self.listing = false;
    }
    fn fetch(&mut self, c: &mut kobo_sdk::Context) {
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
            self.fail(c, "The download could not start. Try again.");
        }
    }
    fn clear_buffers(&mut self) {
        self.incoming = Vec::new();
        self.upload = None;
        self.pdf_tail.clear();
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
        match outcome {
            kobo_sdk::TaskOutcome::Completed(bytes) => {
                let Some(t) = &mut self.transfer else {
                    return true;
                };
                self.chunk_retries = 0;
                let Some(kind) = t.format else {
                    self.fail(c, "Unsupported file type.");
                    return true;
                };
                if bytes.len() > CHUNK || t.done + self.incoming.len() + bytes.len() > kind.limit()
                {
                    self.fail(c, "This file is too large.");
                    return true;
                }
                if kind != Format::Pdf {
                    self.incoming.extend_from_slice(bytes);
                    if bytes.len() == CHUNK {
                        self.fetch(c);
                    } else if let Some(data) =
                        kind.prepare(t.title(), std::mem::take(&mut self.incoming))
                    {
                        t.phase = Phase::Saving;
                        let mut upload = kobo_sdk::ShelfUpload::new(t.key.clone(), data);
                        upload.start(c);
                        self.upload = Some(upload);
                    } else {
                        self.fail(c, "This file does not match its format.");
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
                    self.fail(
                        c,
                        "The download failed. Check the connection and try again.",
                    );
                }
            }
            kobo_sdk::TaskOutcome::Failed(_) => self.fail(
                c,
                "The download failed. Check the connection and try again.",
            ),
            kobo_sdk::TaskOutcome::Cancelled => {
                self.fail(c, "The download stopped before it was saved.");
            }
        }
        true
    }
    #[expect(
        clippy::too_many_lines,
        reason = "keep the download action dispatch in one place"
    )]
    pub fn action(&mut self, c: &mut kobo_sdk::Context, a: kobo_sdk::ActionId) -> bool {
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
                self.list_page = self
                    .list_page
                    .saturating_add(1)
                    .min(self.files.len().saturating_sub(1) / LIST_ROWS);
                return true;
            }
            if a == action_id("download-list-prev") {
                self.list_page = self.list_page.saturating_sub(1);
                return true;
            }
            let chosen = self
                .files
                .iter()
                .enumerate()
                .skip(self.list_page * LIST_ROWS)
                .take(LIST_ROWS)
                .find(|(i, _)| a == action_id(&format!("download-file-{i}")))
                .map(|(_, f)| f.clone());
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
        let read = a == action_id("download-read");
        if read || a == action_id("download-start") || a == action_id("download-retry") {
            let Some(t) = &self.transfer else {
                return true;
            };
            let allowed = match t.phase {
                Phase::Confirm => {
                    a == action_id("download-start") || (read && t.format == Some(Format::Pdf))
                }
                Phase::Failed(_) => a == action_id("download-retry"),
                _ => false,
            };
            if !allowed || t.format.is_none() {
                return true;
            }
            self.open_pdf = read;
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
                if matches!(t.phase, Phase::Complete | Phase::OpenFailed(_))
                    && (has_extension(&t.key, "epub") || has_extension(&t.key, "txt"))
                {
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
                    Phase::Complete
                        | Phase::OpenFailed(_)
                        | Phase::Confirm
                        | Phase::Cancelled
                        | Phase::Failed(_)
                ) {
                    self.advance_queue();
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
                    Phase::Confirm
                        | Phase::Fetching
                        | Phase::Saving
                        | Phase::Reserving
                        | Phase::Removing
                )
            }) || self.opening
            {
                return true;
            }
            self.advance_queue();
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
                    self.list_page = self
                        .list_page
                        .min(self.files.len().saturating_sub(1) / LIST_ROWS);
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
                    self.fail(c, "Could not save this book. Check the available space.");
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
                    if ![".epub", ".txt"].iter().any(|ext| key.ends_with(ext))
                        || (has_extension(&key, "epub") && !bytes.starts_with(b"PK\x03\x04"))
                        || self.book.open_bytes(c, &key, &bytes, memory).is_err()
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
            && matches!(t.phase, Phase::Confirm | Phase::Complete)
            && t.format == Some(Format::Pdf))
        .then_some(&t.url)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one arm for each state of a download"
    )]
    pub fn screen(&self, preview_available: bool) -> Option<kobo_sdk::Screen> {
        if !self.visible {
            return None;
        }
        if self.listing {
            let mut s = ScreenBuilder::new("browser-downloads")
                .top_bar("Downloads")
                .owns_back(true)
                .top_bar_action("download-done", "Done")
                .secondary("Open Books to find your downloads.");
            if self.files.is_empty() {
                s = s.text("No downloads saved yet.");
            }
            if !self.files.is_empty() {
                s = s.rows_with_trailing(
                    self.files
                        .iter()
                        .enumerate()
                        .skip(self.list_page * LIST_ROWS)
                        .take(LIST_ROWS)
                        .map(|(i, (name, size))| {
                            (
                                format!("download-file-{i}"),
                                download_label(name),
                                "",
                                kobo_sdk::Glyph::Reader,
                                format!("{} KiB", size.div_ceil(1024)),
                            )
                        }),
                );
            }
            if self.list_page > 0 {
                s = s.button("download-list-prev", "Previous");
            }
            if (self.list_page + 1) * LIST_ROWS < self.files.len() {
                s = s.button("download-list-next", "Next");
            }
            for i in (self.list_page * LIST_ROWS..self.files.len()).take(LIST_ROWS) {
                s = s.row_button(
                    format!("download-file-{i}"),
                    format!("delete-file-{i}"),
                    "Delete",
                );
            }
            s = match &self.delete {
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
                Some(Deletion::Pending(_)) => s.secondary("Deleting…"),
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
fn binary_offers_keep_the_original_url_and_deletion_waits_for_confirmation() {
    use kobo_sdk::{action_id, Context, StoreResult};
    let mut c = Context::default();
    let mut d = Downloads::default();
    let url = Url::parse("https://example.org/export?id=7").unwrap();
    assert!(!d.offer_binary(&url, b"PK\x03\x04"));
    assert!(d.offer_binary(&url, b"%PDF-1.7"));
    let t = d.transfer.as_ref().unwrap();
    assert_eq!(t.url, url);
    assert!(has_extension(&t.key, "pdf"));
    assert_eq!(t.phase, Phase::Confirm);
    let mut d = Downloads::default();
    d.list(&mut c);
    let key = "download-test.pdf".to_owned();
    d.hear_list(&StoreResult::Shelf(vec![
        (key.clone(), 256),
        ("page-private".into(), 1),
    ]));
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
