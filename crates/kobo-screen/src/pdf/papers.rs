//! Documents that are open, read from their files. PDFs are read a part at a
//! time while somebody looks at them.
//!
//! What is on the screen is a drawing of a document at whatever size its
//! window is, and the file has the words. The page in view and the one after
//! it are read in a tenth of a second and go first. The rest takes a second
//! or so and follows them.

use super::poppler;
use super::reader::{Made, Reader};
use crate::engine::{Event, Teller};
use crate::office;
use crate::writer::escaped;
use crate::writer::Written;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use std::{fs, thread};

/// Pages read of a long document at once: an hour's reading, and about what
/// the reader takes in one book.
const MOST_PAGES: usize = 60;

/// Readings kept, with their pictures.
const MOST_KEPT: usize = 10;

/// How long a document on the web is waited for. Most are here before anybody
/// would notice, and for the rest the words the browser has go up first.
const FETCHED_WITHIN: Duration = Duration::from_millis(600);

/// Gets a file from the web, or nothing.
pub type Fetch = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// What there is of a document to show.
#[derive(Clone, Debug)]
pub struct Paper {
    pub written: Written,
    pub title: String,
    pub file: PathBuf,
    /// Where its pictures are.
    pub folder: PathBuf,
    /// The first words of the page in view.
    pub opening: Option<String>,
}

impl Paper {
    /// Whether some words from the screen are in it. Of a long paragraph its
    /// start is enough.
    #[must_use]
    pub fn says(&self, words: &str) -> bool {
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        let start: String = words.chars().take(40).collect();
        let mut paragraphs = self.written.paragraphs.iter();
        paragraphs.any(|paragraph| paragraph.contains(start.trim()))
            // Headings are not counted as paragraphs.
            || self.written.html.contains(&escaped(start.trim()))
    }
}

struct Reading {
    made: Made,
    folder: PathBuf,
    pages: Range<usize>,
    changed: Option<SystemTime>,
    /// Whether the rest of it is still being read.
    is_coming: bool,
}

enum Come {
    Read(PathBuf, Option<Box<Reading>>),
    Fetched(String, Option<PathBuf>),
}

pub struct Papers {
    folder: PathBuf,
    fetch: Fetch,
    teller: Teller,
    read: HashMap<PathBuf, Reading>,
    /// Documents by their addresses, with nothing for one that is on its way
    /// or cannot be had.
    fetched: HashMap<String, Option<PathBuf>>,
    folders: VecDeque<PathBuf>,
    made: usize,
    coming: (Sender<Come>, Receiver<Come>),
    /// Whether there is anything here to read PDFs with.
    has_tools: bool,
}

impl Papers {
    /// Keeps what it makes in `folder`, which is its own and is emptied:
    /// pages of what somebody was reading are not left about.
    #[must_use]
    pub fn new(folder: PathBuf, fetch: Fetch, teller: Teller) -> Self {
        let _ = fs::remove_dir_all(&folder);
        Self {
            folder,
            fetch,
            teller,
            read: HashMap::new(),
            fetched: HashMap::new(),
            folders: VecDeque::new(),
            made: 0,
            coming: channel(),
            has_tools: poppler::is_here(),
        }
    }

    #[must_use]
    pub const fn reads_pdfs(&self) -> bool {
        self.has_tools
    }

    /// A word processor's document, as it was last saved.
    pub fn saved(&mut self, file: &Path) -> Option<Paper> {
        let changed = fs::metadata(file).ok()?.modified().ok();
        let is_known = self
            .read
            .get(file)
            .is_some_and(|known| known.changed == changed);
        if !is_known {
            let folder = self.folder()?;
            let written = office::read(file, &folder)?;
            let made = Made {
                written,
                title: file.file_stem()?.to_string_lossy().into_owned(),
                openings: HashMap::new(),
            };
            let reading = Reading {
                made,
                folder,
                pages: 0..0,
                changed,
                is_coming: false,
            };
            self.read.insert(file.to_owned(), reading);
        }
        self.paper(file, None)
    }

    fn paper(&self, file: &Path, page: Option<usize>) -> Option<Paper> {
        let known = self.read.get(file)?;
        Some(Paper {
            written: known.made.written.clone(),
            title: known.made.title.clone(),
            file: file.to_owned(),
            folder: known.folder.clone(),
            opening: page.and_then(|page| known.made.openings.get(&page).cloned()),
        })
    }

    /// What there is of a document at the page in view. Nothing when it cannot
    /// be read, or something newer is on the screen.
    pub fn read(
        &mut self,
        file: &Path,
        page: Option<usize>,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Option<Paper> {
        if !self.has_tools {
            return None;
        }
        while let Ok(come) = self.coming.1.try_recv() {
            self.take(come);
        }
        let about = fs::metadata(file).ok()?;
        let changed = about.modified().ok();
        let is_known = self.read.get(file).is_some_and(|known| {
            let is_in = page.is_none_or(|page| known.pages.contains(&page));
            known.changed == changed && (is_in || known.is_coming)
        });
        if !is_known {
            self.begin(file, page, changed, stop);
            if stop() {
                return None;
            }
        }
        self.paper(file, page)
    }

    /// Reads the page in view and the next, and has the rest read after them.
    /// A file that is just being written over is not a document for a moment,
    /// and what was read of it before is kept.
    fn begin(
        &mut self,
        file: &Path,
        page: Option<usize>,
        changed: Option<SystemTime>,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Option<()> {
        let mut reader = Reader::open(file)?;
        let count = reader.pages();
        let from = page.unwrap_or(0).min(count - 1);
        let first = from..(from + 2).min(count);
        let folder = self.folder()?;
        let made = reader.read(first.clone(), &folder, stop)?;
        let start = from.saturating_sub(5).min(count.saturating_sub(MOST_PAGES));
        let rest = start..(start + MOST_PAGES).min(count);
        let is_coming = rest != first;
        let reading = Reading {
            made,
            folder,
            pages: first,
            changed,
            is_coming,
        };
        self.read.insert(file.to_owned(), reading);
        if is_coming {
            let folder = self.folder()?;
            let (file, come) = (file.to_owned(), self.coming.0.clone());
            let teller = self.teller.clone();
            thread::spawn(move || {
                let made = reader.read(rest.clone(), &folder, &|| false);
                let reading = made.map(|made| Reading {
                    made,
                    folder,
                    pages: rest,
                    changed,
                    is_coming: false,
                });
                if come.send(Come::Read(file, reading.map(Box::new))).is_ok() {
                    let _ = teller.events.send(Event::Loaded);
                }
            });
        }
        Some(())
    }

    /// The document at an address, when it can be had: a file here, or one on
    /// the web fetched again. The browser has it and has no way to hand it
    /// over, and one that needs its owner's own sign-in is read from the
    /// window instead.
    pub fn at(&mut self, address: &str) -> Option<PathBuf> {
        let address = address.split('#').next().unwrap_or(address);
        if let Some(path) = address.strip_prefix("file://") {
            return Some(PathBuf::from(unescaped(path)));
        }
        if !address.starts_with("http") {
            return None;
        }
        if let Some(known) = self.fetched.get(address) {
            if known.is_some() {
                return known.clone();
            }
        } else {
            self.fetched.insert(address.to_owned(), None);
            let file = self.folder()?.join("document.pdf");
            let (address, come) = (address.to_owned(), self.coming.0.clone());
            let (fetch, teller) = (Arc::clone(&self.fetch), self.teller.clone());
            thread::spawn(move || {
                let bytes = fetch(&address).filter(|bytes| bytes.starts_with(b"%PDF-"));
                let file = bytes.and_then(|bytes| fs::write(&file, bytes).ok().map(|()| file));
                if come.send(Come::Fetched(address, file)).is_ok() {
                    let _ = teller.events.send(Event::Loaded);
                }
            });
            if let Ok(come) = self.coming.1.recv_timeout(FETCHED_WITHIN) {
                self.take(come);
            }
        }
        while let Ok(come) = self.coming.1.try_recv() {
            self.take(come);
        }
        self.fetched.get(address).cloned().flatten()
    }

    fn take(&mut self, come: Come) {
        match come {
            Come::Read(file, Some(reading)) => {
                self.read.insert(file, *reading);
            }
            Come::Read(file, None) => {
                if let Some(known) = self.read.get_mut(&file) {
                    known.is_coming = false;
                }
            }
            Come::Fetched(address, file) => {
                self.fetched.insert(address, file);
            }
        }
    }

    /// An empty folder for one reading. The oldest goes when there are many.
    fn folder(&mut self) -> Option<PathBuf> {
        self.made += 1;
        let folder = self.folder.join(self.made.to_string());
        fs::create_dir_all(&folder).ok()?;
        self.folders.push_back(folder.clone());
        if self.folders.len() > MOST_KEPT {
            let old = self.folders.pop_front()?;
            let _ = fs::remove_dir_all(&old);
            self.read.retain(|_, reading| reading.folder != old);
            self.fetched
                .retain(|_, file| file.as_ref().is_none_or(|file| !file.starts_with(&old)));
        }
        Some(folder)
    }
}

impl Drop for Papers {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// A path as it is written in an address, as it is on the disk.
#[must_use]
pub fn unescaped(path: &str) -> String {
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let Some((first, after)) = rest.split_first() {
        let code = after.get(..2).filter(|_| *first == b'%');
        let code = code.and_then(|code| std::str::from_utf8(code).ok());
        if let Some(byte) = code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            bytes.push(byte);
            rest = &after[2..];
        } else {
            bytes.push(*first);
            rest = after;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}
