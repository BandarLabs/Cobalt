//! One shelf-backed transfer at a time. Runtime owns paths and atomic publication.
use kobo_sdk::ScreenBuilder;
use kobo_web_document::Url;
use std::sync::atomic::{AtomicU64, Ordering};
static SERIAL: AtomicU64 = AtomicU64::new(0);

pub const MAX_BYTES: usize = 32 * 1024 * 1024;
pub const CHUNK: usize = 256 * 1024;
const LIST_ROWS: usize = 2;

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
    format!(
        "download-{base}-{hash:016x}{}{}",
        if ext.is_empty() { "" } else { "." },
        ext
    )
}
impl Transfer {
    pub fn new(url: Url) -> Self {
        // Separate attempts never overwrite or remove an earlier completed download.
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |v| v.as_nanos());
        let key = filename_seed(
            &url,
            stamp as u64 ^ SERIAL.fetch_add(1, Ordering::Relaxed).rotate_left(32),
        );
        Self {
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
    pub fn screen(&self) -> ScreenBuilder {
        let mut s = ScreenBuilder::new("browser-download")
            .top_bar("Download")
            .owns_back(true)
            .text(&self.key);
        if self.url.host() != "downloads.invalid" {
            s = s.secondary(self.url.to_string());
        }
        match &self.phase {
            Phase::Confirm=>s=s.heading("Save this file?").text("Files are saved in the designated Cobalt Downloads directory. Nothing opens automatically.")
                .secondary("Maximum 32 MiB. Only download files you trust.").button("download-start","Download").button("download-cancel","Cancel"),
            Phase::Reserving=>s=s.heading("Checking storage").secondary("Checking available space before the download starts.").button("download-cancel","Cancel"),
            Phase::Fetching|Phase::Saving=>s=s.heading("Downloading").text(format!("{} KiB saved. Total size not yet known.",self.done/1024)).button("download-cancel","Cancel download"),
            Phase::Complete=>s=s.heading("Download saved").text(format!("{} bytes saved.",self.done)).button("download-open","Open in Cobalt reader").button("download-done","Done"),
            Phase::OpenFailed(reason)=>s=s.heading("File saved, reader could not open it").text(reason).button("download-open","Try opening again").button("download-done","Back to page"),
            Phase::Failed(reason)=>s=s.heading("Download not saved").text(reason).button("download-retry","Try again").button("download-done","Back to page"),
            Phase::Removing=>s=s.heading("Cancelling download").secondary("Removing the incomplete file."),
            Phase::Cancelled=>s=s.heading("Download cancelled").text("The incomplete file was removed.").button("download-done","Back to page"),
        }
        s
    }
}
#[cfg(test)]
mod tests {
    use super::*;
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
        assert!(transfer().key.ends_with(".epub"));
        assert_ne!(transfer().key, transfer().key);
        assert!(transfer().key.len() <= 64);
        let long = Url::parse(&format!("https://example.org/{}.epub", "a".repeat(100))).unwrap();
        assert!(filename(&long).ends_with(".epub"));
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
pub struct Downloads {
    pub transfer: Option<Transfer>,
    task: Option<kobo_sdk::TaskId>,
    local: Option<kobo_sdk::ShelfDownload>,
    pub book: kobo_bookview::BookView,
    pub visible: bool,
    pub listing: bool,
    pub files: Vec<(String, u32)>,
    list_page: usize,
    opening: bool,
    retry_wait: bool,
    chunk_retries: u8,
    total_retries: u8,
}
impl Downloads {
    pub fn list(&mut self, c: &mut kobo_sdk::Context) {
        self.visible = true;
        self.listing = true;
        self.list_page = 0;
        c.shelf().list();
    }
    pub fn hear_list(&mut self, result: &kobo_sdk::StoreResult) {
        if let kobo_sdk::StoreResult::Shelf(files) = result {
            self.files = files
                .iter()
                .filter(|(name, _)| name.starts_with("download-"))
                .cloned()
                .collect();
        }
    }
    pub fn offer(&mut self, url: Url) {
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
            offset: t.done as u32,
            max_bytes: CHUNK as u32,
            credential: None,
            headers: Vec::new(),
        });
        if self.task.is_none() {
            self.fail(c, "The download could not start. Try again.");
        }
    }
    fn fail(&mut self, c: &mut kobo_sdk::Context, reason: &str) {
        if let Some(t) = &mut self.transfer {
            c.shelf().remove(t.key.clone());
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
                if t.received(bytes.len()) {
                    c.shelf()
                        .write(t.key.clone(), t.done as u32, bytes.clone(), t.is_last());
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
                self.fail(c, "The download stopped before it was saved.")
            }
        }
        true
    }
    pub fn action(&mut self, c: &mut kobo_sdk::Context, a: kobo_sdk::ActionId) -> bool {
        use kobo_sdk::action_id;
        if !self.visible {
            return false;
        }
        if self.listing {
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
            match self.book.act(c, a) {
                Some(kobo_read::Outcome::Close) => self.book.close(c),
                Some(kobo_read::Outcome::Light(level)) => c.device().set_frontlight(level),
                None if a == kobo_sdk::ActionId::BACK || a == action_id("back") => {
                    self.book.close(c)
                }
                _ => {}
            }
            return true;
        }
        if a == action_id("download-start") || a == action_id("download-retry") {
            if !self.transfer.as_ref().is_some_and(|t| matches!((&t.phase,a), (Phase::Confirm,id) if id==action_id("download-start")) || matches!((&t.phase,a),(Phase::Failed(_),id) if id==action_id("download-retry"))){return true;}
            if let Some(t) = &self.transfer {
                let url = t.url.clone();
                self.transfer = Some(Transfer::new(url));
            }
            if let Some(t) = &mut self.transfer {
                // This base's shelf has no reserve request, so there is no
                // reservation to wait for: the transfer starts at once and the
                // write reports whether the shelf took it. A full disk is
                // refused at the write, where it used to be refused here.
                t.reserve();
                t.reserved();
                self.chunk_retries = 0;
                self.total_retries = 0;
                self.retry_wait = false;
            }
            self.fetch(c);
            return true;
        }
        if a == action_id("download-open") {
            if let Some(t) = &self.transfer {
                if matches!(t.phase, Phase::Complete | Phase::OpenFailed(_)) {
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
            if let Some(task) = self.task.take() {
                c.cancel(task);
            }
            if let Some(t) = &mut self.transfer {
                if !matches!(
                    t.phase,
                    Phase::Complete
                        | Phase::OpenFailed(_)
                        | Phase::Confirm
                        | Phase::Cancelled
                        | Phase::Failed(_)
                ) {
                    c.shelf().remove(t.key.clone());
                    t.phase = Phase::Removing;
                } else {
                    self.visible = false;
                }
            }
            self.local = None;
            self.opening = false;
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
            self.visible = false;
            return true;
        }
        true
    }
    pub fn shelf(
        &mut self,
        c: &mut kobo_sdk::Context,
        name: &str,
        result: &kobo_sdk::StoreResult,
    ) -> bool {
        let Some(t) = &self.transfer else {
            return false;
        };
        if name != t.key {
            return name.starts_with("download-");
        }
        if let Some(local) = &mut self.local {
            match local.advance(c, result) {
                kobo_sdk::ShelfProgress::Done => {
                    let bytes = self.local.take().unwrap().take();
                    self.opening = false;
                    let key = self.transfer.as_ref().unwrap().key.clone();
                    if ![".epub", ".txt", ".md", ".markdown", ".html", ".htm"]
                        .iter()
                        .any(|ext| key.ends_with(ext))
                        || (key.ends_with(".epub") && !bytes.starts_with(b"PK\x03\x04"))
                        || self
                            .book
                            .open_bytes(c, &key, &bytes, kobo_read::Memory::default())
                            .is_err()
                    {
                        if let Some(t) = &mut self.transfer {
                            t.phase=Phase::OpenFailed("The file is saved, but Cobalt reader could not open it. DRM-protected EPUB and PDF are not supported.".into());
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
        match result{
   kobo_sdk::StoreResult::ShelfRemoved{..} if t.phase==Phase::Removing=>{self.transfer.as_mut().unwrap().cancel();}
   kobo_sdk::StoreResult::Denied(_) if t.phase==Phase::Removing=>{self.transfer.as_mut().unwrap().fail("Download stopped, but cleanup failed. The incomplete file is not readable. Check storage before retrying.");}
   kobo_sdk::StoreResult::ShelfWritten{size,..} if t.phase==Phase::Saving=>{let t=self.transfer.as_mut().unwrap();if !t.saved(*size as usize){c.shelf().remove(t.key.clone());}else if t.phase==Phase::Fetching{self.fetch(c);}}
   kobo_sdk::StoreResult::Denied(_) if matches!(t.phase,Phase::Reserving|Phase::Saving)=>self.fail(c,"Storage refused the download. Free some space and try again. Incomplete-file cleanup was requested."),
   _=>{}
  }
        true
    }
    pub fn screen(&self) -> Option<kobo_sdk::Screen> {
        if !self.visible {
            return None;
        }
        if self.listing {
            let mut s = ScreenBuilder::new("browser-downloads")
                .top_bar("Downloads")
                .owns_back(true)
                .top_bar_action("download-done", "Done")
                .secondary("Saved in the designated Cobalt Downloads directory.");
            if self.files.is_empty() {
                s = s.text("No downloads saved yet.");
            }
            for (i, (name, size)) in self
                .files
                .iter()
                .enumerate()
                .skip(self.list_page * LIST_ROWS)
                .take(LIST_ROWS)
            {
                s = s.button(
                    format!("download-file-{i}"),
                    format!(
                        "{} ({} KiB)",
                        name.chars().take(30).collect::<String>(),
                        size / 1024
                    ),
                );
            }
            if self.list_page > 0 {
                s = s.button("download-list-prev", "Previous");
            }
            if (self.list_page + 1) * LIST_ROWS < self.files.len() {
                s = s.button("download-list-next", "Next");
            }
            return Some(s.build());
        }
        if let Some(mut screen) = self.book.screen("Cobalt reader") {
            screen.owns_back = true;
            return Some(screen);
        }
        if self.opening {
            return Some(
                ScreenBuilder::new("browser-download-open")
                    .top_bar("Cobalt reader")
                    .owns_back(true)
                    .heading("Opening saved file")
                    .secondary("Reading the file from Downloads.")
                    .button("download-cancel", "Cancel")
                    .build(),
            );
        }
        self.transfer.as_ref().map(|t| t.screen().build())
    }
}
