//! Turning a ZIM file into a pack.

use crate::clean::{clean, percent_decoded, Resolve, Rules};
use crate::markup::{tag_name, Attributes, Token, Tokens};
use crate::pack::{self, one_line, Kind, Meta, Title};
use crate::writer::Writer;
use crate::zim::{Cluster, Entry, Place, Zim};
use crate::{pictures, Produced};
use std::collections::HashMap;
use std::path::Path;

/// How many redirects are followed before they are taken for a circle.
const MAX_HOPS: usize = 8;
/// The largest picture file read.
const MAX_PICTURE: usize = 24 * 1024 * 1024;
/// Where newer files list the entries that are articles.
const LISTING: &str = "listing/titleOrdered/v1";

/// What the first look through a file finds.
#[derive(Default)]
struct Found {
    /// Every page, picture and redirect, by the path a link names it by.
    paths: HashMap<String, u32>,
    /// Every page: its entry, where it is stored, and its title.
    pages: Vec<(u32, u32, u32, String)>,
    /// Every other name of something: its entry and its title.
    names: Vec<(u32, String)>,
    /// Facts the file gives about itself, by their names.
    facts: HashMap<String, u32>,
    listing: Option<u32>,
}

/// Converts `input`, telling `say` how many of how many articles are done.
pub(crate) fn convert(
    input: &Path,
    out: &Path,
    say: &mut dyn FnMut(usize, usize),
) -> Result<Produced, String> {
    let mut zim = Zim::open(input)?;
    let mut found = look_through(&mut zim)?;
    keep_listed(&mut zim, &mut found)?;
    if found.pages.is_empty() {
        return Err("This ZIM file has no articles to read. It may hold only videos.".to_owned());
    }
    // In the order they are stored, so that each cluster is unpacked once.
    found
        .pages
        .sort_by_key(|(_, cluster, blob, _)| (*cluster, *blob));
    let numbers: HashMap<u32, u32> = (0u32..)
        .zip(&found.pages)
        .map(|(number, (entry, ..))| (*entry, number))
        .collect();

    let stem = input.file_stem().map_or_else(
        || "library".to_owned(),
        |stem| stem.to_string_lossy().into_owned(),
    );
    let mut meta = facts(&mut zim, &found, &stem);
    let mut writer = Writer::create(Kind::Library, out, &stem, found.pages.len())?;
    let mut titles = Vec::with_capacity(found.pages.len() + found.names.len());
    let mut resolver = InZim {
        one_namespace: zim.one_namespace(),
        base: String::new(),
        paths: &found.paths,
        numbers: &numbers,
        zim: &mut zim,
        pictures: Vec::new(),
        known: HashMap::new(),
    };
    let mut cluster: Option<(u32, Cluster)> = None;
    let mut unread = 0usize;
    for (number, (entry, at, blob, title)) in (0u32..).zip(&found.pages) {
        say(number as usize, found.pages.len());
        if cluster.as_ref().is_none_or(|(held, _)| held != at) {
            cluster = resolver.zim.cluster(*at).ok().map(|cluster| (*at, cluster));
        }
        let bytes = cluster
            .as_ref()
            .and_then(|(_, cluster)| cluster.blob(*blob));
        let source = bytes.map_or_else(String::new, |bytes| {
            String::from_utf8_lossy(bytes).into_owned()
        });
        unread += usize::from(bytes.is_none());
        resolver.base = resolver.full_path(*entry)?;
        if meta.licence.is_empty() {
            meta.licence = licence(&source).unwrap_or_default();
        }
        let mut page = clean(&source, Rules::default(), &mut resolver);
        let title = [title, &page.title]
            .into_iter()
            .find(|title| !title.is_empty())
            .map_or_else(|| "Untitled".to_owned(), Clone::clone);
        if page.html.is_empty() {
            page.html
                .push_str("<p>There is nothing to read in this article.</p>");
        }
        page.head(&title);
        writer.article(number, &title, &page)?;
        titles.push(Title {
            article: number,
            title,
            ..Title::default()
        });
    }
    say(found.pages.len(), found.pages.len());
    if unread > found.pages.len() / 10 {
        return Err("Much of this ZIM file could not be read. Download it again.".to_owned());
    }

    let wanted = std::mem::take(&mut resolver.pictures);
    other_names(&mut zim, &found, &numbers, &mut titles)?;
    meta.articles = u32::try_from(found.pages.len()).unwrap_or(u32::MAX);
    meta.front = front(&mut zim, &found, &numbers);
    let mut held: Option<(u32, Cluster)> = None;
    writer.finish(meta, titles, &[], wanted.len(), &mut |number| {
        let Place::Blob { cluster, blob } = zim.entry(wanted[number]).ok()?.place else {
            return None;
        };
        if held.as_ref().is_none_or(|(known, _)| *known != cluster) {
            held = Some((cluster, zim.cluster(cluster).ok()?));
        }
        let bytes = held.as_ref()?.1.blob(blob)?;
        (bytes.len() <= MAX_PICTURE)
            .then(|| pictures::prepared(bytes))
            .flatten()
    })
}

/// Reads every entry once and remembers the ones that matter.
fn look_through(zim: &mut Zim) -> Result<Found, String> {
    let mut found = Found::default();
    let one = zim.one_namespace();
    for index in 0..zim.len() {
        let entry = zim.entry(index)?;
        let content = if one {
            entry.namespace == 'C'
        } else {
            matches!(entry.namespace, 'A' | 'I' | 'J' | '-')
        };
        match (entry.namespace, entry.place) {
            ('M', Place::Blob { .. }) => {
                found.facts.insert(entry.path, index);
                continue;
            }
            ('X', _) if entry.path == LISTING => {
                found.listing = Some(index);
                continue;
            }
            _ if !content => continue,
            _ => {}
        }
        let kind = zim.mime(&entry).to_owned();
        let page = (kind.starts_with("text/html") || kind.contains("xhtml"))
            && (one || entry.namespace == 'A');
        let inner = entry.path.starts_with('_') || entry.path.starts_with('-');
        match entry.place {
            Place::Blob { cluster, blob } if page && !inner => {
                let title = title_of(&entry);
                found.pages.push((index, cluster, blob, title));
            }
            Place::Redirect(_) if !inner && (one || entry.namespace == 'A') => {
                found.names.push((index, title_of(&entry)));
            }
            Place::Blob { .. } if kind.starts_with("image/") && !kind.contains("svg") => {}
            _ => continue,
        }
        let path = if one {
            entry.path
        } else {
            format!("{}/{}", entry.namespace, entry.path)
        };
        found.paths.insert(path, index);
    }
    Ok(found)
}

/// A title that is only the path again is written for a machine.
fn title_of(entry: &Entry) -> String {
    let title = one_line(&entry.title);
    if title == entry.path {
        let name = title.trim_end_matches(".html").trim_end_matches(".htm");
        return name.replace('_', " ");
    }
    title
}

/// Leaves out the pages a file does not list as articles, when it has a list.
fn keep_listed(zim: &mut Zim, found: &mut Found) -> Result<(), String> {
    let Some(listing) = found.listing else {
        return Ok(());
    };
    let bytes = blob_of(zim, listing)?;
    let mut listed: Vec<u32> = (0..bytes.len() / 4)
        .filter_map(|at| pack::number(&bytes, at * 4))
        .collect();
    listed.sort_unstable();
    let kept = found
        .pages
        .iter()
        .filter(|(entry, ..)| listed.binary_search(entry).is_ok())
        .count();
    if kept > 0 {
        found
            .pages
            .retain(|(entry, ..)| listed.binary_search(entry).is_ok());
    }
    Ok(())
}

fn blob_of(zim: &mut Zim, index: u32) -> Result<Vec<u8>, String> {
    let index = followed(zim, index).ok_or("This ZIM file is damaged. Download it again.")?;
    match zim.entry(index)?.place {
        Place::Blob { cluster, blob } => Ok(zim
            .cluster(cluster)?
            .blob(blob)
            .unwrap_or_default()
            .to_vec()),
        Place::Redirect(_) | Place::Nothing => Ok(Vec::new()),
    }
}

/// The entry a run of redirects ends at.
fn followed(zim: &mut Zim, mut index: u32) -> Option<u32> {
    for _ in 0..MAX_HOPS {
        match zim.entry(index).ok()?.place {
            Place::Redirect(to) => index = to,
            Place::Blob { .. } => return Some(index),
            Place::Nothing => return None,
        }
    }
    None
}

/// Gathers what the file says about itself.
fn facts(zim: &mut Zim, found: &Found, stem: &str) -> Meta {
    let mut fact = |name: &str| {
        found
            .facts
            .get(name)
            .and_then(|index| blob_of(zim, *index).ok())
            .map(|bytes| one_line(&String::from_utf8_lossy(&bytes)))
            .unwrap_or_default()
    };
    let title = fact("Title");
    Meta {
        title: if title.is_empty() {
            stem.replace('_', " ")
        } else {
            title
        },
        language: fact("Language"),
        date: fact("Date"),
        creator: fact("Creator"),
        publisher: fact("Publisher"),
        licence: fact("License"),
        source: fact("Source"),
        description: fact("Description"),
        ..Meta::default()
    }
}

/// The licence a page says its words are under, from its link to it.
///
/// Encyclopedias say this at the foot of each page, which is cut away with
/// the rest of the furniture, so it is taken down here and shown once.
pub(crate) fn licence(page: &str) -> Option<String> {
    const PLACE: &str = "creativecommons.org/";
    let from = page.find(PLACE)? + PLACE.len();
    let mut parts = page[from..].split(['/', '"', '\'', '#', '?']);
    let kind = parts.next()?;
    let code = parts.next()?;
    let version = parts
        .next()
        .filter(|version| version.starts_with(|first: char| first.is_ascii_digit()))
        .unwrap_or_default();
    let name = match (kind, code) {
        ("publicdomain", "zero") => "CC0".to_owned(),
        ("licenses", "by" | "by-sa" | "by-nc" | "by-nd" | "by-nc-sa" | "by-nc-nd") => {
            format!("CC {}", code.to_ascii_uppercase())
        }
        _ => return None,
    };
    Some(one_line(&format!("{name} {version}")))
}

/// Adds the other names articles are known by, each showing the article it
/// leads to.
fn other_names(
    zim: &mut Zim,
    found: &Found,
    numbers: &HashMap<u32, u32>,
    titles: &mut Vec<Title>,
) -> Result<(), String> {
    for (entry, name) in &found.names {
        let Some(article) = followed(zim, *entry).and_then(|to| numbers.get(&to)) else {
            continue;
        };
        let context = titles
            .get(*article as usize)
            .map(|title| title.title.clone())
            .ok_or("This ZIM file is damaged. Download it again.")?;
        // A name that differs only in its capitals or its accents finds the
        // article already.
        if pack::fold(name) != pack::fold(&context) {
            titles.push(Title {
                article: *article,
                context,
                title: name.clone(),
                ..Title::default()
            });
        }
    }
    Ok(())
}

/// The article the file opens on, unless it is only a wall of pictures.
fn front(zim: &mut Zim, found: &Found, numbers: &HashMap<u32, u32>) -> Option<u32> {
    let main = zim.main().and_then(|main| followed(zim, main))?;
    let number = *numbers.get(&main)?;
    let source = blob_of(zim, main).ok()?;
    let source = String::from_utf8_lossy(&source);
    let wall = Tokens::new(&source).any(|token| match token {
        Token::Open(inside) if tag_name(inside) == "body" => {
            Attributes::read(inside).has_class(&["page-list-home"])
        }
        _ => false,
    });
    (!wall && found.pages.len() > 1).then_some(number)
}

/// Resolves the links of the page being cleaned to other parts of the file.
struct InZim<'a> {
    one_namespace: bool,
    /// The path of the page being cleaned.
    base: String,
    paths: &'a HashMap<String, u32>,
    numbers: &'a HashMap<u32, u32>,
    zim: &'a mut Zim,
    /// The entry of each picture to keep, in the order pages ask for them.
    pictures: Vec<u32>,
    known: HashMap<u32, usize>,
}

impl InZim<'_> {
    fn full_path(&mut self, entry: u32) -> Result<String, String> {
        let entry = self.zim.entry(entry)?;
        Ok(if self.one_namespace {
            entry.path
        } else {
            format!("{}/{}", entry.namespace, entry.path)
        })
    }

    fn entry(&mut self, address: &str) -> Option<u32> {
        let index = joined(&self.base, address)
            .into_iter()
            .find_map(|path| self.paths.get(&path).copied())?;
        followed(self.zim, index)
    }
}

impl Resolve for InZim<'_> {
    fn link(&mut self, href: &str) -> Option<String> {
        let (address, fragment) = href.split_once('#').unwrap_or((href, ""));
        let fragment = percent_decoded(fragment);
        let entry = if address.is_empty() {
            if fragment.is_empty() {
                return None;
            }
            *self.paths.get(&self.base)?
        } else {
            self.entry(address)?
        };
        let number = self.numbers.get(&entry)?;
        Some(if fragment.is_empty() {
            format!("@{number}")
        } else {
            format!("@{number}#{fragment}")
        })
    }

    fn picture(&mut self, source: &str) -> Option<String> {
        let entry = self.entry(source)?;
        if self.numbers.contains_key(&entry) {
            return None;
        }
        let next = self.pictures.len();
        let number = *self.known.entry(entry).or_insert(next);
        if number == next {
            self.pictures.push(entry);
        }
        Some(format!("@{number}"))
    }
}

/// The paths an address on the page at `base` could mean, likeliest first.
///
/// A question mark belongs to the name when the file has such a name, and
/// begins a query when it does not.
pub(crate) fn joined(base: &str, address: &str) -> Vec<String> {
    if address.starts_with("//") || has_scheme(address) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let unasked = address.split('?').next().unwrap_or_default();
    for address in [address, unasked] {
        let mut parts: Vec<&str> = if address.starts_with('/') {
            Vec::new()
        } else {
            base.split('/').collect()
        };
        parts.pop();
        let decoded = percent_decoded(address);
        for part in decoded.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                _ => parts.push(part),
            }
        }
        let path = parts.join("/");
        if !path.is_empty() && !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

/// Whether an address names a way of reaching it, as `mailto:` does.
pub(crate) fn has_scheme(address: &str) -> bool {
    address.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme.starts_with(|first: char| first.is_ascii_alphabetic())
            && matches!(
                scheme.to_ascii_lowercase().as_str(),
                "http"
                    | "https"
                    | "ftp"
                    | "mailto"
                    | "tel"
                    | "javascript"
                    | "data"
                    | "geo"
                    | "irc"
                    | "news"
                    | "file"
                    | "blob"
            )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::{Article, Header, Section, Slice};
    use crate::zim::fixture::{on_disk, zim, Item, Packing, HTML, LISTING as LIST, PNG, TEXT};

    fn picture() -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(80, 60, image::Rgb([20, 20, 20]))
            .write_to(&mut out, image::ImageFormat::Png)
            .expect("memory is writable");
        out.into_inner()
    }

    /// Opens a pack that was just made, and the text of one of its articles.
    fn article(bytes: &[u8], number: u32) -> (String, String) {
        let at = |slice: Slice| {
            &bytes[slice.offset as usize..slice.offset as usize + slice.length as usize]
        };
        let size = u32::try_from(bytes.len()).expect("it is small");
        let header = Header::decode(bytes, size).expect("it is a pack");
        let record = Article::decode(at(header.article(number).expect("it exists")))
            .expect("the record is whole");
        let chunk = pack::chunk_slice(at(header.chunk(record.chunk).expect("it exists")), &header)
            .expect("the chunk is inside the file");
        let text = pack::unpack(at(chunk), pack::MAX_CHUNK).expect("it unpacks");
        let (title, html) = record.body(&text).expect("the article is inside the chunk");
        (title.to_owned(), html.to_owned())
    }

    fn meta(bytes: &[u8]) -> Meta {
        let size = u32::try_from(bytes.len()).expect("it is small");
        let header = Header::decode(bytes, size).expect("it is a pack");
        let slice = header.section(Section::Meta);
        let part = &bytes[slice.offset as usize..(slice.offset + slice.length) as usize];
        pack::unpack(part, pack::MAX_META)
            .and_then(|text| Meta::decode(&text))
            .expect("the facts are whole")
    }

    fn titles(bytes: &[u8]) -> Vec<Title> {
        let size = u32::try_from(bytes.len()).expect("it is small");
        let header = Header::decode(bytes, size).expect("it is a pack");
        let at = |slice: Slice| {
            &bytes[slice.offset as usize..slice.offset as usize + slice.length as usize]
        };
        let index = pack::unpack(at(header.section(Section::Index)), pack::MAX_INDEX)
            .expect("the index unpacks");
        pack::decode_index(&index, &header)
            .expect("the index is whole")
            .into_iter()
            .flat_map(|block| {
                let text = pack::unpack(at(block.slice), pack::MAX_TITLE_BLOCK)
                    .expect("the block unpacks");
                pack::titles(&text).expect("the titles are whole")
            })
            .collect()
    }

    #[test]
    fn an_encyclopedia_keeps_its_articles_its_links_and_its_other_names() {
        let bowline = b"<html><body><div id=\"mw-content-text\"><p>See the \
            <a href=\"./Reef_knot#Use\">reef knot</a>, <a href=\"King\">itself</a> and \
            <a href=\"Nowhere\">nowhere</a>.</p><img src=\"./_assets_/a.png\"></div>\
            <div class=\"zim-footer\"><a href=\"https://creativecommons.org/licenses/by-sa/4.0/\">\
            licence</a></div></body></html>";
        let mut listing = Vec::new();
        for entry in [0u32, 1, 2] {
            listing.extend_from_slice(&entry.to_le_bytes());
        }
        let items = [
            Item::Page('C', "Bowline", "Bowline", HTML, bowline.to_vec()),
            Item::Redirect('C', "King", "King of knots", 0),
            Item::Page(
                'C',
                "Reef_knot",
                "Reef knot",
                HTML,
                b"<body><p>Flat.</p></body>".to_vec(),
            ),
            Item::Page('C', "_assets_/a.png", "", PNG, picture()),
            Item::Page('C', "frame", "", HTML, b"<p>not an article</p>".to_vec()),
            Item::Page('M', "Title", "", TEXT, b"Knots".to_vec()),
            Item::Page('X', "listing/titleOrdered/v1", "", LIST, listing),
        ];
        let input = on_disk("convert.zim", &zim(1, 0, Packing::Zstd, &items));
        let out = input.with_file_name("convert-out.pack");
        let mut said = Vec::new();
        let made = convert(&input, &out, &mut |done, of| said.push((done, of)))
            .expect("the file converts");
        assert_eq!(said, [(0, 2), (1, 2), (2, 2)]);
        assert_eq!(made.file, out);
        assert_eq!((made.title.as_str(), made.entries), ("Knots", 2));

        let bytes = std::fs::read(&out).expect("it was written");
        let (title, html) = article(&bytes, 0);
        assert_eq!(title, "Bowline");
        assert_eq!(
            html,
            "<h1>Bowline</h1><p>See the <a href=\"@1#Use\">reef knot</a>, \
             <a href=\"@0\">itself</a> and nowhere.</p><img src=\"@0\" alt=\"\">"
        );
        let meta = meta(&bytes);
        assert_eq!(meta.licence, "CC BY-SA 4.0");
        assert_eq!(meta.front, Some(0));
        assert_eq!((meta.articles, meta.titles), (2, 3));
        let names: Vec<_> = titles(&bytes)
            .into_iter()
            .map(|title| (title.article, title.title, title.context))
            .collect();
        assert_eq!(
            names,
            [
                (0, "Bowline".to_owned(), String::new()),
                (0, "King of knots".to_owned(), "Bowline".to_owned()),
                (1, "Reef knot".to_owned(), String::new()),
            ]
        );
        let size = u32::try_from(bytes.len()).expect("it is small");
        let header = Header::decode(&bytes, size).expect("it is a pack");
        assert_eq!(header.pictures(), 1);
        let record = header.picture(0).expect("it exists");
        let slice = pack::picture_slice(&bytes[record.offset as usize..], &header)
            .expect("the picture is inside the file");
        assert!(pictures::is_picture(&bytes[slice.offset as usize..]));
    }

    #[test]
    fn a_file_from_before_the_namespaces_were_joined_converts_the_same_way() {
        let items = [
            Item::Page(
                'A',
                "Bowline.html",
                "Bowline",
                HTML,
                b"<body><p>A <a href=\"Reef.html\">knot</a></p>\
                  <img src=\"../I/a.png\"></body>"
                    .to_vec(),
            ),
            Item::Page(
                'A',
                "Reef.html",
                "Reef",
                HTML,
                b"<body><p>Flat</p></body>".to_vec(),
            ),
            Item::Page('I', "a.png", "", PNG, picture()),
        ];
        let input = on_disk("old.zim", &zim(0, 1, Packing::Xz, &items));
        let out = input.with_file_name("old-out.pack");
        let made = convert(&input, &out, &mut |_, _| {}).expect("the file converts");
        assert_eq!(made.title, "old", "a file with no title goes by its name");
        let bytes = std::fs::read(&out).expect("it was written");
        assert_eq!(
            article(&bytes, 0).1,
            "<h1>Bowline</h1><p>A <a href=\"@1\">knot</a></p><img src=\"@0\" alt=\"\">"
        );
        assert_eq!(meta(&bytes).front, Some(1));
    }

    #[test]
    fn a_file_with_nothing_to_read_says_so() {
        let items = [Item::Page('C', "a.png", "", PNG, picture())];
        let input = on_disk("none.zim", &zim(1, 0, Packing::Plain, &items));
        let out = input.with_file_name("none-out.pack");
        assert!(
            convert(&input, &out, &mut |_, _| {}).is_err_and(|error| error.contains("no articles"))
        );
        assert!(!out.exists());
    }

    #[test]
    fn addresses_are_read_from_where_they_are_written() {
        assert_eq!(joined("A/b", "./c%20d"), ["A/c d"]);
        assert_eq!(joined("Over/under", "../Knot"), ["Knot"]);
        assert_eq!(joined("a", "What?"), ["What?", "What"]);
        assert_eq!(joined("x/y", "/z"), ["z"]);
        assert!(joined("a", "https://example.org/b").is_empty());
        assert!(joined("a", "mailto:somebody").is_empty());
        assert_eq!(joined("a", "Knot: a book"), ["Knot: a book"]);
    }

    #[test]
    fn a_licence_is_read_from_the_link_to_it() {
        assert_eq!(
            licence("<a href=\"https://creativecommons.org/licenses/by-sa/4.0/deed.en\">x</a>"),
            Some("CC BY-SA 4.0".to_owned())
        );
        assert_eq!(
            licence("//creativecommons.org/publicdomain/zero/1.0/"),
            Some("CC0 1.0".to_owned())
        );
        assert_eq!(licence("creativecommons.org/about"), None);
        assert_eq!(licence("no licence"), None);
    }
}
