//! Turning a folder of web pages into a pack.
//!
//! Made for documentation as its generators leave it on disk. Nothing is
//! fetched: a page, picture or link that is not in the folder is not there.

use crate::clean::{clean, percent_decoded, region, Resolve, Rules};
use crate::from_zim::{has_scheme, joined, licence};
use crate::markup::{tag_name, Attributes, Token, Tokens};
use crate::pack::{one_line, Kind, Meta, Title};
use crate::page::Page;
use crate::tree::{tree, Pages};
use crate::writer::Writer;
use crate::{pictures, Produced};
use kobo_html::decode_entities;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

const MAX_FILES: usize = 60_000;
const MAX_DEPTH: usize = 24;
/// The largest page or picture file read.
const MAX_FILE: u64 = 24 * 1024 * 1024;

/// Pages a generator makes for a browser: an index of every word, a search
/// form, the whole book again on one page.
const NOT_PAGES: &[&str] = &[
    "404",
    "genindex",
    "np-modindex",
    "print",
    "py-modindex",
    "search",
    "toc",
];

/// Folders that hold what pages are made of rather than pages.
const NOT_FOLDERS: &[&str] = &["_modules", "_sources", "_static", "node_modules"];

/// Where a generator leaves its pages, under the folder it was run in.
const OUTPUTS: &[&str] = &[
    "",
    "book",
    "html",
    "_build/html",
    "build/html",
    "site",
    "public",
];

struct Folder {
    root: PathBuf,
    /// Each page's path under the root, in the order of their numbers.
    paths: Vec<String>,
    titles: Vec<String>,
    /// Every path that leads to a page, other names of one included.
    pages: HashMap<String, u32>,
    pictures: BTreeMap<String, PathBuf>,
}

impl Folder {
    fn read(&self, path: &str) -> String {
        read(&self.root.join(path)).unwrap_or_default()
    }
}

/// Converts the folder `input`.
pub(crate) fn convert(input: &Path, out: &Path) -> Result<Produced, String> {
    let root = root(input)?;
    let mut folder = Folder {
        root,
        paths: Vec::new(),
        titles: Vec::new(),
        pages: HashMap::new(),
        pictures: BTreeMap::new(),
    };
    gather(&mut folder)?;
    let front = front(&folder);
    let opening = front.map_or_else(String::new, |front| {
        folder.read(&folder.paths[front as usize])
    });
    let meta = facts(&folder, &opening, input);

    let count = folder.paths.len();
    let mut titles = Vec::new();
    let mut resolver = InFolder {
        folder: &folder,
        base: String::new(),
        pictures: Vec::new(),
        known: HashMap::new(),
    };
    let mut writer = Writer::create(Kind::Manual, out, &stem(&meta.title), count)?;
    for (number, path) in (0u32..).zip(&folder.paths) {
        let source = folder.read(path);
        path.clone_into(&mut resolver.base);
        let mut page = clean(&source, Rules { keep_ids: true }, &mut resolver);
        let title = folder.titles[number as usize].clone();
        page.head(&title);
        name_headings(&page, &source, number, &title, &mut titles);
        writer.article(number, &title, &page)?;
    }
    let wanted = resolver.pictures;
    let outline = read(&folder.root.join("toc.html"));
    let contents = tree(&folder, front, outline.as_deref());
    let meta = Meta {
        articles: u32::try_from(count).unwrap_or(u32::MAX),
        front,
        ..meta
    };
    writer.finish(meta, titles, &contents, wanted.len(), &mut |number| {
        let bytes = bytes(&wanted[number])?;
        pictures::prepared(&bytes)
    })
}

/// The folder that really holds the pages.
fn root(input: &Path) -> Result<PathBuf, String> {
    let given = if input.is_file() {
        match input.parent() {
            Some(folder) if !folder.as_os_str().is_empty() => folder,
            _ => Path::new("."),
        }
    } else {
        input
    };
    if !given.is_dir() {
        return Err(format!("{} is not a folder.", given.display()));
    }
    Ok(OUTPUTS
        .iter()
        .map(|output| given.join(output))
        .find(|folder| folder.join("index.html").is_file())
        .unwrap_or_else(|| given.to_owned()))
}

/// Finds the pages and pictures, and gives each page its number.
fn gather(folder: &mut Folder) -> Result<(), String> {
    let mut files = Vec::new();
    walk(&folder.root, "", 0, &mut files)?;
    files.sort_by_cached_key(|path| by_folder_then_name(path));
    // mdBook writes its first chapter twice, once as the front page, and one
    // of the two is enough.
    let opening = folder.read("index.html");
    let opening = region(&opening).1.trim();
    let mut twin = None;
    let mut moved: Vec<(String, String)> = Vec::new();
    for path in files {
        let extension = path
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp") {
            let file = folder.root.join(&path);
            folder.pictures.insert(path, file);
            continue;
        }
        if path == "index.html" {
            continue;
        }
        let source = folder.read(&path);
        if let Some(to) = moved_to(&source) {
            moved.push((path, to));
            continue;
        }
        let (title, body) = region(&source);
        let number = add(folder, &path, &source, &title);
        if twin.is_none() && !opening.is_empty() && body.trim() == opening {
            twin = number;
        }
    }
    if let Some(number) = twin {
        folder.pages.insert("index.html".to_owned(), number);
    } else {
        let source = folder.read("index.html");
        add(folder, "index.html", &source, &region(&source).0);
    }
    for (path, to) in moved {
        let target = joined(&path, to.split('#').next().unwrap_or_default())
            .into_iter()
            .find_map(|to| folder.pages.get(&to).copied());
        if let Some(number) = target {
            folder.pages.insert(path, number);
        }
    }
    if folder.paths.is_empty() {
        return Err(
            "There are no HTML pages in this folder. Build the documentation first, \
             then send the folder it was built in."
                .to_owned(),
        );
    }
    Ok(())
}

fn add(folder: &mut Folder, path: &str, source: &str, title: &str) -> Option<u32> {
    let page = clean(source, Rules::default(), &mut Nowhere);
    if page.letters == 0 {
        return None;
    }
    let number = u32::try_from(folder.paths.len()).ok()?;
    let heading = page
        .headings
        .iter()
        .find(|heading| heading.level == 1)
        .map(|heading| heading.text.clone());
    let name = path.rsplit('/').next().unwrap_or(path);
    let title = heading
        .or_else(|| Some(page_title(title).to_owned()))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| {
            name.split('.')
                .next()
                .unwrap_or(name)
                .replace(['_', '-'], " ")
        });
    folder.paths.push(path.to_owned());
    folder.titles.push(title);
    folder.pages.insert(path.to_owned(), number);
    Some(number)
}

/// Files before folders, so that a folder's own page comes before the pages
/// under it, and an index before the pages beside it.
fn by_folder_then_name(path: &str) -> (String, bool, String) {
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    (
        folder.to_lowercase(),
        !name.starts_with("index."),
        name.to_lowercase(),
    )
}

fn walk(root: &Path, under: &str, depth: usize, out: &mut Vec<String>) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Ok(());
    }
    let folder = root.join(under);
    let entries = std::fs::read_dir(&folder)
        .map_err(|error| format!("{} could not be read: {error}.", folder.display()))?;
    for entry in entries.flatten() {
        // A link to somewhere else is not followed: it may lead back here,
        // or out of the folder that was asked for.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let path = if under.is_empty() {
            name.clone()
        } else {
            format!("{under}/{name}")
        };
        if kind.is_dir() {
            if !NOT_FOLDERS.contains(&name.as_str()) {
                walk(root, &path, depth + 1, out)?;
            }
        } else if kind.is_file() && is_wanted(&name) {
            if out.len() >= MAX_FILES {
                return Err(
                    "This folder has too many files for one manual. Send a part of it.".to_owned(),
                );
            }
            out.push(path);
        }
    }
    Ok(())
}

fn is_wanted(name: &str) -> bool {
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    match extension.to_ascii_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" => true,
        "html" | "htm" | "xhtml" => !NOT_PAGES.contains(&stem) && !stem.starts_with("genindex-"),
        _ => false,
    }
}

fn bytes(path: &Path) -> Option<Vec<u8>> {
    let size = std::fs::metadata(path).ok()?.len();
    (size <= MAX_FILE)
        .then(|| std::fs::read(path).ok())
        .flatten()
}

fn read(path: &Path) -> Option<String> {
    bytes(path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// Where a page that only sends its reader elsewhere sends them.
fn moved_to(source: &str) -> Option<String> {
    if source.len() > 4096 || !source.contains("http-equiv") {
        return None;
    }
    Tokens::new(source).find_map(|token| {
        let Token::Open(inside) = token else {
            return None;
        };
        let attributes = Attributes::read(inside);
        let refresh = attributes
            .get("http-equiv")
            .is_some_and(|kind| kind.eq_ignore_ascii_case("refresh"));
        if tag_name(inside) != "meta" || !refresh {
            return None;
        }
        let (_, to) = attributes.get("content")?.split_once('=')?;
        Some(to.trim().trim_matches(['"', '\'']).to_owned())
    })
}

/// The page the manual opens on.
fn front(folder: &Folder) -> Option<u32> {
    folder
        .pages
        .get("index.html")
        .copied()
        .or_else(|| (!folder.paths.is_empty()).then_some(0))
}

/// What the first page says about the whole manual.
fn facts(folder: &Folder, opening: &str, input: &Path) -> Meta {
    let mut meta = Meta::default();
    let mut tokens = Tokens::new(opening);
    let mut name = String::new();
    while let Some(token) = tokens.next() {
        let Token::Open(inside) = token else { continue };
        let tag = tag_name(inside);
        let attributes = Attributes::read(inside);
        match tag.as_str() {
            "html" => {
                if let Some(language) = attributes.get("lang") {
                    language.clone_into(&mut meta.language);
                }
            }
            "meta" => {
                let said = attributes.get("content").map(one_line).unwrap_or_default();
                match attributes.get("name") {
                    Some("author") => meta.creator = said,
                    Some("description") => meta.description = said,
                    _ => {}
                }
            }
            // The name of the book, in the bar over every page of an mdBook.
            "h1" if attributes.has_class(&["menu-title"]) => {
                if let Some(Token::Text(text)) = tokens.next() {
                    name = one_line(&decode_entities(text));
                }
            }
            _ => {}
        }
    }
    let title = region(opening).0;
    meta.title = [name, book_title(&title).to_owned()]
        .into_iter()
        .chain(folder.titles.first().cloned())
        .chain(
            input
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
        )
        .find(|title| !title.is_empty())
        .unwrap_or_else(|| "Manual".to_owned());
    meta.licence = licence(opening).unwrap_or_default();
    meta
}

/// Generators title a page with its own name and then the book's.
fn split_title(title: &str) -> (&str, &str) {
    for between in [" \u{2014} ", " \u{2013} ", " | ", " - "] {
        if let Some((page, book)) = title.rsplit_once(between) {
            return (page.trim(), book.trim());
        }
    }
    (title.trim(), "")
}

fn page_title(title: &str) -> &str {
    split_title(title).0
}

fn book_title(title: &str) -> &str {
    let (page, book) = split_title(title);
    if book.is_empty() {
        page
    } else {
        book
    }
}

/// A file name made of a title.
fn stem(title: &str) -> String {
    let folded = crate::pack::fold(title);
    let mut out: String = folded
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '-'
            }
        })
        .take(60)
        .collect();
    while out.contains("--") {
        out = out.replace("--", "-");
    }
    let out = out.trim_matches('-');
    if out.is_empty() {
        "manual".to_owned()
    } else {
        out.to_owned()
    }
}

/// Lists a page, its headings, and the functions and settings it describes,
/// so that each can be looked up.
fn name_headings(page: &Page, source: &str, number: u32, title: &str, titles: &mut Vec<Title>) {
    titles.push(Title {
        article: number,
        title: title.to_owned(),
        ..Title::default()
    });
    let mut add = |fragment: &str, text: &str| {
        titles.push(Title {
            article: number,
            fragment: fragment.to_owned(),
            context: title.to_owned(),
            title: text.to_owned(),
        });
    };
    for heading in &page.headings {
        if heading.level > 1 && heading.level < 5 {
            add(&heading.id, &heading.text);
        }
    }
    for token in Tokens::new(region(source).1) {
        let Token::Open(inside) = token else { continue };
        if tag_name(inside) != "dt" {
            continue;
        }
        let attributes = Attributes::read(inside);
        if attributes.has_class(&["sig"]) {
            if let Some(id) = attributes.get("id") {
                add(id, id);
            }
        }
    }
}

/// Keeps nothing, for the first look at a page.
struct Nowhere;

impl Resolve for Nowhere {
    fn link(&mut self, _href: &str) -> Option<String> {
        None
    }

    fn picture(&mut self, _source: &str) -> Option<String> {
        None
    }
}

/// Resolves the links of the page being cleaned to other files.
struct InFolder<'a> {
    folder: &'a Folder,
    base: String,
    pictures: Vec<PathBuf>,
    known: HashMap<String, usize>,
}

impl Pages for Folder {
    fn page(&self, base: &str, address: &str) -> Option<(u32, String)> {
        let (address, fragment) = address.split_once('#').unwrap_or((address, ""));
        let number = if address.is_empty() {
            *self.pages.get(base)?
        } else {
            // A folder's address stands for the page inside it.
            let paths = joined(base, address);
            paths
                .iter()
                .find_map(|path| self.pages.get(path))
                .or_else(|| {
                    paths
                        .iter()
                        .find_map(|path| self.pages.get(&format!("{path}/index.html")))
                })
                .copied()
                .or_else(|| {
                    (address.ends_with('/') && paths.is_empty())
                        .then(|| self.pages.get("index.html").copied())
                        .flatten()
                })?
        };
        Some((number, percent_decoded(fragment)))
    }

    fn path(&self, page: u32) -> &str {
        &self.paths[page as usize]
    }

    fn title(&self, page: u32) -> &str {
        &self.titles[page as usize]
    }

    fn source(&self, page: u32) -> String {
        self.read(&self.paths[page as usize])
    }

    fn count(&self) -> u32 {
        u32::try_from(self.paths.len()).unwrap_or(u32::MAX)
    }
}

impl Resolve for InFolder<'_> {
    fn link(&mut self, href: &str) -> Option<String> {
        if has_scheme(href) || href.starts_with("//") {
            // A site outside the manual is opened by the reader's browser,
            // when the owner has it and is online.
            let web = href.starts_with("https://") || href.starts_with("http://");
            return web.then(|| href.to_owned());
        }
        let (number, fragment) = self.folder.page(&self.base, href)?;
        Some(if fragment.is_empty() {
            format!("@{number}")
        } else {
            format!("@{number}#{fragment}")
        })
    }

    fn picture(&mut self, source: &str) -> Option<String> {
        let (path, file) = joined(&self.base, source)
            .into_iter()
            .find_map(|path| self.folder.pictures.get(&path).map(|file| (path, file)))?;
        if let Some(number) = self.known.get(&path) {
            return Some(format!("@{number}"));
        }
        // Looked at now, because a page has to know whether to leave room.
        let start = bytes(file)?;
        if !pictures::is_picture(&start) {
            return None;
        }
        let number = self.pictures.len();
        self.pictures.push(file.clone());
        self.known.insert(path, number);
        Some(format!("@{number}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::{self, Header, Section, Slice};

    fn build(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("kobo-library-folder-{}-{name}", std::process::id()));
        for (path, words) in files {
            let file = root.join(path);
            if let Some(folder) = file.parent() {
                std::fs::create_dir_all(folder).expect("the temporary folder is writable");
            }
            std::fs::write(file, words).expect("the temporary folder is writable");
        }
        root
    }

    fn part(bytes: &[u8], section: Section) -> String {
        let size = u32::try_from(bytes.len()).expect("it is small");
        let header = Header::decode(bytes, size).expect("it is a pack");
        let slice: Slice = header.section(section);
        let packed = &bytes[slice.offset as usize..(slice.offset + slice.length) as usize];
        pack::unpack(packed, pack::MAX_CONTENTS).expect("the part unpacks")
    }

    #[test]
    fn an_mdbook_folder_becomes_a_manual_with_its_contents() {
        let chapter = "<html lang=\"en\"><head><title>Start - The Book</title></head><body>\
            <h1 class=\"menu-title\">The Book</h1><main><h1 id=\"start\">Start</h1>\
            <h2 id=\"run\">Running it</h2><p>See <a href=\"more.html#last\">more</a> or \
            <a href=\"https://example.org/\">the site</a>.</p></main></body></html>";
        let root = build(
            "mdbook",
            &[
                ("book/index.html", chapter),
                ("book/start.html", chapter),
                (
                    "book/more.html",
                    "<main><h1>More</h1><h3 id=\"last\">Last</h3></main>",
                ),
                ("book/print.html", chapter),
                (
                    "book/toc.html",
                    "<ol class=\"chapter\"><li><a href=\"start.html\">Start</a></li>\
                     <li><a href=\"more.html\">More</a></li></ol>",
                ),
                (
                    "book/old.html",
                    "<meta http-equiv=\"refresh\" content=\"0; URL=more.html\">",
                ),
            ],
        );
        let made = convert(&root, &root.join("out")).expect("the folder converts");
        assert_eq!(made.title, "The Book");
        assert_eq!(
            made.entries, 2,
            "the copies and the page that moved are not pages"
        );
        assert_eq!(
            made.file.file_name().and_then(|name| name.to_str()),
            Some("the-book.manual")
        );
        let bytes = std::fs::read(&made.file).expect("it was written");
        let contents = pack::decode_contents(&part(&bytes, Section::Contents))
            .expect("the contents are whole");
        let titles: Vec<_> = contents.iter().map(|entry| entry.title.as_str()).collect();
        assert_eq!(titles, ["Start", "More"]);
        let meta = Meta::decode(&part(&bytes, Section::Meta)).expect("the facts are whole");
        assert_eq!((meta.articles, meta.titles), (2, 4));
        assert_eq!(meta.language, "en");
        assert_eq!(meta.front, contents[0].article);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_folder_without_pages_says_what_to_do() {
        let root = build("empty", &[("readme.txt", "words")]);
        let error = convert(&root, &root).expect_err("there is nothing to convert");
        assert!(error.contains("Build the documentation first"), "{error}");
        assert!(convert(&root.join("nowhere"), &root).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn titles_are_told_apart_from_the_name_of_the_book() {
        assert_eq!(
            page_title("Lists \u{2014} Tools 2.1 documentation"),
            "Lists"
        );
        assert_eq!(
            book_title("Lists \u{2014} Tools 2.1 documentation"),
            "Tools 2.1 documentation"
        );
        assert_eq!(book_title("Only one"), "Only one");
        assert_eq!(
            stem("The \u{201c}C\u{201d} Book, 2nd ed."),
            "the-c-book-2nd-ed"
        );
        assert_eq!(stem("\u{672c}"), "manual");
    }
}
