//! Keeping what was printed: each document as one archive of page pictures,
//! and the list Books reads to show them.
//!
//! A document is written as it arrives, a page at a time, to a file no list
//! names and no shelf will hand over. Only when its last page is in is it
//! given its name and added to the list, so a print that stops half way
//! leaves nothing behind for the owner to open and find short.
//!
//! The archive is the plain kind, with nothing in it compressed twice: each
//! page is a picture that is already compressed, and the reader that opens
//! these checks every page against the sum stored beside it.

use super::raster::Page;
use kobo_protocol::printed::{self, Document};
use std::fs::{self, File};
use std::io::{self, Seek, Write};
use std::path::{Path, PathBuf};

/// The most pages one document holds. A longer print is kept up to here.
pub const MAX_PAGES: usize = 500;
/// The largest a page's picture may be once compressed, which is the most
/// the page-picture reader will read for one page.
const MAX_PAGE_BYTES: usize = kobo_image::MAX_SOURCE_BYTES;

/// The folder printed documents are kept in.
#[derive(Clone, Debug)]
pub struct Pile {
    folder: PathBuf,
}

/// What came of adding a page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Added {
    Kept,
    /// The document is as long as one may be. This page and any after it
    /// are not kept.
    Full,
}

impl Pile {
    #[must_use]
    pub fn new(folder: &Path) -> Self {
        Self {
            folder: folder.to_path_buf(),
        }
    }

    /// The documents kept, newest first.
    #[must_use]
    pub fn documents(&self) -> Vec<Document> {
        fs::read(self.folder.join(printed::INDEX))
            .map(|bytes| printed::decode(&bytes))
            .unwrap_or_default()
    }

    /// Removes what an interrupted print left: files that were being
    /// written when the reader lost power or the session ended.
    pub fn sweep(&self) {
        let Ok(entries) = fs::read_dir(&self.folder) else {
            return;
        };
        for entry in entries.flatten() {
            if entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with('.'))
            {
                let _ignored = fs::remove_file(entry.path());
            }
        }
    }

    /// Whether the card can take `wanted` more bytes and still leave the
    /// stock reader's library room to grow. The same reserve an
    /// application's shelf keeps, for the same reason: the library's
    /// database shares the partition. A card that cannot be asked is taken
    /// to have room.
    fn room_for(&self, wanted: u64) -> bool {
        let mut here = Some(self.folder.as_path());
        while let Some(path) = here {
            if let Some(free) = kobo_abi::free_space(path) {
                return free.saturating_sub(wanted) >= kobo_protocol::SHELF_RESERVE;
            }
            here = path.parent();
        }
        true
    }

    /// `title`, or `title (1)`, `title (2)` and on when a document kept
    /// already goes by it, so two prints of the same file can be told apart
    /// in Books. A title too long for its number gives up its end, not the
    /// number.
    fn unused_title(&self, title: &str) -> String {
        let taken: Vec<String> = self
            .documents()
            .into_iter()
            .map(|kept| kept.title)
            .collect();
        if !taken.iter().any(|kept| kept == title) {
            return title.to_owned();
        }
        (1..=printed::MAX_DOCUMENTS)
            .map(|again| {
                let number = format!(" ({again})");
                let mut base = title.to_owned();
                while base.len() + number.len() > printed::MAX_TITLE_LEN {
                    base.pop();
                }
                format!("{}{number}", base.trim_end())
            })
            .find(|numbered| !taken.contains(numbered))
            .unwrap_or_else(|| title.to_owned())
    }

    /// Starts a document that arrived at `printed_at`, in milliseconds
    /// since 1970.
    ///
    /// # Errors
    ///
    /// When the folder cannot be made, the card has no room, or the file
    /// cannot be opened.
    pub fn begin(&self, printed_at: u64) -> io::Result<Writing> {
        fs::create_dir_all(&self.folder)?;
        if !self.room_for(u64::try_from(MAX_PAGE_BYTES).unwrap_or(u64::MAX)) {
            return Err(io::Error::other("the card has no room for printed pages"));
        }
        let taken: Vec<String> = self.documents().into_iter().map(|kept| kept.file).collect();
        let name = (0..1000)
            .map(|again| printed::file_name(printed_at, again))
            .find(|name| !taken.contains(name) && !self.folder.join(name).exists())
            .unwrap_or_else(|| printed::file_name(printed_at, 0));
        let partial = self.folder.join(format!(".{name}.writing"));
        Ok(Writing {
            pile: self.clone(),
            file: Some(File::create(&partial)?),
            partial,
            name,
            printed_at,
            entries: Vec::new(),
            written: 0,
        })
    }

    /// Puts `document` at the head of the list and lets go of the oldest
    /// past the number kept.
    fn list(&self, document: Document) -> io::Result<()> {
        let mut documents = self.documents();
        documents.retain(|kept| kept.file != document.file);
        documents.insert(0, document);
        let dropped = documents.split_off(documents.len().min(printed::MAX_DOCUMENTS));
        let next = self.folder.join(format!(".{}.writing", printed::INDEX));
        let mut file = File::create(&next)?;
        file.write_all(&printed::encode(&documents))?;
        file.sync_all()?;
        fs::rename(&next, self.folder.join(printed::INDEX))?;
        // After the list no longer names them, so a list never names a file
        // that is gone.
        for old in dropped {
            let _ignored = fs::remove_file(self.folder.join(old.file));
        }
        Ok(())
    }
}

#[derive(Debug)]
struct Entry {
    name: String,
    sum: u32,
    size: u32,
    offset: u32,
}

/// A document being written.
#[derive(Debug)]
pub struct Writing {
    pile: Pile,
    /// The open file, until the document is finished or given up.
    file: Option<File>,
    partial: PathBuf,
    name: String,
    printed_at: u64,
    entries: Vec<Entry>,
    written: u64,
}

impl Writing {
    /// How many pages are in so far.
    #[must_use]
    pub fn pages(&self) -> usize {
        self.entries.len()
    }

    /// Adds a page.
    ///
    /// # Errors
    ///
    /// When the page cannot be made into a picture, the card has run out of
    /// room, or the write fails.
    pub fn add(&mut self, page: &Page) -> io::Result<Added> {
        if self.entries.len() >= MAX_PAGES {
            return Ok(Added::Full);
        }
        let picture = compressed(page)?;
        let name = format!("page-{:04}.png", self.entries.len() + 1);
        // What the archive will come to with this page and the directory
        // that closes it: a header and the name for each page, twice over,
        // and the closing record.
        let overhead = (30 + 46 + 2 * name.len()) * (self.entries.len() + 1) + 22;
        let after = self.written + u64::try_from(picture.len() + overhead).unwrap_or(u64::MAX);
        if after > u64::try_from(printed::MAX_DOCUMENT_BYTES).unwrap_or(u64::MAX) {
            return Ok(Added::Full);
        }
        if !self
            .pile
            .room_for(u64::try_from(picture.len()).unwrap_or(u64::MAX))
        {
            return Err(io::Error::other("the card has no room for printed pages"));
        }
        let entry = Entry {
            sum: checksum(&picture),
            size: u32::try_from(picture.len()).map_err(io::Error::other)?,
            offset: u32::try_from(self.written).map_err(io::Error::other)?,
            name,
        };
        let mut header = Vec::with_capacity(30 + entry.name.len());
        header.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        entry.describe(&mut header);
        header.extend_from_slice(entry.name.as_bytes());
        let file = self.file.as_mut().ok_or(io::ErrorKind::NotFound)?;
        file.write_all(&header)?;
        file.write_all(&picture)?;
        self.written += u64::try_from(header.len() + picture.len()).unwrap_or(u64::MAX);
        self.entries.push(entry);
        Ok(Added::Kept)
    }

    /// Closes the document, gives it its name and lists it under `title`.
    ///
    /// # Errors
    ///
    /// When there is no page in it, or the file cannot be finished. Nothing
    /// is listed then and what was written is removed.
    pub fn finish(mut self, title: &str) -> io::Result<Document> {
        let pages = u16::try_from(self.entries.len()).map_err(io::Error::other)?;
        if pages == 0 {
            return Err(io::Error::other("a document with no pages"));
        }
        let mut file = self.file.take().ok_or(io::ErrorKind::NotFound)?;
        let start = u32::try_from(file.stream_position()?).map_err(io::Error::other)?;
        let mut directory = Vec::new();
        for entry in &self.entries {
            directory.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
            // The version of the format this was made to.
            directory.extend_from_slice(&20_u16.to_le_bytes());
            entry.describe(&mut directory);
            // No comment, first disk, no attributes inside or out.
            directory.extend_from_slice(&[0; 10]);
            directory.extend_from_slice(&entry.offset.to_le_bytes());
            directory.extend_from_slice(entry.name.as_bytes());
        }
        let length = u32::try_from(directory.len()).map_err(io::Error::other)?;
        directory.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
        directory.extend_from_slice(&[0; 4]);
        directory.extend_from_slice(&pages.to_le_bytes());
        directory.extend_from_slice(&pages.to_le_bytes());
        directory.extend_from_slice(&length.to_le_bytes());
        directory.extend_from_slice(&start.to_le_bytes());
        directory.extend_from_slice(&[0; 2]);
        file.write_all(&directory)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&self.partial, self.pile.folder.join(&self.name))?;
        let document = Document {
            file: self.name.clone(),
            title: self.pile.unused_title(
                &printed::plain_title(title).unwrap_or_else(|| super::UNTITLED.to_owned()),
            ),
            pages,
            printed_at: self.printed_at,
        };
        self.pile.list(document.clone())?;
        Ok(document)
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        // Still holding the file means the document was never finished.
        if self.file.take().is_some() {
            let _ignored = fs::remove_file(&self.partial);
        }
    }
}

impl Entry {
    /// The fields a page's own header and its line in the directory share:
    /// the version needed to read it, no flags, stored as it is, no date,
    /// its sum, its size twice since nothing is compressed, and the lengths
    /// of its name and of the extra data it does not have.
    fn describe(&self, into: &mut Vec<u8>) {
        into.extend_from_slice(&20_u16.to_le_bytes());
        into.extend_from_slice(&[0; 4]);
        // Midnight on the first of January 1980, the earliest date the
        // format can say, for a file whose date nothing reads.
        into.extend_from_slice(&0_u16.to_le_bytes());
        into.extend_from_slice(&0x0021_u16.to_le_bytes());
        into.extend_from_slice(&self.sum.to_le_bytes());
        into.extend_from_slice(&self.size.to_le_bytes());
        into.extend_from_slice(&self.size.to_le_bytes());
        into.extend_from_slice(
            &u16::try_from(self.name.len())
                .unwrap_or(u16::MAX)
                .to_le_bytes(),
        );
        into.extend_from_slice(&0_u16.to_le_bytes());
    }
}

/// The page as a compressed picture no larger than a page may be.
///
/// A page of text compresses to a small fraction of the limit. A page that
/// is one large photograph may not, and is then halved each way until it
/// does, which costs it sharpness and keeps it in the document.
fn compressed(page: &Page) -> io::Result<Vec<u8>> {
    let mut page = page.clone();
    loop {
        let picture = kobo_image::encode_png_grey(page.width, page.height, &page.grey)
            .map_err(|error| io::Error::other(error.to_string()))?;
        if picture.len() <= MAX_PAGE_BYTES {
            return Ok(picture);
        }
        if page.width < 2 || page.height < 2 {
            return Err(io::Error::other("a page that cannot be made small enough"));
        }
        page = halved(&page);
    }
}

/// The page at half the size each way, each pixel the mean of four.
fn halved(page: &Page) -> Page {
    let width = page.width / 2;
    let height = page.height / 2;
    let across = usize::try_from(page.width).unwrap_or(0);
    let mut grey = Vec::with_capacity(usize::try_from(width * height).unwrap_or(0));
    for row in 0..usize::try_from(height).unwrap_or(0) {
        let upper = &page.grey[2 * row * across..];
        let lower = &page.grey[(2 * row + 1) * across..];
        for column in 0..usize::try_from(width).unwrap_or(0) {
            let sum = u16::from(upper[2 * column])
                + u16::from(upper[2 * column + 1])
                + u16::from(lower[2 * column])
                + u16::from(lower[2 * column + 1]);
            grey.push(u8::try_from(sum / 4).unwrap_or(u8::MAX));
        }
    }
    Page {
        width,
        height,
        grey,
    }
}

/// The sum an archive stores beside each file, which whoever reads the file
/// back computes again to know it arrived whole.
fn checksum(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0_u32; 256];
        let mut index = 0;
        let mut start = 0_u32;
        while index < 256 {
            let mut value = start;
            let mut bit = 0;
            while bit < 8 {
                value = if value & 1 == 1 {
                    0xedb8_8320 ^ (value >> 1)
                } else {
                    value >> 1
                };
                bit += 1;
            }
            table[index] = value;
            index += 1;
            start += 1;
        }
        table
    };
    let mut sum = u32::MAX;
    for byte in bytes {
        sum = TABLE[usize::from((sum.to_le_bytes()[0]) ^ byte)] ^ (sum >> 8);
    }
    !sum
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
