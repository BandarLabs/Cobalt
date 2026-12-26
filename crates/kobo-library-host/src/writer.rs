//! Writing a pack from articles handed over one at a time.
//!
//! Articles go to disk as they come, so a library of a hundred megabytes is
//! never held in memory. The file is written beside its final name and moved
//! there at the end, so a conversion that stops half way leaves nothing that
//! looks like a library.

use crate::pack::{
    self, Article, Block, Entry, Header, Kind, Meta, Slice, Title, CHUNK_TARGET, HEADER, MAX_BODY,
    MAX_LETTERS, MAX_PACK, PICTURE_RECORD, TITLE_BLOCK,
};
use crate::page::Page;
use crate::Produced;
use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub(crate) struct Writer {
    kind: Kind,
    file: BufWriter<File>,
    /// Where the file is while it is being written.
    unfinished: PathBuf,
    path: PathBuf,
    at: u64,
    articles: Vec<Article>,
    /// Where each finished chunk starts.
    chunks: Vec<u32>,
    chunk: String,
    finished: bool,
}

impl Writer {
    /// Starts a pack for `articles` articles, named after `name`.
    ///
    /// `out` is the file to write when it has the extension of this kind, and
    /// otherwise the folder to write it in.
    pub(crate) fn create(
        kind: Kind,
        out: &Path,
        name: &str,
        articles: usize,
    ) -> Result<Self, String> {
        let is_file = out
            .extension()
            .is_some_and(|extension| extension == kind.extension());
        let path = if is_file {
            out.to_owned()
        } else {
            std::fs::create_dir_all(out).map_err(|error| cannot_write(out, &error))?;
            out.join(format!("{name}.{}", kind.extension()))
        };
        let mut unfinished = path.clone().into_os_string();
        unfinished.push(".part");
        let unfinished = PathBuf::from(unfinished);
        let file = File::create(&unfinished).map_err(|error| cannot_write(&path, &error))?;
        let mut writer = Self {
            kind,
            file: BufWriter::new(file),
            unfinished,
            path,
            at: 0,
            articles: vec![Article::default(); articles],
            chunks: Vec::new(),
            chunk: String::new(),
            finished: false,
        };
        writer.put(&[0; HEADER])?;
        Ok(writer)
    }

    fn put(&mut self, bytes: &[u8]) -> Result<Slice, String> {
        let slice = Slice {
            offset: self.place()?,
            length: u32::try_from(bytes.len()).map_err(|_| too_large())?,
        };
        self.at += bytes.len() as u64;
        if self.at > MAX_PACK {
            return Err(too_large());
        }
        self.file
            .write_all(bytes)
            .map_err(|error| cannot_write(&self.path, &error))?;
        Ok(slice)
    }

    fn place(&self) -> Result<u32, String> {
        u32::try_from(self.at).map_err(|_| too_large())
    }

    /// Writes one article under its number, in as many parts as it needs.
    pub(crate) fn article(&mut self, number: u32, title: &str, page: &Page) -> Result<(), String> {
        let title = pack::one_line(title);
        let title = pack::clipped(&title);
        let mut record = number as usize;
        for (index, part) in page
            .parts(MAX_BODY - pack::MAX_TITLE - 16)
            .iter()
            .enumerate()
        {
            if index > 0 {
                let next = self.articles.len();
                self.articles.push(Article::default());
                self.articles[record].next = u32::try_from(next).map_err(|_| too_large())?;
                record = next;
            }
            let title = if index == 0 {
                title.to_owned()
            } else {
                format!("{title}, part {}", index + 1)
            };
            self.body(record, &title, part)?;
        }
        Ok(())
    }

    fn body(&mut self, record: usize, title: &str, html: &str) -> Result<(), String> {
        let length = title.len() + 1 + html.len();
        if !self.chunk.is_empty() && self.chunk.len() + length > CHUNK_TARGET {
            self.end_chunk()?;
        }
        let whole = |value: usize| u32::try_from(value).map_err(|_| too_large());
        let article = &mut self.articles[record];
        article.chunk = whole(self.chunks.len())?;
        article.start = whole(self.chunk.len())?;
        article.length = whole(length)?;
        self.chunk.push_str(title);
        self.chunk.push('\n');
        self.chunk.push_str(html);
        Ok(())
    }

    fn end_chunk(&mut self) -> Result<(), String> {
        let packed = pack::pack(self.chunk.as_bytes());
        let slice = self.put(&packed)?;
        self.chunks.push(slice.offset);
        self.chunk.clear();
        Ok(())
    }

    /// Writes everything that is not an article, and gives the file its name.
    ///
    /// `picture` is asked for each picture in turn. Pictures come last because
    /// they are what a library can lose: when the file is full, the rest of
    /// them are left out and the words are all there.
    pub(crate) fn finish(
        mut self,
        mut meta: Meta,
        titles: Vec<Title>,
        contents: &[Entry],
        pictures: usize,
        picture: &mut dyn FnMut(usize) -> Option<Vec<u8>>,
    ) -> Result<Produced, String> {
        if !self.chunk.is_empty() {
            self.end_chunk()?;
        }
        let end = self.place()?;
        let mut offsets = Vec::with_capacity(self.chunks.len() * 4 + 4);
        for chunk in self.chunks.iter().chain([&end]) {
            offsets.extend_from_slice(&chunk.to_le_bytes());
        }

        let mut sections = [Slice::default(); 8];
        let index = self.titles(&mut meta, titles)?;
        let articles: Vec<u8> = self
            .articles
            .iter()
            .flat_map(|article| article.encode())
            .collect();
        sections[pack::Section::Articles as usize] = self.put(&articles)?;
        sections[pack::Section::Chunks as usize] = self.put(&offsets)?;
        sections[pack::Section::Index as usize] = self.put(&index)?;
        if !contents.is_empty() {
            let packed = pack::pack(&pack::encode_contents(contents));
            sections[pack::Section::Contents as usize] = self.put(&packed)?;
        }
        sections[pack::Section::Meta as usize] = self.put(&pack::pack(&meta.encode()))?;

        let records = self.put(&vec![0; pictures * PICTURE_RECORD])?;
        sections[pack::Section::Pictures as usize] = records;
        let mut kept = vec![0u8; pictures * PICTURE_RECORD];
        for (number, record) in kept.chunks_exact_mut(PICTURE_RECORD).enumerate() {
            let Some(bytes) = picture(number) else {
                continue;
            };
            if self.at + bytes.len() as u64 > MAX_PACK {
                break;
            }
            let slice = self.put(&bytes)?;
            record[..4].copy_from_slice(&slice.offset.to_le_bytes());
            record[4..].copy_from_slice(&slice.length.to_le_bytes());
        }
        let total = self.place()?;
        self.rewrite(records.offset, &kept)?;
        self.rewrite(0, &Header::new(total, sections).encode())?;
        self.file
            .flush()
            .map_err(|error| cannot_write(&self.path, &error))?;
        std::fs::rename(&self.unfinished, &self.path)
            .map_err(|error| cannot_write(&self.path, &error))?;
        self.finished = true;
        Ok(Produced {
            file: self.path.clone(),
            title: meta.title,
            kind: self.kind.extension().to_owned(),
            entries: meta.articles as usize,
        })
    }

    fn rewrite(&mut self, at: u32, bytes: &[u8]) -> Result<(), String> {
        self.file
            .seek(SeekFrom::Start(u64::from(at)))
            .and_then(|_| self.file.write_all(bytes))
            .map_err(|error| cannot_write(&self.path, &error))
    }

    /// Sorts and writes the titles, and returns the packed index over them.
    fn titles(&mut self, meta: &mut Meta, titles: Vec<Title>) -> Result<Vec<u8>, String> {
        let mut sorted: Vec<(String, Title)> = titles
            .into_iter()
            .filter(|title| !title.title.trim().is_empty())
            .map(|title| (pack::fold(pack::clipped(&title.title)), title))
            .collect();
        sorted.sort_by(|(left, a), (right, b)| {
            (left, &a.context, a.article, &a.fragment, &a.title).cmp(&(
                right,
                &b.context,
                b.article,
                &b.fragment,
                &b.title,
            ))
        });
        // Two spellings that are looked up the same way and lead to the same
        // place are one line, or a list is half repeats.
        sorted.dedup_by(|(left, a), (right, b)| {
            left == right && a.article == b.article && a.fragment == b.fragment
        });
        meta.titles = u32::try_from(sorted.len()).map_err(|_| too_large())?;
        meta.letters = letters(&sorted);

        let mut blocks = Vec::new();
        let mut raw = String::new();
        for (place, (key, title)) in sorted.iter().enumerate() {
            if raw.is_empty() {
                blocks.push(Block {
                    slice: Slice::default(),
                    first: u32::try_from(place).map_err(|_| too_large())?,
                    key: key.clone(),
                });
            }
            title.write(&mut raw);
            if raw.len() >= TITLE_BLOCK || place + 1 == sorted.len() {
                let slice = self.put(&pack::pack(raw.as_bytes()))?;
                if let Some(block) = blocks.last_mut() {
                    block.slice = slice;
                }
                raw.clear();
            }
        }
        Ok(pack::pack(&pack::encode_index(&blocks)))
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if !self.finished {
            // Nothing can be done about a file that will not go, and what
            // went wrong before this has already been said.
            let _ = std::fs::remove_file(&self.unfinished);
        }
    }
}

/// Where each first letter begins, or nothing when there are too many first
/// letters to choose among.
fn letters(sorted: &[(String, Title)]) -> Vec<(String, u32)> {
    let mut out: Vec<(String, u32)> = Vec::new();
    for (place, (key, _)) in sorted.iter().enumerate() {
        let letter = pack::letter(key);
        if out.last().is_some_and(|(last, _)| *last == letter)
            || out.iter().any(|(known, _)| *known == letter)
        {
            continue;
        }
        if out.len() == MAX_LETTERS {
            return Vec::new();
        }
        out.push((letter, u32::try_from(place).unwrap_or(u32::MAX)));
    }
    out
}

fn cannot_write(path: &Path, error: &std::io::Error) -> String {
    format!("{} could not be written: {error}.", path.display())
}

fn too_large() -> String {
    "This has more than 200 MB of text, which is more than the reader keeps. Choose a \
     smaller edition, or send a part of it."
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::Section;

    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("kobo-library-writer-{}-{name}", std::process::id()))
    }

    fn page(html: &str) -> Page {
        Page {
            html: html.to_owned(),
            ..Page::default()
        }
    }

    fn title(article: u32, title: &str) -> Title {
        Title {
            article,
            title: title.to_owned(),
            ..Title::default()
        }
    }

    #[test]
    fn a_pack_reads_back_an_article_at_a_time() {
        let folder = folder("whole");
        let mut writer =
            Writer::create(Kind::Library, &folder, "knots", 2).expect("the folder is writable");
        writer
            .article(1, "Reef knot", &page("<p>b</p>"))
            .expect("it fits");
        writer
            .article(0, "Bowline", &page("<p>a</p>"))
            .expect("it fits");
        let meta = Meta {
            title: "Knots".into(),
            articles: 2,
            ..Meta::default()
        };
        let made = writer
            .finish(
                meta,
                vec![
                    title(1, "Reef knot"),
                    title(0, "bowline"),
                    title(0, "7 knots"),
                    title(1, "reef-knot"),
                ],
                &[],
                2,
                &mut |number| (number == 1).then(|| vec![1, 2, 3]),
            )
            .expect("it is written");
        assert_eq!(made.file, folder.join("knots.pack"));
        assert_eq!((made.entries, made.kind.as_str()), (2, "pack"));

        let bytes = std::fs::read(&made.file).expect("it was written");
        let at = |slice: Slice| {
            &bytes[slice.offset as usize..slice.offset as usize + slice.length as usize]
        };
        let size = u32::try_from(bytes.len()).expect("it is small");
        let header = Header::decode(&bytes, size).expect("it is a pack");
        for (number, wanted) in [(0, ("Bowline", "<p>a</p>")), (1, ("Reef knot", "<p>b</p>"))] {
            let record = Article::decode(at(header.article(number).expect("it exists")))
                .expect("the record is whole");
            let chunk =
                pack::chunk_slice(at(header.chunk(record.chunk).expect("it exists")), &header)
                    .expect("the chunk is inside the file");
            let text = pack::unpack(at(chunk), pack::MAX_CHUNK).expect("it unpacks");
            assert_eq!(record.body(&text), Ok(wanted));
        }
        let index = pack::unpack(at(header.section(Section::Index)), pack::MAX_INDEX)
            .expect("the index unpacks");
        let blocks = pack::decode_index(&index, &header).expect("the index is whole");
        assert_eq!(blocks.len(), 1);
        let list = pack::unpack(at(blocks[0].slice), pack::MAX_TITLE_BLOCK).expect("it unpacks");
        let names: Vec<String> = pack::titles(&list)
            .expect("the titles are whole")
            .into_iter()
            .map(|title| title.title)
            .collect();
        assert_eq!(names, ["7 knots", "bowline", "Reef knot"]);
        let meta = pack::unpack(at(header.section(Section::Meta)), pack::MAX_META)
            .and_then(|text| Meta::decode(&text))
            .expect("the facts are whole");
        assert_eq!(
            meta.letters,
            [
                ("#".to_owned(), 0),
                ("B".to_owned(), 1),
                ("R".to_owned(), 2)
            ]
        );
        let none = pack::picture_slice(at(header.picture(0).expect("it exists")), &header);
        assert_eq!(none.map(|slice| slice.length), Ok(0));
        let some = pack::picture_slice(at(header.picture(1).expect("it exists")), &header)
            .expect("the picture is inside the file");
        assert_eq!(at(some), [1, 2, 3]);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_conversion_that_stops_leaves_no_file_behind() {
        let folder = folder("stopped");
        let writer =
            Writer::create(Kind::Library, &folder, "knots", 1).expect("the folder is writable");
        drop(writer);
        let left = std::fs::read_dir(&folder)
            .expect("the folder is there")
            .count();
        assert_eq!(left, 0);
        let _ = std::fs::remove_dir_all(folder);
    }
}
