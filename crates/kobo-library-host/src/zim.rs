//! Reading a ZIM file: the archive format Kiwix publishes its libraries in.
//!
//! Written from the format's published description. A ZIM file is a list of
//! entries, each named by a namespace letter and a path, whose contents are
//! gathered into compressed clusters. Everything in it is somebody else's
//! data, so every number is checked against the size of the file before it is
//! used, and nothing is trusted to be in the order the description suggests.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;

const MAGIC: u32 = 0x044d_495a;
const HEADER: usize = 80;
/// The most entries a file may have. The whole of the English Wikipedia is
/// far above this, and far above what a reader's storage can hold.
const MAX_ENTRIES: u32 = 12_000_000;
/// The most one cluster may unpack to.
const MAX_CLUSTER: usize = 256 * 1024 * 1024;
/// How much of the entry table is read at a time.
const WINDOW: usize = 256 * 1024;
/// The longest one entry's description can be: its fixed part and two names.
const MAX_ENTRY: usize = 16 * 1024;

const DAMAGED: &str = "This ZIM file is damaged. Download it again.";
const CUT_SHORT: &str = "This ZIM file is not complete. Download it again.";

/// Where an entry leads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Place {
    /// Another entry, by its number.
    Redirect(u32),
    /// A blob in a cluster.
    Blob { cluster: u32, blob: u32 },
    /// Marks left by old versions that hold nothing.
    Nothing,
}

/// One entry of the file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub namespace: char,
    pub path: String,
    pub title: String,
    pub mime: u16,
    pub place: Place,
}

/// One unpacked cluster.
pub struct Cluster {
    bytes: Vec<u8>,
    offsets: Vec<usize>,
}

impl Cluster {
    #[must_use]
    pub fn blob(&self, blob: u32) -> Option<&[u8]> {
        let blob = blob as usize;
        let from = *self.offsets.get(blob)?;
        let to = *self.offsets.get(blob + 1)?;
        self.bytes.get(from..to)
    }
}

pub struct Zim {
    file: File,
    size: u64,
    pub major: u16,
    pub minor: u16,
    pub mimes: Vec<String>,
    entries: Vec<u64>,
    clusters: Vec<u64>,
    /// Every offset something is known to start at, in order: how far a
    /// cluster runs is said nowhere, and is at most to the next of these.
    seams: Vec<u64>,
    main: Option<u32>,
    window: Vec<u8>,
    window_at: u64,
}

impl Zim {
    /// # Errors
    ///
    /// Says why when the file cannot be read, is not a ZIM file, or was cut
    /// short.
    pub fn open(path: &Path) -> Result<Self, String> {
        let mut file = File::open(path)
            .map_err(|error| format!("{} could not be opened: {error}.", path.display()))?;
        let size = file
            .metadata()
            .map_err(|error| format!("{} could not be read: {error}.", path.display()))?
            .len();
        let head = read_at(&mut file, size, 0, HEADER)
            .map_err(|_| format!("{} is not a ZIM file.", path.display()))?;
        if u32_at(&head, 0) != Some(MAGIC) {
            return Err(format!("{} is not a ZIM file.", path.display()));
        }
        if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("zimaa"))
        {
            return Err("This is one part of a ZIM file in several parts. \
                 Join the parts into one file first."
                .to_owned());
        }
        let short = |at: usize| u16::from_le_bytes([head[at], head[at + 1]]);
        let word = |at: usize| u32_at(&head, at).unwrap_or(0);
        let long = |at: usize| u64_at(&head, at).unwrap_or(0);
        let entry_count = word(24);
        let cluster_count = word(28);
        if entry_count > MAX_ENTRIES || cluster_count > MAX_ENTRIES {
            return Err(
                "This ZIM file is too large for a Kobo. Choose a smaller edition.".to_owned(),
            );
        }
        let entries = pointers(&mut file, size, long(32), entry_count)?;
        let clusters = pointers(&mut file, size, long(48), cluster_count)?;
        let mimes = mime_types(&mut file, size, long(56))?;
        let mut seams = clusters.clone();
        seams.extend([long(32), long(40), long(48), long(56), long(72), size]);
        if let (Some(first), Some(last)) = (entries.iter().min(), entries.iter().max()) {
            seams.extend([*first, *last]);
        }
        seams.sort_unstable();
        seams.dedup();
        let main = Some(word(64)).filter(|main| *main < entry_count);
        Ok(Self {
            file,
            size,
            major: short(4),
            minor: short(6),
            mimes,
            entries,
            clusters,
            seams,
            main,
            window: Vec::new(),
            window_at: 0,
        })
    }

    #[must_use]
    pub fn len(&self) -> u32 {
        u32::try_from(self.entries.len()).unwrap_or(u32::MAX)
    }

    /// The entry the file opens on, when its header names one.
    #[must_use]
    pub const fn main(&self) -> Option<u32> {
        self.main
    }

    /// Whether the text of the file is all in one namespace, as it is since
    /// version 6.1 of the format, rather than spread by kind.
    #[must_use]
    pub const fn one_namespace(&self) -> bool {
        self.major > 6 || (self.major == 6 && self.minor >= 1)
    }

    #[must_use]
    pub fn mime(&self, entry: &Entry) -> &str {
        self.mimes
            .get(usize::from(entry.mime))
            .map_or("", String::as_str)
    }

    /// Reads one entry's description.
    ///
    /// # Errors
    ///
    /// Refuses an entry that is outside the file or not whole.
    pub fn entry(&mut self, index: u32) -> Result<Entry, String> {
        let at = *self.entries.get(index as usize).ok_or(DAMAGED)?;
        let held = at
            .checked_sub(self.window_at)
            .and_then(|skip| usize::try_from(skip).ok())
            .filter(|skip| skip + MAX_ENTRY <= self.window.len());
        let skip = if let Some(skip) = held {
            skip
        } else {
            // The entries are written one after another, so reading a run of
            // them at once turns millions of reads into thousands.
            let room = usize::try_from(self.size.saturating_sub(at)).unwrap_or(usize::MAX);
            self.window = read_at(&mut self.file, self.size, at, room.min(WINDOW))?;
            self.window_at = at;
            0
        };
        parse_entry(&self.window[skip..]).ok_or_else(|| DAMAGED.to_owned())
    }

    /// Unpacks one cluster.
    ///
    /// # Errors
    ///
    /// Says why when the cluster is damaged, too large, or packed in a way no
    /// current ZIM file is.
    pub fn cluster(&mut self, index: u32) -> Result<Cluster, String> {
        let at = *self.clusters.get(index as usize).ok_or(DAMAGED)?;
        let kind = *read_at(&mut self.file, self.size, at, 1)?
            .first()
            .ok_or(DAMAGED)?;
        let end = self
            .seams
            .get(self.seams.partition_point(|seam| *seam <= at))
            .copied()
            .unwrap_or(self.size);
        let wide = kind & 0x10 != 0;
        let body = at + 1;
        let room = end.saturating_sub(body);
        self.file
            .seek(SeekFrom::Start(body))
            .map_err(|_| DAMAGED.to_owned())?;
        let source = BufReader::new((&mut self.file).take(room));
        let mut out = Kept::default();
        match kind & 0x0f {
            // Nothing done to it. Zero is how the oldest files said so.
            0 | 1 => {
                copy(source, &mut out)?;
            }
            4 => {
                let mut source = source;
                // The decoder also reads what ends the stream, and a file
                // that leaves a gap after it is refused there. The words are
                // already whole by then, and the offsets below prove it.
                let ended = lzma_rs::xz_decompress(&mut source, &mut out);
                if ended.is_err() && out.bytes.is_empty() {
                    return Err(DAMAGED.to_owned());
                }
            }
            5 => {
                // It hands over a block of 128 KB at a time and refuses a
                // window over 128 MB, so what a damaged file claims to hold
                // is never made room for. One frame is one cluster.
                let decoder = zstd::stream::read::Decoder::with_buffer(source)
                    .map_err(|_| DAMAGED.to_owned())?
                    .single_frame();
                copy(decoder, &mut out)?;
            }
            _ => {
                return Err("This ZIM file is packed in a way this version of kobo \
                     cannot read. Choose a newer edition of it."
                    .to_owned());
            }
        }
        let offsets = offsets(&out.bytes, wide)?;
        Ok(Cluster {
            bytes: out.bytes,
            offsets,
        })
    }
}

/// Bytes unpacked so far, never more than one cluster may hold.
#[derive(Default)]
struct Kept {
    bytes: Vec<u8>,
}

impl Write for Kept {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.bytes.len() + bytes.len() > MAX_CLUSTER {
            return Err(io::Error::other("the cluster is too large"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn copy(mut source: impl Read, out: &mut Kept) -> Result<(), String> {
    io::copy(&mut source, out)
        .map(|_| ())
        .map_err(|_| DAMAGED.to_owned())
}

/// The table at the front of a cluster: where each blob starts, and where the
/// last one ends. How long the table is follows from its own first number.
fn offsets(bytes: &[u8], wide: bool) -> Result<Vec<usize>, String> {
    let step = if wide { 8 } else { 4 };
    let read = |index: usize| -> Option<usize> {
        if wide {
            u64_at(bytes, index * step).and_then(|offset| usize::try_from(offset).ok())
        } else {
            u32_at(bytes, index * step).map(|offset| offset as usize)
        }
    };
    let first = read(0).ok_or(DAMAGED)?;
    if first % step != 0 || first == 0 || first > bytes.len() {
        return Err(DAMAGED.to_owned());
    }
    let mut out = Vec::with_capacity(first / step);
    for index in 0..first / step {
        let offset = read(index).ok_or(DAMAGED)?;
        if offset > bytes.len() || out.last().is_some_and(|last| *last > offset) {
            return Err(DAMAGED.to_owned());
        }
        out.push(offset);
    }
    Ok(out)
}

fn parse_entry(bytes: &[u8]) -> Option<Entry> {
    let mime = u16::from_le_bytes(bytes.get(..2)?.try_into().ok()?);
    let namespace = char::from(*bytes.get(3)?);
    let (place, names) = match mime {
        0xffff => (Place::Redirect(u32_at(bytes, 8)?), 12),
        0xfffe | 0xfffd => (Place::Nothing, 8),
        _ => (
            Place::Blob {
                cluster: u32_at(bytes, 8)?,
                blob: u32_at(bytes, 12)?,
            },
            16,
        ),
    };
    let rest = bytes.get(names..)?;
    let (path, rest) = zero_ended(rest)?;
    let (title, _) = zero_ended(rest)?;
    // The title is left out when it is the path again.
    let title = if title.is_empty() {
        path.clone()
    } else {
        title
    };
    Some(Entry {
        namespace,
        path,
        title,
        mime,
        place,
    })
}

fn zero_ended(bytes: &[u8]) -> Option<(String, &[u8])> {
    let end = bytes.iter().take(MAX_ENTRY).position(|byte| *byte == 0)?;
    Some((
        String::from_utf8_lossy(&bytes[..end]).into_owned(),
        &bytes[end + 1..],
    ))
}

fn pointers(file: &mut File, size: u64, at: u64, count: u32) -> Result<Vec<u64>, String> {
    let bytes = read_at(file, size, at, count as usize * 8)?;
    let pointers: Vec<u64> = bytes
        .chunks_exact(8)
        .filter_map(|chunk| u64_at(chunk, 0))
        .collect();
    if pointers.iter().any(|pointer| *pointer >= size) {
        return Err(CUT_SHORT.to_owned());
    }
    Ok(pointers)
}

fn mime_types(file: &mut File, size: u64, at: u64) -> Result<Vec<String>, String> {
    let room = usize::try_from(size.saturating_sub(at)).unwrap_or(usize::MAX);
    let bytes = read_at(file, size, at, room.min(64 * 1024))?;
    let mut rest = bytes.as_slice();
    let mut out = Vec::new();
    while let Some((name, after)) = zero_ended(rest) {
        if name.is_empty() {
            break;
        }
        out.push(name);
        rest = after;
    }
    Ok(out)
}

fn read_at(file: &mut File, size: u64, at: u64, length: usize) -> Result<Vec<u8>, String> {
    if at.checked_add(length as u64).is_none_or(|end| end > size) {
        return Err(CUT_SHORT.to_owned());
    }
    file.seek(SeekFrom::Start(at))
        .map_err(|_| DAMAGED.to_owned())?;
    let mut out = vec![0; length];
    file.read_exact(&mut out)
        .map_err(|_| CUT_SHORT.to_owned())?;
    Ok(out)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    crate::pack::number(bytes, at)
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    let eight = bytes.get(at..at.checked_add(8)?)?;
    Some(u64::from_le_bytes(eight.try_into().ok()?))
}

/// Small ZIM files for the tests of this module and of the converter.
#[cfg(test)]
pub(crate) mod fixture {
    /// How a cluster is packed.
    #[derive(Clone, Copy)]
    pub(crate) enum Packing {
        Plain,
        Xz,
        Zstd,
    }

    /// One entry to write.
    pub(crate) enum Item {
        Page(char, &'static str, &'static str, u16, Vec<u8>),
        Redirect(char, &'static str, &'static str, u32),
    }

    pub(crate) const HTML: u16 = 0;
    pub(crate) const TEXT: u16 = 1;
    pub(crate) const PNG: u16 = 2;
    pub(crate) const LISTING: u16 = 3;

    /// Writes a file with every page in one cluster.
    pub(crate) fn zim(minor: u16, main: u32, packing: Packing, items: &[Item]) -> Vec<u8> {
        let mut out = vec![0; super::HEADER];
        for mime in ["text/html", "text/plain", "image/png", "listing"] {
            out.extend_from_slice(mime.as_bytes());
            out.push(0);
        }
        out.push(0);

        let pages: Vec<&Vec<u8>> = items
            .iter()
            .filter_map(|item| match item {
                Item::Page(.., bytes) => Some(bytes),
                Item::Redirect(..) => None,
            })
            .collect();
        let mut entries = Vec::new();
        let mut blob = 0u32;
        for item in items {
            entries.push(out.len() as u64);
            let (path, title) = match item {
                Item::Page(namespace, path, title, mime, _) => {
                    out.extend_from_slice(&mime.to_le_bytes());
                    out.extend_from_slice(&[0, *namespace as u8, 0, 0, 0, 0]);
                    out.extend_from_slice(&0u32.to_le_bytes());
                    out.extend_from_slice(&blob.to_le_bytes());
                    blob += 1;
                    (path, title)
                }
                Item::Redirect(namespace, path, title, to) => {
                    out.extend_from_slice(&0xffff_u16.to_le_bytes());
                    out.extend_from_slice(&[0, *namespace as u8, 0, 0, 0, 0]);
                    out.extend_from_slice(&to.to_le_bytes());
                    (path, title)
                }
            };
            out.extend_from_slice(path.as_bytes());
            out.push(0);
            out.extend_from_slice(title.as_bytes());
            out.push(0);
        }
        let entries_at = out.len() as u64;
        for entry in &entries {
            out.extend_from_slice(&entry.to_le_bytes());
        }

        let mut raw = Vec::new();
        let mut offset = (pages.len() + 1) * 4;
        raw.extend_from_slice(&u32::try_from(offset).expect("small").to_le_bytes());
        for page in &pages {
            offset += page.len();
            raw.extend_from_slice(&u32::try_from(offset).expect("small").to_le_bytes());
        }
        for page in &pages {
            raw.extend_from_slice(page);
        }
        let cluster_at = out.len() as u64;
        match packing {
            Packing::Plain => {
                out.push(1);
                out.extend_from_slice(&raw);
            }
            Packing::Xz => {
                out.push(4);
                let mut packed = Vec::new();
                lzma_rs::xz_compress(&mut raw.as_slice(), &mut packed).expect("memory is writable");
                out.extend_from_slice(&packed);
            }
            Packing::Zstd => {
                out.push(5);
                let packed =
                    zstd::stream::encode_all(raw.as_slice(), 1).expect("memory is writable");
                out.extend_from_slice(&packed);
            }
        }
        let table_at = out.len() as u64;
        out.extend_from_slice(&cluster_at.to_le_bytes());
        let end = out.len() as u64;

        out[..4].copy_from_slice(&super::MAGIC.to_le_bytes());
        out[4..6].copy_from_slice(&6u16.to_le_bytes());
        out[6..8].copy_from_slice(&minor.to_le_bytes());
        out[24..28].copy_from_slice(&u32::try_from(items.len()).expect("few").to_le_bytes());
        out[28..32].copy_from_slice(&1u32.to_le_bytes());
        out[32..40].copy_from_slice(&entries_at.to_le_bytes());
        out[40..48].copy_from_slice(&u64::MAX.to_le_bytes());
        out[48..56].copy_from_slice(&table_at.to_le_bytes());
        out[56..64].copy_from_slice(&(super::HEADER as u64).to_le_bytes());
        out[64..68].copy_from_slice(&main.to_le_bytes());
        out[68..72].copy_from_slice(&u32::MAX.to_le_bytes());
        out[72..80].copy_from_slice(&end.to_le_bytes());
        out.extend_from_slice(&[0; 16]);
        out
    }

    /// Puts bytes in a file of their own for one test.
    pub(crate) fn on_disk(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let folder = std::env::temp_dir().join(format!("kobo-library-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("the temporary folder is writable");
        let path = folder.join(name);
        std::fs::write(&path, bytes).expect("the temporary folder is writable");
        path
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::{on_disk, zim, Item, Packing, HTML, TEXT};
    use super::*;

    fn items() -> Vec<Item> {
        vec![
            Item::Page('C', "Bowline", "Bowline", HTML, b"<p>A loop.</p>".to_vec()),
            Item::Redirect('C', "King_of_knots", "", 0),
            Item::Page('M', "Title", "", TEXT, b"Knots".to_vec()),
        ]
    }

    #[test]
    fn entries_and_clusters_read_the_same_however_they_are_packed() {
        for (name, packing) in [
            ("plain.zim", Packing::Plain),
            ("xz.zim", Packing::Xz),
            ("zstd.zim", Packing::Zstd),
        ] {
            let path = on_disk(name, &zim(1, 0, packing, &items()));
            let mut file = Zim::open(&path).expect("it is a ZIM file");
            assert_eq!(file.len(), 3);
            assert_eq!(file.main(), Some(0));
            assert!(file.one_namespace());
            let page = file.entry(0).expect("the first entry is whole");
            assert_eq!(page.title, "Bowline");
            assert_eq!(file.mime(&page), "text/html");
            let redirect = file.entry(1).expect("the second entry is whole");
            assert_eq!(redirect.place, Place::Redirect(0));
            assert_eq!(
                redirect.title, "King_of_knots",
                "an absent title is the path"
            );
            let cluster = file.cluster(0).expect("the cluster unpacks");
            assert_eq!(cluster.blob(0), Some(&b"<p>A loop.</p>"[..]), "{name}");
            assert_eq!(cluster.blob(1), Some(&b"Knots"[..]), "{name}");
            assert_eq!(cluster.blob(2), None);
        }
    }

    /// A frame says how much memory its unpacking needs, and a made-up file
    /// can ask for any amount.
    #[test]
    fn a_cluster_that_asks_for_a_quarter_of_a_gigabyte_is_refused() {
        let mut bytes = zim(1, 0, Packing::Zstd, &items());
        let frame = bytes
            .windows(4)
            .position(|four| four == [0x28, 0xb5, 0x2f, 0xfd])
            .expect("the cluster is a zstd frame");
        // The flags and one byte of size, which become no flags and a window.
        assert_eq!(bytes[frame + 4] & 0xe0, 0x20, "a short frame");
        bytes[frame + 4] = 0;
        for (window, unpacks) in [(0, true), (18 << 3, false)] {
            bytes[frame + 5] = window;
            let path = on_disk(&format!("window-{window}.zim"), &bytes);
            let mut file = Zim::open(&path).expect("the rest of the file is whole");
            assert_eq!(file.cluster(0).is_ok(), unpacks, "{window}");
        }
    }

    #[test]
    fn a_file_cut_short_says_so() {
        let whole = zim(1, 0, Packing::Plain, &items());
        for keep in [100, whole.len() - 60] {
            let path = on_disk(&format!("short-{keep}.zim"), &whole[..keep]);
            let error = Zim::open(&path).err().expect("it is not whole");
            assert!(error.contains("not complete"), "{error}");
        }
        let path = on_disk("not.zim", b"PK\x03\x04");
        assert!(Zim::open(&path)
            .err()
            .is_some_and(|error| error.contains("not a ZIM file")));
    }

    #[test]
    fn a_damaged_cluster_is_refused_and_never_read_past_its_end() {
        assert!(offsets(&[8, 0, 0, 0, 255, 0, 0, 0], false).is_err());
        assert!(offsets(&[3, 0, 0, 0], false).is_err());
        assert!(offsets(&[], false).is_err());
        assert!(offsets(&[12, 0, 0, 0, 14, 0, 0, 0, 13, 0, 0, 0, 1, 2], false).is_err());
        assert_eq!(
            offsets(&[8, 0, 0, 0, 10, 0, 0, 0, 1, 2], false),
            Ok(vec![8, 10])
        );
    }
}
