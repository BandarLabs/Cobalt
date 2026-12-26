//! An encyclopedia article turned into a chapter.
//!
//! The page the encyclopedia serves is made for a browser: reference marks
//! every few words, a box of facts down the side, tables of navigation at the
//! foot and links on every other noun. What is kept is the writing (headings,
//! paragraphs, quotations and lists) and the pictures with their captions.

use kobo_doc::{Block as Set, Contents, Document};
use kobo_html::{attribute, decode_entities, element_name};
use kobo_json::{ObjectBuilder, Value};
use kobo_sdk::clock::Date;
use std::fmt::Write as _;

use crate::days::{read_date, spoken};

/// Words a minute the length of an article is worked out at. People reading
/// for themselves are usually measured between 200 and 260.
const WORDS_A_MINUTE: u32 = 230;

/// Pictures one article is set with, besides the one that opens it. Each is
/// fetched and kept, and a gallery is not what somebody came to read.
pub const MOST_FIGURES: usize = 10;

/// What a block of the article is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// A heading, by its level: 2 for a section, 3 and 4 under it.
    Heading(u8),
    Paragraph,
    Quote,
    Item,
    /// A picture, by its number among the article's pictures.
    Figure(usize),
}

/// One block. `html` holds words and emphasis and nothing else.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Block {
    pub kind: Kind,
    pub html: String,
}

/// A picture, who made it, and on what terms it may be shown.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Figure {
    /// The name of its file, without the `File:` in front.
    pub file: String,
    pub caption: String,
    /// "Eric Kilby, CC BY-SA 2.0". Nothing until the terms are known, and a
    /// picture whose terms are not known is not shown.
    pub credit: String,
    /// The shelf file it is kept in, once it is.
    pub kept: Option<String>,
}

/// One day's article.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Article {
    pub date: Date,
    pub title: String,
    /// The one line the encyclopedia describes it with.
    pub description: String,
    pub address: String,
    /// The number of the version that was read, which is what a licence that
    /// asks for changes to be shown needs to be of any use.
    pub revision: u64,
    pub words: u32,
    /// Tables of figures that were left out.
    pub tables: u32,
    pub opening: String,
    pub lead: Option<Figure>,
    pub blocks: Vec<Block>,
    pub figures: Vec<Figure>,
}

impl Article {
    /// Minutes to read, never less than one.
    #[must_use]
    pub const fn minutes(&self) -> u32 {
        let minutes = (self.words + WORDS_A_MINUTE / 2) / WORDS_A_MINUTE;
        if minutes == 0 {
            1
        } else {
            minutes
        }
    }

    /// The shelf files its pictures are kept in.
    #[must_use]
    pub fn pictures(&self) -> Vec<String> {
        self.lead
            .iter()
            .chain(&self.figures)
            .filter_map(|figure| figure.kept.clone())
            .collect()
    }

    /// The article as one chapter of a book, with its pictures in it.
    #[must_use]
    pub fn document(&self, pictures: &[(String, Vec<u8>)]) -> Document {
        let mut document = kobo_doc::html::parse(&self.html(pictures));
        // Sections are one level down, so that only the title opens a page
        // and the rest runs on the way a chapter does.
        let mut contents = Vec::new();
        for (at, block) in document.blocks.iter().enumerate() {
            let Set::Heading { level, .. } = block else {
                continue;
            };
            if *level <= 2 {
                contents.push(Contents {
                    title: block.text().unwrap_or_default().to_owned(),
                    block: at,
                    depth: u8::from(*level == 2),
                });
            }
        }
        document.contents = contents;
        document.is_epub = true;
        document.title = Some(self.title.clone());
        document.language = Some("en".to_owned());
        for (name, bytes) in pictures {
            document.images.insert(name.clone(), bytes.clone());
        }
        document
    }

    fn html(&self, pictures: &[(String, Vec<u8>)]) -> String {
        let mut html = String::from("<h1>");
        escape(&self.title, &mut html);
        html.push_str("</h1>");
        if !self.description.is_empty() {
            html.push_str("<p><small>");
            escape(&self.description, &mut html);
            html.push_str("</small></p>");
        }
        if let Some(lead) = &self.lead {
            set_figure(lead, pictures, &mut html);
        }
        for block in &self.blocks {
            let words = &block.html;
            let _ = match block.kind {
                Kind::Heading(level) => write!(html, "<h{level}>{words}</h{level}>"),
                Kind::Paragraph => write!(html, "<p>{words}</p>"),
                Kind::Quote => write!(html, "<blockquote><p>{words}</p></blockquote>"),
                Kind::Item => write!(html, "<p>\u{2022} {words}</p>"),
                Kind::Figure(number) => {
                    if let Some(figure) = self.figures.get(number) {
                        set_figure(figure, pictures, &mut html);
                    }
                    Ok(())
                }
            };
        }
        // The licence asks for the source, the terms and a word on what was
        // changed, and they go where a book puts them: after the text.
        html.push_str("<h3>Source</h3><p><small>");
        escape(
            &format!(
                "\u{201c}{}\u{201d}, Wikipedia, version {}. Written by its contributors and shared under the Creative Commons Attribution-ShareAlike 4.0 licence. Shortened for this page: references, tables and side boxes are left out. Each picture has its own terms, given under it.",
                self.title, self.revision
            ),
            &mut html,
        );
        html.push_str("</small></p><p><small>");
        escape(&self.address, &mut html);
        html.push_str("</small></p><p><small>creativecommons.org/licenses/by-sa/4.0</small></p>");
        html
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let blocks: Vec<Value> = self
            .blocks
            .iter()
            .map(|block| {
                let kind = match block.kind {
                    Kind::Heading(level) => format!("h{level}"),
                    Kind::Paragraph => "p".to_owned(),
                    Kind::Quote => "q".to_owned(),
                    Kind::Item => "i".to_owned(),
                    Kind::Figure(number) => format!("f{number}"),
                };
                ObjectBuilder::new()
                    .set("k", kind)
                    .set("h", block.html.as_str())
                    .build()
            })
            .collect();
        let mut root = ObjectBuilder::new()
            .set("version", 1_u32)
            .set("date", self.date.to_string())
            .set("title", self.title.as_str())
            .set("description", self.description.as_str())
            .set("address", self.address.as_str())
            .set("revision", self.revision.to_string())
            .set("words", self.words)
            .set("tables", self.tables)
            .set("opening", self.opening.as_str())
            .set("blocks", blocks)
            .set(
                "figures",
                self.figures.iter().map(encode_figure).collect::<Vec<_>>(),
            );
        if let Some(lead) = &self.lead {
            root = root.set("lead", encode_figure(lead));
        }
        root.build().to_json().into_bytes()
    }

    /// Reads a kept article back, or nothing when it is damaged.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let root = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
        let number = |key: &str| {
            root.get(key)
                .and_then(Value::as_i64)
                .and_then(|value| u32::try_from(value).ok())
        };
        let blocks = root
            .get("blocks")?
            .as_array()?
            .iter()
            .filter_map(|entry| {
                let kind = entry.get("k")?.as_str()?;
                Some(Block {
                    kind: match kind {
                        "p" => Kind::Paragraph,
                        "q" => Kind::Quote,
                        "i" => Kind::Item,
                        "h2" => Kind::Heading(2),
                        "h3" => Kind::Heading(3),
                        "h4" => Kind::Heading(4),
                        _ => Kind::Figure(kind.strip_prefix('f')?.parse().ok()?),
                    },
                    html: text(entry, "h"),
                })
            })
            .collect::<Vec<_>>();
        if blocks.is_empty() {
            return None;
        }
        Some(Self {
            date: read_date(root.get("date")?.as_str()?)?,
            title: root.get("title")?.as_str()?.to_owned(),
            description: text(&root, "description"),
            address: text(&root, "address"),
            revision: text(&root, "revision").parse().unwrap_or(0),
            words: number("words")?,
            tables: number("tables").unwrap_or(0),
            opening: text(&root, "opening"),
            lead: root.get("lead").map(decode_figure),
            blocks,
            figures: root
                .get("figures")
                .and_then(Value::as_array)
                .unwrap_or_default()
                .iter()
                .map(decode_figure)
                .collect(),
        })
    }

    /// "Friday 25 December 2026", the day it was the featured article.
    #[must_use]
    pub fn day(&self) -> String {
        spoken(self.date)
    }
}

fn encode_figure(figure: &Figure) -> Value {
    let mut entry = ObjectBuilder::new()
        .set("file", figure.file.as_str())
        .set("caption", figure.caption.as_str())
        .set("credit", figure.credit.as_str());
    if let Some(kept) = &figure.kept {
        entry = entry.set("kept", kept.as_str());
    }
    entry.build()
}

fn decode_figure(entry: &Value) -> Figure {
    Figure {
        file: text(entry, "file"),
        caption: text(entry, "caption"),
        credit: text(entry, "credit"),
        kept: entry.get("kept").and_then(Value::as_str).map(str::to_owned),
    }
}

fn text(entry: &Value, key: &str) -> String {
    entry
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Sets a picture with its caption and its credit, or nothing at all when the
/// picture never came: a caption alone describes something nobody can see.
fn set_figure(figure: &Figure, pictures: &[(String, Vec<u8>)], html: &mut String) {
    let Some(name) = figure
        .kept
        .as_ref()
        .filter(|name| pictures.iter().any(|(held, _)| held == *name))
    else {
        return;
    };
    let _ = write!(html, "<figure><img src=\"{name}\" alt=\"");
    escape(&figure.caption, html);
    html.push_str("\"><figcaption>");
    escape(&figure.caption, html);
    if !figure.caption.is_empty() && !figure.credit.is_empty() {
        html.push_str(
            if figure.caption.ends_with(['.', '?', '!', '\u{201d}', ')']) {
                " "
            } else {
                ". "
            },
        );
    }
    escape(&figure.credit, html);
    html.push_str("</figcaption></figure>");
}

/// Writes text so that it is read back as the same text.
pub fn escape(text: &str, out: &mut String) {
    for letter in text.chars() {
        match letter {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(letter),
        }
    }
}

/// The names Wikipedia gives the end of an article, where the writing is over.
const BACK_MATTER: [&str; 21] = [
    "see also",
    "notes",
    "notes and references",
    "notes and citations",
    "explanatory notes",
    "footnotes",
    "references",
    "references and notes",
    "general references",
    "general and cited references",
    "citations",
    "sources",
    "works cited",
    "cited works",
    "cited sources",
    "bibliography",
    "further reading",
    "external links",
    "endnotes",
    "references and sources",
    "literature cited",
];

/// Parts of the page that are not the writing, by the class they carry. A
/// class matches when it is one of these or begins with one and a hyphen.
const FURNITURE: [&str; 33] = [
    "infobox",
    "navbox",
    "navbar",
    "hatnote",
    "reflist",
    "refbegin",
    "references",
    "reference",
    "mw-references",
    "sistersitebox",
    "side-box",
    "sidebar",
    "portal",
    "portalbox",
    "metadata",
    "noprint",
    "shortdescription",
    "toc",
    "tocright",
    "tocleft",
    "mw-empty-elt",
    "mw-editsection",
    "thumb",
    "gallery",
    "mw-ext-score",
    "ext-phonos",
    "ambox",
    "authority-control",
    "quotebox",
    "succession-box",
    "geo-inline-hidden",
    "error",
    "mbox-small",
];

/// Elements that end where they begin, so there is no inside to pass over.
const EMPTY: [&str; 9] = [
    "area", "br", "col", "hr", "img", "input", "link", "meta", "wbr",
];

fn emphasis(name: &str) -> Option<&'static str> {
    Some(match name {
        "strong" | "b" => "strong",
        "em" | "i" | "cite" => "em",
        "sup" => "sup",
        "sub" => "sub",
        _ => return None,
    })
}

/// What is being gathered.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Gathering {
    Words(Kind),
    Caption,
}

/// Reads an article a slice at a time.
///
/// The longest featured articles are over a megabyte of page, and a reader
/// has to go on answering its owner while one is taken apart.
#[derive(Debug)]
pub struct Parser {
    source: String,
    at: usize,
    /// The element being passed over and how many of its name are open.
    passing: Option<(String, u32)>,
    /// Whether the section is one of the lists at the end.
    back_matter: bool,
    gathering: Gathering,
    html: String,
    plain: String,
    /// Emphasis still open, so a block that ends in the middle of it can be
    /// closed properly and the next one opened in it.
    marks: Vec<&'static str>,
    quotes: usize,
    figure: Option<Figure>,
    blocks: Vec<Block>,
    figures: Vec<Figure>,
    /// The file of the picture that opens the article, which is not shown
    /// a second time where the page repeats it.
    lead: String,
    words: u32,
    tables: u32,
}

/// What came out of a page.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Parsed {
    pub blocks: Vec<Block>,
    pub figures: Vec<Figure>,
    pub words: u32,
    pub tables: u32,
}

impl Parser {
    #[must_use]
    pub fn new(source: String, lead: &str) -> Self {
        Self {
            source,
            at: 0,
            passing: None,
            back_matter: false,
            gathering: Gathering::Words(Kind::Paragraph),
            html: String::new(),
            plain: String::new(),
            marks: Vec::new(),
            quotes: 0,
            figure: None,
            blocks: Vec::new(),
            figures: Vec::new(),
            lead: lead.to_owned(),
            words: 0,
            tables: 0,
        }
    }

    /// Reads on for about `most` bytes. Returns whether the page is finished.
    pub fn read(&mut self, most: usize) -> bool {
        let source = std::mem::take(&mut self.source);
        let until = self.at.saturating_add(most);
        while self.at < source.len() && self.at < until {
            let rest = &source[self.at..];
            let Some(tag) = rest.find('<') else {
                self.say(rest);
                self.at = source.len();
                break;
            };
            self.say(&rest[..tag]);
            let rest = &rest[tag..];
            self.at += tag;
            if rest.starts_with("<!--") {
                self.at += rest.find("-->").map_or(rest.len(), |end| end + 3);
                continue;
            }
            let Some(end) = rest.find('>') else {
                self.at = source.len();
                break;
            };
            self.at += end + 1;
            self.tag(&rest[1..end]);
        }
        let finished = self.at >= source.len();
        self.source = source;
        finished
    }

    /// What the page came to, once it has all been read.
    #[must_use]
    pub fn finish(mut self) -> Parsed {
        self.flush();
        // A heading with nothing under it introduced a gallery or a score.
        let mut blocks: Vec<Block> = Vec::with_capacity(self.blocks.len());
        for block in self.blocks {
            if let Kind::Heading(level) = block.kind {
                while matches!(blocks.last(), Some(Block { kind: Kind::Heading(above), .. }) if *above >= level)
                {
                    blocks.pop();
                }
            }
            blocks.push(block);
        }
        while matches!(blocks.last(), Some(block) if matches!(block.kind, Kind::Heading(_))) {
            blocks.pop();
        }
        Parsed {
            blocks,
            figures: self.figures,
            words: self.words,
            tables: self.tables,
        }
    }

    fn tag(&mut self, inside: &str) {
        let name = element_name(inside);
        let closing = inside.starts_with('/');
        if let Some((passed, open)) = &mut self.passing {
            if *passed == name {
                if closing {
                    *open -= 1;
                    if *open == 0 {
                        self.passing = None;
                    }
                } else if !inside.ends_with('/') {
                    *open += 1;
                }
            }
            return;
        }
        if closing {
            self.close(&name);
            return;
        }
        if !EMPTY.contains(&name.as_str()) && is_furniture(&name, inside) {
            if name == "table" && has_class(inside, "wikitable") && !self.back_matter {
                self.leave_table_out();
            }
            if !inside.ends_with('/') {
                self.passing = Some((name, 1));
            }
            return;
        }
        self.open(&name, inside);
    }

    /// Adds a run of the page's own text, entities and all.
    fn say(&mut self, raw: &str) {
        if raw.is_empty() || self.passing.is_some() {
            return;
        }
        // Only the spaces a page is laid out with are run together. The space
        // that keeps a number beside its unit is part of the writing.
        for letter in decode_entities(raw).chars() {
            if letter.is_ascii_whitespace() {
                self.space();
                continue;
            }
            let letter = match letter {
                '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}' | '\u{ad}' => continue,
                '\u{202f}' | '\u{2009}' => '\u{a0}',
                _ => letter,
            };
            self.plain.push(letter);
            match letter {
                '&' => self.html.push_str("&amp;"),
                '<' => self.html.push_str("&lt;"),
                '>' => self.html.push_str("&gt;"),
                _ => self.html.push(letter),
            }
        }
    }

    fn space(&mut self) {
        if !self.plain.is_empty() && !self.plain.ends_with([' ', '\u{a0}']) {
            self.plain.push(' ');
            self.html.push(' ');
        }
    }

    fn open(&mut self, name: &str, inside: &str) {
        if let Some(mark) = emphasis(name) {
            self.marks.push(mark);
            let _ = write!(self.html, "<{mark}>");
            return;
        }
        match name {
            "br" => self.space(),
            "h1" | "h2" => self.start(Gathering::Words(Kind::Heading(2))),
            "h3" => self.start(Gathering::Words(Kind::Heading(3))),
            "h4" | "h5" | "h6" => self.start(Gathering::Words(Kind::Heading(4))),
            "blockquote" => {
                self.flush();
                self.quotes += 1;
                self.settle();
            }
            "li" => self.start(Gathering::Words(Kind::Item)),
            "figure" => {
                self.flush();
                self.settle();
                self.figure = Some(Figure::default());
            }
            "figcaption" => self.start(Gathering::Caption),
            "a" => {
                if let Some(figure) = self.figure.as_mut().filter(|held| held.file.is_empty()) {
                    if let Some(file) = attribute(inside, "href").and_then(file_in_link) {
                        figure.file = file;
                    }
                }
            }
            "img" => {
                // A formula arrives as a drawing this reader cannot show,
                // with what it says written beside it.
                if attribute(inside, "class").is_some_and(|class| class.contains("mwe-math")) {
                    if let Some(says) = attribute(inside, "alt") {
                        let says = decode_entities(says);
                        let says = says
                            .trim()
                            .strip_prefix("{\\displaystyle")
                            .and_then(|says| says.strip_suffix('}'))
                            .unwrap_or(&says)
                            .trim()
                            .to_owned();
                        self.plain.push_str(&says);
                        escape(&says, &mut self.html);
                    }
                }
            }
            "p" | "div" | "section" | "ul" | "ol" | "dl" | "dt" | "dd" | "hr" => {
                // A paragraph that opens inside a list item or a caption is
                // still that item or caption.
                let begun = matches!(
                    self.gathering,
                    Gathering::Caption | Gathering::Words(Kind::Item)
                ) && self.plain.trim().is_empty();
                if !begun {
                    self.flush();
                    self.settle();
                }
            }
            _ => {}
        }
    }

    fn close(&mut self, name: &str) {
        if let Some(mark) = emphasis(name) {
            if let Some(at) = self.marks.iter().rposition(|open| *open == mark) {
                // Closed in the order they were opened, whatever the page
                // did, so nothing after it is left in italics.
                for open in self.marks[at..].iter().rev() {
                    let _ = write!(self.html, "</{open}>");
                }
                self.marks.remove(at);
                for open in &self.marks[at..] {
                    let _ = write!(self.html, "<{open}>");
                }
            }
            return;
        }
        match name {
            "blockquote" => {
                self.flush();
                self.quotes = self.quotes.saturating_sub(1);
                self.settle();
            }
            "figure" => {
                self.flush();
                self.settle();
                self.file_figure();
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "figcaption" | "p" | "div"
            | "section" | "ul" | "ol" | "dl" | "dt" | "dd" => {
                self.flush();
                self.settle();
            }
            _ => {}
        }
    }

    /// The kind of block loose words here belong to.
    fn settle(&mut self) {
        self.gathering = Gathering::Words(if self.quotes > 0 {
            Kind::Quote
        } else {
            Kind::Paragraph
        });
    }

    fn start(&mut self, gathering: Gathering) {
        self.flush();
        self.gathering = gathering;
    }

    /// Ends the block being gathered and files it if it says anything.
    fn flush(&mut self) {
        let mut html = std::mem::take(&mut self.html);
        let plain = std::mem::take(&mut self.plain);
        for open in self.marks.iter().rev() {
            let _ = write!(html, "</{open}>");
        }
        for open in &self.marks {
            let _ = write!(self.html, "<{open}>");
        }
        let plain = plain.trim();
        if plain.is_empty() {
            return;
        }
        let kind = match self.gathering {
            Gathering::Caption => {
                if let Some(figure) = &mut self.figure {
                    plain.clone_into(&mut figure.caption);
                }
                return;
            }
            Gathering::Words(kind) => kind,
        };
        if kind == Kind::Heading(2) {
            let name = plain.to_lowercase();
            self.back_matter = BACK_MATTER.contains(&name.as_str());
        }
        if self.back_matter {
            return;
        }
        if !matches!(kind, Kind::Heading(_)) {
            let words = plain.split_whitespace().count();
            self.words = self
                .words
                .saturating_add(u32::try_from(words).unwrap_or(u32::MAX));
        }
        self.blocks.push(Block {
            kind,
            html: html.trim().to_owned(),
        });
    }

    /// Says so where a table was, because the writing round it often speaks of
    /// it. Tables as wide as a browser do not fit a page of this size.
    fn leave_table_out(&mut self) {
        self.flush();
        self.settle();
        self.tables += 1;
        let said = "<em>A table is left out here.</em>";
        if self.blocks.last().is_none_or(|block| block.html != said) {
            self.blocks.push(Block {
                kind: Kind::Paragraph,
                html: said.to_owned(),
            });
        }
    }

    fn file_figure(&mut self) {
        let Some(figure) = self.figure.take() else {
            return;
        };
        if self.back_matter
            || figure.file == self.lead
            || !is_drawable(&figure.file)
            || self.figures.len() >= MOST_FIGURES
            || self.figures.iter().any(|held| held.file == figure.file)
        {
            return;
        }
        self.blocks.push(Block {
            kind: Kind::Figure(self.figures.len()),
            html: String::new(),
        });
        self.figures.push(figure);
    }
}

fn has_class(inside: &str, wanted: &str) -> bool {
    attribute(inside, "class").is_some_and(|classes| {
        classes.split_whitespace().any(|class| {
            class
                .strip_prefix(wanted)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
        })
    })
}

fn is_furniture(name: &str, inside: &str) -> bool {
    if matches!(
        name,
        "style" | "script" | "table" | "math" | "svg" | "audio" | "video" | "noscript"
    ) {
        return true;
    }
    if attribute(inside, "id") == Some("coordinates") {
        return true;
    }
    if attribute(inside, "style").is_some_and(|style| {
        let style: String = style.split_whitespace().collect();
        style.contains("display:none")
    }) {
        return true;
    }
    FURNITURE.iter().any(|class| has_class(inside, class))
}

/// The file a link to a picture's own page names, with ordinary spaces.
fn file_in_link(href: &str) -> Option<String> {
    let name = decode_entities(href);
    let name = name.split_once("/wiki/File:")?.1;
    Some(plain_name(name))
}

/// A file's name as people write it, from the way an address does.
#[must_use]
pub fn plain_name(name: &str) -> String {
    let mut bytes = Vec::with_capacity(name.len());
    let raw = name.as_bytes();
    let mut at = 0;
    while at < raw.len() {
        let coded = (raw[at] == b'%')
            .then(|| raw.get(at + 1..at + 3))
            .flatten()
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        if let Some(byte) = coded {
            bytes.push(byte);
            at += 3;
        } else {
            bytes.push(raw[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&bytes).replace('_', " ")
}

/// Whether a file is a still picture. Drawings and scans come as PNG or JPEG
/// when a size is asked for; films and sounds do not come at all.
#[must_use]
pub fn is_drawable(file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    ["jpg", "jpeg", "png", "tif", "tiff", "svg"]
        .iter()
        .any(|ending| {
            lower
                .strip_suffix(ending)
                .is_some_and(|name| name.ends_with('.'))
        })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A page made up for these tests, in the shape the encyclopedia uses.
    pub const PAGE: &str = include_str!("../fixtures/page.html");

    fn parse(source: &str) -> Parsed {
        let mut parser = Parser::new(source.to_owned(), "Lead.jpg");
        while !parser.read(64) {}
        parser.finish()
    }

    /// An article ready to be shown.
    #[must_use]
    pub fn article(date: Date) -> Article {
        let parsed = parse(PAGE);
        Article {
            date,
            title: "Skerry Point Light".to_owned(),
            description: "Lighthouse on an invented coast".to_owned(),
            address: "en.wikipedia.org/wiki/Example".to_owned(),
            revision: 12,
            words: parsed.words,
            tables: parsed.tables,
            opening: "Skerry Point Light is a lighthouse at the mouth of an invented harbour. It has shown two seconds of light and eight of dark since it was built.".to_owned(),
            lead: Some(Figure {
                file: "Lead.jpg".to_owned(),
                caption: String::new(),
                credit: "A. Keeper, CC BY-SA 4.0".to_owned(),
                kept: Some("lead".to_owned()),
            }),
            blocks: parsed.blocks,
            figures: parsed.figures,
        }
    }

    fn words(parsed: &Parsed) -> String {
        parsed
            .blocks
            .iter()
            .map(|block| block.html.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_writing_is_kept_and_the_web_page_round_it_is_not() {
        let parsed = parse(PAGE);
        let words = words(&parsed);
        for gone in [
            "[1]",
            "Coordinates",
            "Built in",
            "This article is about",
            "retrieved",
            "Lighthouses of",
            "edit",
            "color:",
        ] {
            assert!(!words.contains(gone), "{gone:?} was printed:\n{words}");
        }
        assert!(words.starts_with("The <strong>Skerry Point Light</strong> is a lighthouse"));
        assert!(words.contains("112\u{a0}steps"), "{words}");
        assert_eq!(parsed.tables, 1, "the table of keepers");
    }

    #[test]
    fn sections_stop_where_the_references_begin() {
        let parsed = parse(PAGE);
        let headings: Vec<(u8, &str)> = parsed
            .blocks
            .iter()
            .filter_map(|block| match block.kind {
                Kind::Heading(level) => Some((level, block.html.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(headings, [(2, "History"), (3, "The lamp"), (2, "In use")]);
    }

    #[test]
    fn a_section_with_nothing_left_in_it_leaves_no_heading_behind() {
        let parsed = parse(
            "<h2>One</h2><p>Words.</p><h2>Views</h2><ul class=\"gallery mw-gallery-packed\"><li>x</li></ul>",
        );
        assert_eq!(parsed.blocks.len(), 2);
    }

    #[test]
    fn a_table_is_left_out_and_the_page_says_so() {
        let parsed = parse(
            "<h2>Keepers</h2><p>As the table shows.</p><table class=\"wikitable\"><tr><td>31</td></tr></table>",
        );
        assert_eq!(parsed.tables, 1);
        assert_eq!(parsed.words, 4);
        assert!(words(&parsed).ends_with("A table is left out here.</em>"));
    }

    #[test]
    fn a_picture_is_kept_with_its_caption_and_the_lead_is_not_shown_twice() {
        let parsed = parse(PAGE);
        assert_eq!(parsed.figures.len(), 1);
        assert_eq!(parsed.figures[0].file, "The lamp room, 1911 (north).jpg");
        assert_eq!(parsed.figures[0].caption, "The lamp room from the north");
    }

    #[test]
    fn a_page_cut_off_anywhere_is_read_without_stopping_the_app() {
        for end in 0..PAGE.len() {
            if PAGE.is_char_boundary(end) {
                let _ = parse(&PAGE[..end]);
            }
        }
    }

    #[test]
    fn reading_in_slices_gives_what_reading_at_once_does() {
        let mut whole = Parser::new(PAGE.to_owned(), "Lead.jpg");
        assert!(whole.read(usize::MAX));
        assert_eq!(whole.finish(), parse(PAGE));
    }

    #[test]
    fn an_article_comes_back_from_the_shelf_as_it_was_made() {
        let date = Date {
            year: 2026,
            month: 12,
            day: 24,
        };
        let article = article(date);
        assert_eq!(Article::decode(&article.encode()), Some(article));
        assert_eq!(Article::decode(b"{\"version\":1}"), None);
        assert_eq!(Article::decode(&[0xff]), None);
    }

    #[test]
    fn the_chapter_ends_with_its_source_and_its_terms() {
        let article = article(Date {
            year: 2026,
            month: 12,
            day: 24,
        });
        let document = article.document(&[]);
        let all: Vec<&str> = document.blocks.iter().filter_map(Set::text).collect();
        let all = all.join("\n");
        assert!(all.contains("Creative Commons Attribution-ShareAlike 4.0"));
        assert!(all.contains("en.wikipedia.org/wiki/Example"));
        assert!(all.contains("version 12"));
        assert_eq!(document.contents.len(), 3, "the title and two sections");
    }

    #[test]
    fn a_picture_that_never_came_leaves_no_caption() {
        let article = article(Date {
            year: 2026,
            month: 12,
            day: 24,
        });
        assert!(!article.html(&[]).contains("lamp room from"));
        assert!(!article.html(&[]).contains("<figure"));
    }
}
