//! Bounded transfer state and verified local checkpoints.
use super::paged;
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Error, Schema};

pub const CHUNK: usize = 256 * 1024;
/// How much of a volume that comes in pages may be lost to a flat battery.
const SAVE_EVERY: usize = 4 * 1024 * 1024;
pub const MAX_COMIC: usize = kobo_comic::MAX_ARCHIVE_BYTES;
const _: () = assert!(MAX_COMIC <= kobo_sdk::MAX_SHELF_DOWNLOAD);
pub const BLOBS: [&str; 2] = ["partial-a.cbz", "partial-b.cbz"];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Checkpoint {
    pub pending: super::Pending,
    pub slot: usize,
    pub bytes: usize,
    pub digest: String,
    pub complete: bool,
}
impl Checkpoint {
    pub fn new(pending: super::Pending, slot: usize, bytes: &[u8], complete: bool) -> Self {
        Self {
            pending,
            slot,
            bytes: bytes.len(),
            digest: kobo_net::sha256::hex_digest(bytes),
            complete,
        }
    }
    fn validate(&self) -> Result<(), Error> {
        if self.slot > 1
            || self.bytes > MAX_COMIC
            || (self.complete && self.bytes == 0)
            || (!self.complete && self.pending.pages.is_none() && self.bytes % CHUNK != 0)
            || self.digest.len() != 64
            || !self
                .digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !kobo_sdk::is_valid_key(&self.pending.key)
            || self.pending.title.trim().is_empty()
            || self.pending.title.len() > 256
            || self.pending.title.chars().any(char::is_control)
            || self.pending.url.len() > 2048
            || kobo_net::parse_server(&self.pending.url).is_err()
            || self.pending.pages.as_ref().is_some_and(|pages| {
                pages.template().len() > 2048 || kobo_net::parse_server(&pages.page(0)).is_err()
            })
        {
            return Err(Error::Corrupt);
        }
        Ok(())
    }
    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        self.validate()?;
        let mut record = ObjectBuilder::new()
            .set("key", self.pending.key.as_str())
            .set("title", self.pending.title.as_str())
            .set("url", self.pending.url.as_str())
            .set("slot", self.slot.to_string())
            .set("bytes", self.bytes.to_string())
            .set("digest", self.digest.as_str())
            .set("complete", self.complete);
        if let Some(pages) = &self.pending.pages {
            record = record
                .set("page", pages.template())
                .set("pages", pages.count.to_string());
        }
        Schema::new("panels.download", 1, 4096)?.encode(&record.build())
    }
    pub fn restore(bytes: &[u8]) -> Result<Self, Error> {
        let record = Schema::new("panels.download", 1, 4096)?
            .restore(Some(bytes), |_, _| Err(Error::MigrationUnavailable))?
            .ok_or(Error::Corrupt)?;
        let text = |name| {
            record
                .payload
                .get(name)
                .and_then(Value::as_str)
                .ok_or(Error::Corrupt)
        };
        let value = Self {
            pending: super::Pending {
                key: text("key")?.into(),
                title: text("title")?.into(),
                url: text("url")?.into(),
                pages: match (text("page"), text("pages")) {
                    (Ok(template), Ok(count)) => Some(
                        count
                            .parse()
                            .ok()
                            .and_then(|count| kobo_opds::PageStream::restored(template, count))
                            .ok_or(Error::Corrupt)?,
                    ),
                    _ => None,
                },
            },
            slot: text("slot")?.parse().map_err(|_| Error::Corrupt)?,
            bytes: text("bytes")?.parse().map_err(|_| Error::Corrupt)?,
            digest: text("digest")?.into(),
            complete: record
                .payload
                .get("complete")
                .and_then(Value::as_bool)
                .ok_or(Error::Corrupt)?,
        };
        value.validate()?;
        Ok(value)
    }
    pub fn matches(&self, bytes: &[u8]) -> bool {
        self.bytes == bytes.len() && self.digest == kobo_net::sha256::hex_digest(bytes)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Download {
    pub url: String,
    pub received: Vec<u8>,
    pub failed: bool,
    pub complete: bool,
    /// Where the pages are, for a volume that comes one page at a time.
    pages: Option<kobo_opds::PageStream>,
    checked: usize,
    /// How much of it was written down last.
    saved: usize,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    Checked,
    /// A page more, and not yet enough of them to write down.
    Held,
    Added,
    Complete,
}
impl Download {
    pub fn new(pending: &super::Pending, received: Vec<u8>) -> Self {
        Self {
            url: pending.url.clone(),
            pages: pending.pages.clone(),
            // Pages are whole or not there, and what was saved was compared
            // with its digest, so they are not asked for a second time.
            checked: if pending.pages.is_some() {
                received.len()
            } else {
                0
            },
            saved: received.len(),
            received,
            failed: false,
            complete: false,
        }
    }
    pub fn recheck(&mut self) {
        if self.pages.is_none() {
            self.checked = 0;
        }
    }
    /// The address of what to ask for next, where in it to begin, and the
    /// most it may be.
    pub fn next(&self) -> (String, u32, usize) {
        match (&self.pages, paged::pages_in(&self.received)) {
            (Some(pages), held) => (pages.page(held.unwrap_or(0)), 0, paged::PAGE_BYTES),
            (None, _) => (self.url.clone(), self.offset(), CHUNK),
        }
    }
    /// The page on its way, counted from one, and how many there are.
    pub fn page(&self) -> Option<(u32, u32)> {
        let pages = self.pages.as_ref()?;
        let held = paged::pages_in(&self.received).unwrap_or(pages.count);
        Some(((held + 1).min(pages.count), pages.count))
    }
    fn accept_page(&mut self, page: &[u8]) -> Result<Step, &'static str> {
        let Some(pages) = self.pages.as_ref() else {
            return Err("This download could not be continued. Remove it and try again.");
        };
        self.complete = paged::add(&mut self.received, page, pages, MAX_COMIC)?;
        self.checked = self.received.len();
        if self.complete {
            return Ok(Step::Complete);
        }
        // All of it is written each time, so writing it for every page of a
        // long volume would wear the reader's storage for nothing.
        if self.received.len() - self.saved < SAVE_EVERY {
            return Ok(Step::Held);
        }
        self.saved = self.received.len();
        Ok(Step::Added)
    }
    pub fn checking(&self) -> bool {
        self.checked < self.received.len()
    }
    pub fn offset(&self) -> u32 {
        u32::try_from(self.checked).unwrap_or(u32::MAX)
    }
    pub fn append(&mut self, chunk: &[u8]) -> Result<Step, &'static str> {
        let result = self.accept(chunk);
        self.failed = result.is_err();
        result
    }
    fn accept(&mut self, chunk: &[u8]) -> Result<Step, &'static str> {
        if self.pages.is_some() {
            return self.accept_page(chunk);
        }
        if chunk.len() > CHUNK {
            return Err("The server returned an unexpected download. Remove it and try again.");
        }
        if self.checking() {
            let end = (self.checked + CHUNK).min(self.received.len());
            if chunk != &self.received[self.checked..end] {
                return Err(
                    "The comic on your server has changed. Remove this download and start again.",
                );
            }
            self.checked = end;
            return Ok(Step::Checked);
        }
        if self.received.len().saturating_add(chunk.len()) > MAX_COMIC {
            return Err("This comic is too large to keep on this reader.");
        }
        self.received.extend_from_slice(chunk);
        self.checked = self.received.len();
        self.complete = chunk.len() < CHUNK;
        Ok(if self.complete {
            Step::Complete
        } else {
            Step::Added
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pending() -> super::super::Pending {
        super::super::Pending {
            key: "comic.cbz".into(),
            title: "Garden".into(),
            url: "https://example.com/garden.cbz".into(),
            pages: None,
        }
    }
    #[test]
    fn a_volume_in_pages_asks_for_each_once_and_goes_on_where_it_stopped() {
        let template = "http://nas.local:25600/opds/v1.2/books/7/pages/{pageNumber}";
        let pending = super::super::Pending {
            pages: kobo_opds::PageStream::restored(template, 3),
            ..pending()
        };
        let page = |shade| kobo_image::encode_png_grey(8, 8, &[shade; 64]).unwrap();
        let mut transfer = Download::new(&pending, vec![]);
        assert!(transfer.next().0.ends_with("/books/7/pages/0"));
        assert_eq!(transfer.append(&page(10)), Ok(Step::Held));
        assert_eq!(transfer.append(&page(20)), Ok(Step::Held));
        assert_eq!(transfer.page(), Some((3, 3)));

        let checkpoint = Checkpoint::new(pending, 1, &transfer.received, false);
        let restored = Checkpoint::restore(&checkpoint.encode().unwrap()).unwrap();
        assert_eq!(restored, checkpoint);
        let mut resumed = Download::new(&restored.pending, transfer.received);
        resumed.recheck();
        assert!(!resumed.checking());
        assert!(resumed.next().0.ends_with("/books/7/pages/2"));
        assert_eq!(resumed.append(&page(30)), Ok(Step::Complete));
        assert_eq!(
            kobo_comic::inspect(&resumed.received).unwrap().pages.len(),
            3
        );
    }
    #[test]
    fn restored_prefix_must_match_before_new_bytes_are_added() {
        let mut transfer = Download::new(&pending(), vec![0; CHUNK]);
        assert_eq!(transfer.offset(), 0);
        assert!(transfer.append(&vec![1; CHUNK]).is_err());
        assert_eq!(transfer.received, vec![0; CHUNK]);
        assert_eq!(transfer.append(&vec![0; CHUNK]), Ok(Step::Checked));
        assert_eq!(transfer.offset() as usize, CHUNK);
        assert_eq!(transfer.append(&[1]), Ok(Step::Complete));
        assert!(transfer.complete);
    }
    #[test]
    fn refuses_oversized_and_shortened_responses_and_exact_boundary_eof_works() {
        let mut transfer = Download::new(&pending(), vec![]);
        assert!(transfer.append(&vec![1; CHUNK + 1]).is_err());
        transfer.received = vec![0; MAX_COMIC];
        assert!(transfer.append(&[]).is_err());
        transfer.checked = MAX_COMIC;
        assert!(transfer.append(&[1]).is_err());
        assert_eq!(transfer.append(&[]), Ok(Step::Complete));
    }
    #[test]
    fn checkpoint_binds_metadata_to_exact_bytes_and_refuses_newer_or_bad_records() {
        let checkpoint = Checkpoint::new(pending(), 0, &[1, 2], true);
        let encoded = checkpoint.encode().unwrap();
        assert_eq!(Checkpoint::restore(&encoded).unwrap(), checkpoint);
        assert!(checkpoint.matches(&[1, 2]));
        assert!(!checkpoint.matches(&[2, 1]));
        for bad in [
            b"comic.cbz\tGarden\thttps://example.com".as_slice(),
            b"{}",
            b"",
        ] {
            assert!(Checkpoint::restore(bad).is_err());
        }
        let future = Schema::new("panels.download", 2, 4096)
            .unwrap()
            .encode(&Value::Null)
            .unwrap();
        assert!(Checkpoint::restore(&future).is_err());
        let mut bad = checkpoint.clone();
        bad.slot = 2;
        assert!(bad.encode().is_err());
        bad = checkpoint;
        bad.complete = false;
        assert!(bad.encode().is_err());
    }
}
