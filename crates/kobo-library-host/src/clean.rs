//! Cutting a web page down to what a reader reads.
//!
//! A page from an encyclopedia or a documentation site is mostly not its
//! article: menus, edit links, navigation boxes, scripts. What is kept here
//! is the article's own structure, written again as a small, well-formed set
//! of tags the reader already knows how to set, so that the slow machine is
//! never handed anything to skip.

use crate::markup::{
    escape_into, escape_value, is_raw, is_void, tag_name, Attributes, Token, Tokens,
};
use crate::pack::one_line;
use crate::page::{Cut, Heading, Page};
use kobo_html::decode_entities;
use std::collections::HashSet;

/// What a page's links and pictures become in the pack.
pub trait Resolve {
    /// The new target of a link, or nothing when it leads nowhere a reader
    /// can go.
    fn link(&mut self, href: &str) -> Option<String>;
    /// The new name of a picture, or nothing when it is not to be kept.
    fn picture(&mut self, source: &str) -> Option<String>;
}

/// How a page is to be read.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Rules {
    /// Keep every name on the page. Documentation is linked to by the names
    /// of its entries; an encyclopedia names thousands of things nothing
    /// links to.
    pub keep_ids: bool,
}

/// Elements that hold controls, players or decoration, and never reading.
const DROPPED: &[&str] = &[
    "applet", "audio", "button", "canvas", "embed", "form", "iframe", "input", "link", "map",
    "meta", "nav", "noscript", "object", "script", "select", "style", "svg", "template",
    "textarea", "title", "video",
];

/// Classes that mark the same things. The names come from the sites and
/// generators whose pages are converted.
const DROPPED_CLASSES: &[&str] = &[
    // A dictionary's rows that only play a sound.
    "audiotable",
    "Z3988",
    "ambox",
    "authority-control",
    "boring",
    "breadcrumb",
    "breadcrumbs",
    "buttons",
    "catlinks",
    "copybtn",
    "fa",
    "footer",
    "headerlink",
    "linenos",
    "mbox-small",
    "metadata",
    "mobile-nav-chapters",
    "mw-cite-backlink",
    "mw-editsection",
    "mw-jump-link",
    "mwe-math-fallback-image-display",
    "mwe-math-fallback-image-inline",
    "nav-chapters",
    "nav-wrapper",
    "navbar",
    "navbox",
    "navbox-styles",
    "noprint",
    "portal",
    "portal-bar",
    "prev-next-area",
    "printfooter",
    "related",
    "rst-footer-buttons",
    "sidebar",
    "side-box",
    "sistersitebox",
    "sphinxsidebar",
    "sr-only",
    "toc",
    "vertical-navbox",
    "viewcode-link",
    "visually-hidden",
    "wy-breadcrumbs",
    "zim-footer",
];

const DROPPED_IDS: &[&str] = &["catlinks", "siteSub", "contentSub", "toc", "jump-to-nav"];

/// Elements that only gather others. Each one ends the paragraph before it.
const WRAPPERS: &[&str] = &[
    "address", "article", "aside", "body", "center", "details", "div", "fieldset", "figure",
    "footer", "header", "hgroup", "html", "main", "section",
];

/// What is open in the page being written.
#[derive(Clone, Debug)]
struct Open {
    /// The element in the source that will close it.
    source: String,
    /// The element written.
    tag: &'static str,
    /// Where the written tag starts, and where its contents do.
    at: usize,
    inside: usize,
    /// How many items a list has had.
    count: u32,
    /// Whether a table has written its own tag yet. It waits for a row, so
    /// that a caption can stand before it.
    begun: bool,
}

struct OpenHeading {
    level: u8,
    id: String,
    text: String,
}

struct Cleaner<'a> {
    resolve: &'a mut dyn Resolve,
    rules: Rules,
    /// The names this page's own links lead to.
    wanted: HashSet<String>,
    out: String,
    stack: Vec<Open>,
    page: Page,
    /// Names waiting for the next words, which are what they name.
    ids: Vec<String>,
    heading: Option<OpenHeading>,
    /// Where the link being read leads. It is written round the next words,
    /// and again after each block that ends inside it, because a page may put
    /// a link round a whole card of paragraphs.
    link: Option<String>,
    /// White space seen and not written yet.
    space: bool,
    /// Whether the line being written has no words on it yet.
    fresh: bool,
    /// Whether the last thing written was a heading, which must not be left
    /// alone at the end of a part.
    after_heading: bool,
    /// Tables inside a table, whose rows are read as the words of a cell.
    nested: usize,
    /// Tables used to lay out a listing, read as though they were not there.
    layout: usize,
    /// Pictures found inside a table, which a table cannot hold.
    pictures: String,
    /// The box of facts beside an article, held back until its introduction
    /// has been read.
    aside: String,
    aside_from: Option<(usize, usize)>,
}

/// Cuts a page down to its article.
#[must_use]
pub fn clean(source: &str, rules: Rules, resolve: &mut dyn Resolve) -> Page {
    let (title, region) = region(source);
    let wanted = if rules.keep_ids {
        HashSet::new()
    } else {
        local_targets(region)
    };
    let mut cleaner = Cleaner {
        resolve,
        rules,
        wanted,
        out: String::with_capacity(region.len() / 3),
        stack: Vec::new(),
        page: Page {
            title,
            ..Page::default()
        },
        ids: Vec::new(),
        heading: None,
        link: None,
        space: false,
        fresh: true,
        after_heading: false,
        nested: 0,
        layout: 0,
        pictures: String::new(),
        aside: String::new(),
        aside_from: None,
    };
    cleaner.read(region);
    cleaner.finish()
}

/// The page's title, and the part of it that holds the article.
pub(crate) fn region(source: &str) -> (String, &str) {
    let mut title = String::new();
    // Later kinds are surer signs of where the article is.
    let mut best: Option<(u8, &str, String)> = None;
    let mut tokens = Tokens::new(source);
    while let Some(token) = tokens.next() {
        let Token::Open(inside) = token else { continue };
        let name = tag_name(inside);
        if name == "title" && title.is_empty() {
            let rest = tokens.rest();
            let end = rest.find("</").unwrap_or(0);
            title = one_line(&decode_entities(&rest[..end]));
        }
        if is_raw(&name) {
            tokens.skip_raw(&name);
            continue;
        }
        if !matches!(
            name.as_str(),
            "body" | "article" | "main" | "div" | "section"
        ) {
            continue;
        }
        let attributes = Attributes::read(inside);
        let rank = if attributes.get("id") == Some("mw-content-text") {
            5
        } else if attributes.get("role") == Some("main") {
            4
        } else if name == "main" {
            3
        } else if name == "article" {
            2
        } else if name == "body" {
            1
        } else {
            continue;
        };
        if best.as_ref().is_none_or(|(known, ..)| *known < rank) {
            best = Some((rank, tokens.rest(), name));
        }
    }
    let Some((_, from, name)) = best else {
        return (title, source);
    };
    let mut end = Tokens::new(from);
    end.skip_element(&name);
    (title, &from[..from.len() - end.rest().len()])
}

/// Every name a page's own links lead to.
fn local_targets(region: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut tokens = Tokens::new(region);
    while let Some(token) = tokens.next() {
        let Token::Open(inside) = token else { continue };
        let name = tag_name(inside);
        if is_raw(&name) {
            tokens.skip_raw(&name);
        } else if name == "a" {
            if let Some(id) = Attributes::read(inside)
                .get("href")
                .and_then(|href| href.strip_prefix('#'))
            {
                out.insert(percent_decoded(id));
            }
        }
    }
    out
}

/// Undoes the escapes of an address: `%20` for a space.
#[must_use]
pub fn percent_decoded(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let pair = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten()
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        if let Some(byte) = pair {
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn heading_level(name: &str) -> Option<u8> {
    let digit = name.strip_prefix('h')?.parse::<u8>().ok()?;
    (1..=6).contains(&digit).then_some(digit)
}

const fn is_inline(tag: &str) -> bool {
    matches!(
        tag.as_bytes(),
        b"a" | b"b" | b"i" | b"sup" | b"sub" | b"small"
    )
}

/// The words of a cell come out as text alone, so nothing inside one opens a
/// block of its own.
const fn is_cell(tag: &str) -> bool {
    matches!(tag.as_bytes(), b"td" | b"th")
}

const fn is_container(tag: &str) -> bool {
    matches!(
        tag.as_bytes(),
        b"ul" | b"ol" | b"dl" | b"table" | b"blockquote"
    )
}

impl Cleaner<'_> {
    fn read(&mut self, region: &str) {
        let mut tokens = Tokens::new(region);
        while let Some(token) = tokens.next() {
            match token {
                Token::Text(text) => {
                    let text = decode_entities(text);
                    if self.inside("pre") {
                        self.listing(&text);
                    } else {
                        self.words(&text);
                    }
                }
                Token::Close(inside) => self.close(&tag_name(inside)),
                Token::Open(inside) => {
                    let name = tag_name(inside);
                    if name == "math" {
                        let before = tokens.rest();
                        tokens.skip_element("math");
                        let body = &before[..before.len() - tokens.rest().len()];
                        self.formula(inside, body);
                        continue;
                    }
                    let attributes = Attributes::read(inside);
                    if Self::is_dropped(&name, &attributes) {
                        tokens.skip_element(&name);
                        continue;
                    }
                    self.open(&name, &attributes);
                    if inside.ends_with('/') && !is_void(&name) {
                        self.close(&name);
                    }
                }
            }
        }
    }

    fn is_dropped(name: &str, attributes: &Attributes) -> bool {
        if DROPPED.contains(&name) || attributes.has_class(DROPPED_CLASSES) {
            return true;
        }
        if attributes
            .get("id")
            .is_some_and(|id| DROPPED_IDS.contains(&id))
        {
            return true;
        }
        // The readable form of a formula is kept out of sight behind its
        // picture, and here it is the picture that is dropped.
        attributes.hidden() && !attributes.has_class(&["mwe-math-mathml-a11y"])
    }

    fn inside(&self, tag: &str) -> bool {
        self.stack.iter().any(|open| open.tag == tag)
    }

    fn in_cell(&self) -> bool {
        self.stack.iter().rev().any(|open| is_cell(open.tag))
    }

    /// The nearest element that is set as a block.
    fn block(&self) -> &'static str {
        self.stack
            .iter()
            .rev()
            .map(|open| open.tag)
            .find(|tag| !is_inline(tag))
            .unwrap_or("")
    }

    fn push(&mut self, source: &str, tag: &'static str, attributes: &str) {
        if !is_inline(tag) {
            self.trim_breaks();
        }
        let at = self.out.len();
        // A table waits for its first row before it writes its own tag.
        if tag != "table" {
            self.out.push('<');
            self.out.push_str(tag);
            self.out.push_str(attributes);
            self.out.push('>');
        }
        self.stack.push(Open {
            source: source.to_owned(),
            tag,
            at,
            inside: self.out.len(),
            count: 0,
            begun: false,
        });
        if !is_inline(tag) {
            self.space = false;
            self.fresh = true;
        }
    }

    fn pop(&mut self) {
        let Some(open) = self.stack.pop() else { return };
        if !is_inline(open.tag) {
            self.trim_breaks();
        }
        if open.tag == "tr" {
            self.end_row(&open);
            return;
        }
        if open.tag == "table" {
            if open.begun {
                self.close_table();
            }
            let pictures = std::mem::take(&mut self.pictures);
            self.out.push_str(&pictures);
            self.fresh = true;
            return;
        }
        if open.tag == "pre" {
            let end = self.out.trim_end().len().max(open.inside);
            self.out.truncate(end);
        }
        if let Some(level) = heading_level(open.tag) {
            self.end_heading(level);
        }
        if self.out.len() == open.inside && !is_cell(open.tag) {
            // Nothing was said, so nothing was opened either.
            self.out.truncate(open.at);
            while self.page.cuts.last().is_some_and(|cut| cut.at > open.at) {
                self.page.cuts.pop();
            }
            return;
        }
        self.out.push_str("</");
        self.out.push_str(open.tag);
        self.out.push('>');
        if !is_inline(open.tag) {
            self.space = false;
            self.fresh = true;
        }
    }

    /// Ends a table's own tag, or takes it back when no row was kept.
    fn close_table(&mut self) {
        if !self.out.ends_with("<table>") {
            self.out.push_str("</table>");
            return;
        }
        let end = self.out.len() - "<table>".len();
        self.out.truncate(end);
        while self.page.cuts.last().is_some_and(|cut| cut.at > end) {
            self.page.cuts.pop();
        }
    }

    /// Takes back the ends of lines that nothing followed.
    fn trim_breaks(&mut self) {
        while self.out.ends_with("<br>") && !self.inside("pre") {
            self.out.truncate(self.out.len() - "<br>".len());
        }
    }

    /// Closes what is open down to, and not including, the first `keep`.
    fn pop_to(&mut self, keep: usize) {
        while self.stack.len() > keep {
            self.pop();
        }
    }

    /// Ends the paragraph, heading or item's line being written, leaving the
    /// lists, tables and quotations round it open.
    fn end_block(&mut self) {
        if self.in_cell() {
            self.cell_gap(" ");
            return;
        }
        while let Some(open) = self.stack.last() {
            let ends = is_inline(open.tag)
                || matches!(open.tag, "p" | "dt" | "figcaption" | "pre")
                || heading_level(open.tag).is_some();
            if !ends {
                break;
            }
            self.pop();
        }
        // An item holds several blocks in the source and one here, so what
        // separated them becomes the end of a line.
        if matches!(self.block(), "li" | "dd") && !self.fresh {
            self.out.push_str("<br>");
            self.space = false;
            self.fresh = true;
        }
    }

    fn cell_gap(&mut self, gap: &str) {
        if self.fresh {
            return;
        }
        if gap == " " {
            self.space = true;
        } else if !self.out.ends_with(gap) {
            self.out.push_str(gap);
            self.space = false;
        }
    }

    /// Notes a place the page could be cut, when it is between two blocks.
    fn cut(&mut self, heading: bool) {
        let clear = self.aside_from.is_none()
            && !self.after_heading
            && self
                .stack
                .iter()
                .all(|open| is_container(open.tag) && (open.tag != "table" || open.begun));
        if clear && !self.out.is_empty() {
            self.page.cuts.push(Cut {
                at: self.out.len(),
                open: self
                    .stack
                    .iter()
                    .map(|open| (open.tag, open.count))
                    .collect(),
                heading,
            });
        }
        self.after_heading = false;
    }

    /// Opens whatever words need round them before they can be written.
    fn home(&mut self) {
        match self.block() {
            "" | "blockquote" => {
                self.cut(false);
                self.push("", "p", "");
            }
            "ul" | "ol" => self.item(""),
            "dl" => {
                self.cut(false);
                self.push("", "dd", "");
            }
            _ => {}
        }
        self.write_ids();
    }

    fn write_ids(&mut self) {
        for id in std::mem::take(&mut self.ids) {
            self.out.push_str("<span id=\"");
            escape_value(&mut self.out, &id);
            self.out.push_str("\"></span>");
        }
    }

    fn item(&mut self, source: &str) {
        self.cut(false);
        if let Some(list) = self.stack.last_mut() {
            list.count += 1;
        }
        self.push(source, "li", "");
    }

    fn words(&mut self, text: &str) {
        if matches!(self.block(), "table" | "tr") {
            return;
        }
        for character in text.chars() {
            if character.is_whitespace() && character != '\u{a0}' {
                self.space = true;
                continue;
            }
            // A hyphen offered to a browser, and marks that only steer how
            // one lays out a line.
            if matches!(
                character,
                '\u{ad}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{feff}'
            ) || character.is_control()
            {
                continue;
            }
            self.gap();
            escape_into(&mut self.out, character);
            self.fresh = false;
            self.page.letters += usize::from(character.is_alphanumeric());
            if let Some(heading) = &mut self.heading {
                heading.text.push(character);
            }
        }
    }

    /// Writes the space owed before the next thing on this line, and
    /// whatever has to be open for it to stand in.
    fn gap(&mut self) {
        let space = self.space && !self.fresh;
        self.space = false;
        if self.fresh || !self.ids.is_empty() {
            self.home();
        }
        if space && !self.out.ends_with(' ') {
            self.out.push(' ');
            if let Some(heading) = &mut self.heading {
                heading.text.push(' ');
            }
        }
        if let Some(target) = self.link.clone().filter(|_| !self.inside("a")) {
            let mut written = String::from(" href=\"");
            escape_value(&mut written, &target);
            written.push('"');
            self.push("a", "a", &written);
        }
    }

    /// Writes the words of a listing exactly as they stand.
    fn listing(&mut self, text: &str) {
        let mut text = text;
        if self.fresh {
            text = text.strip_prefix('\n').unwrap_or(text);
        }
        for character in text.chars() {
            match character {
                '\t' => self.out.push_str("    "),
                '\n' => self.out.push('\n'),
                '\u{a0}' => self.out.push(' '),
                _ if character.is_control() => {}
                _ => {
                    escape_into(&mut self.out, character);
                    self.page.letters += usize::from(character.is_alphanumeric());
                }
            }
            self.fresh = false;
        }
    }

    /// Carries a formula over as the symbols it is made of.
    fn formula(&mut self, inside: &str, body: &str) {
        if self.inside("pre") || matches!(self.block(), "table" | "tr") {
            return;
        }
        self.gap();
        self.math_tag("math", inside);
        for token in Tokens::new(body) {
            match token {
                Token::Text(text) => {
                    for character in one_line(&decode_entities(text)).chars() {
                        escape_into(&mut self.out, character);
                    }
                }
                Token::Open(tag) => self.math_tag(&tag_name(tag), tag),
                Token::Close(tag) => {
                    self.out.push_str("</");
                    self.out.push_str(&tag_name(tag));
                    self.out.push('>');
                }
            }
        }
        if !self.out.ends_with("</math>") {
            self.out.push_str("</math>");
        }
        self.fresh = false;
    }

    fn math_tag(&mut self, name: &str, inside: &str) {
        self.out.push('<');
        self.out.push_str(name);
        let attributes = Attributes::read(inside);
        for kept in ["display", "alttext", "mathvariant", "encoding"] {
            if let Some(value) = attributes.get(kept) {
                self.out.push_str(&format!(" {kept}=\""));
                escape_value(&mut self.out, value);
                self.out.push('"');
            }
        }
        self.out
            .push_str(if inside.ends_with('/') { "/>" } else { ">" });
    }

    /// Remembers the name of the element about to be read.
    fn name(&mut self, attributes: &Attributes, always: bool) -> Option<String> {
        let id = attributes.get("id")?.trim();
        if id.is_empty() || id.chars().any(char::is_whitespace) {
            return None;
        }
        let kept = always || self.rules.keep_ids || self.wanted.contains(id);
        if kept && !self.ids.iter().any(|known| known == id) {
            self.ids.push(id.to_owned());
        }
        kept.then(|| id.to_owned())
    }

    #[allow(clippy::too_many_lines)]
    fn open(&mut self, name: &str, attributes: &Attributes) {
        if self.inside("pre") {
            if name == "br" {
                self.out.push('\n');
            }
            return;
        }
        if let Some(level) = heading_level(name) {
            self.open_heading(name, level, attributes);
            return;
        }
        let id = self.name(attributes, self.heading.is_some());
        if let (Some(heading), Some(id)) = (&mut self.heading, id) {
            // A heading's name is sometimes on the words inside it.
            if heading.id.starts_with("s-") {
                heading.id = id;
            }
        }
        match name {
            "br" => {
                if self.in_cell() || self.heading.is_some() {
                    self.space = true;
                } else if !self.fresh {
                    self.out.push_str("<br>");
                    self.space = false;
                    self.fresh = true;
                }
            }
            "img" => self.picture(attributes),
            "a" => {
                // A heading that links to itself is a heading.
                let own = attributes.has_class(&["header", "anchor", "selflink"]);
                let open = own || self.heading.is_some() || self.link.is_some();
                if let Some(href) = attributes.get("href").filter(|_| !open) {
                    self.link = self.resolve.link(href.trim());
                }
            }
            "b" | "strong" => self.inline(name, "b"),
            "i" | "em" | "cite" | "dfn" => self.inline(name, "i"),
            // The reading face has no fixed-width companion inside a line,
            // so a word of code is set apart the way a printed manual does.
            "code" | "kbd" | "samp" | "tt" | "var" if self.heading.is_none() => {
                self.inline(name, "i");
            }
            "sup" => self.inline(name, "sup"),
            "sub" => self.inline(name, "sub"),
            "small" => self.inline(name, "small"),
            "hr" => {
                self.end_block();
                if self.stack.is_empty() {
                    self.out.push_str("<hr>");
                }
            }
            "p" | "summary" => {
                self.end_block();
                if !self.in_cell() && !matches!(self.block(), "li" | "dd" | "table" | "tr") {
                    self.cut(false);
                    self.push(name, "p", "");
                    if name == "summary" || attributes.has_class(&["admonition-title", "rubric"]) {
                        self.push("", "b", "");
                    }
                }
            }
            "figcaption" => {
                self.end_block();
                if !self.in_cell() && self.nested == 0 {
                    self.push(name, "figcaption", "");
                }
            }
            "blockquote" => {
                self.end_block();
                if !self.in_cell() && !matches!(self.block(), "li" | "dd") {
                    self.cut(false);
                    self.push(name, "blockquote", "");
                }
            }
            "ul" | "ol" | "dl" | "menu" => self.open_list(name, attributes),
            "li" | "dt" | "dd" => self.open_item(name, attributes),
            "table" => self.open_table(attributes),
            "caption" => {
                if self.nested > 0 || self.layout > 0 {
                    self.end_block();
                } else if self
                    .stack
                    .last()
                    .is_some_and(|open| open.tag == "table" && !open.begun)
                {
                    self.push(name, "p", "");
                    self.push("", "b", "");
                }
            }
            "tr" => self.open_row(),
            "td" | "th" => self.open_cell(name, attributes),
            "pre" => {
                if self.in_cell() {
                    self.dissolve_table();
                }
                self.end_block();
                self.cut(false);
                self.write_ids();
                self.push(name, "pre", "");
            }
            _ if WRAPPERS.contains(&name) => {
                self.end_block();
                self.open_wrapper(name, attributes);
            }
            _ => {}
        }
    }

    /// A division that a site's own style sets as something more.
    fn open_wrapper(&mut self, name: &str, attributes: &Attributes) {
        if self.in_cell() || matches!(self.block(), "li" | "dd" | "table" | "tr") {
            return;
        }
        if attributes.has_class(&["hatnote"]) {
            self.cut(false);
            self.push(name, "p", "");
            self.push("", "i", "");
        } else if attributes.has_class(&["gallerytext", "thumbcaption"]) {
            self.push(name, "figcaption", "");
        }
    }

    fn inline(&mut self, name: &str, tag: &'static str) {
        if matches!(self.block(), "table" | "tr") || self.inside(tag) {
            return;
        }
        self.gap();
        self.push(name, tag, "");
    }

    fn open_heading(&mut self, name: &str, level: u8, attributes: &Attributes) {
        self.end_block();
        if self.in_cell() || matches!(self.block(), "table" | "tr") {
            return;
        }
        if self
            .stack
            .iter()
            .any(|open| matches!(open.tag, "li" | "dd"))
        {
            // A heading inside an item is that item's words set strongly.
            self.push(name, "b", "");
            return;
        }
        if level > 1 {
            self.place_aside();
        }
        self.cut(true);
        // A section is often named on the element round its heading. The last
        // name waiting is the nearest one.
        let waiting = self.ids.last().cloned();
        let own = self.name(attributes, true);
        let id = own.or(waiting).unwrap_or_else(|| {
            let id = format!("s-{}", self.page.headings.len() + 1);
            self.ids.push(id.clone());
            id
        });
        self.heading = Some(OpenHeading {
            level,
            id,
            text: String::new(),
        });
        let tag = ["h1", "h2", "h3", "h4", "h5", "h6"][usize::from(level - 1)];
        self.push(name, tag, "");
    }

    fn end_heading(&mut self, level: u8) {
        let Some(heading) = self.heading.take() else {
            return;
        };
        let text = one_line(&heading.text);
        if !text.is_empty() {
            self.page.headings.push(Heading {
                level: heading.level.min(level),
                id: heading.id,
                text,
            });
            self.after_heading = true;
        }
    }

    fn open_list(&mut self, name: &str, attributes: &Attributes) {
        self.end_block();
        if self.in_cell()
            || matches!(self.block(), "table" | "tr")
            || attributes.has_class(&["gallery"])
        {
            return;
        }
        self.cut(false);
        let start = attributes.number("start").filter(|start| *start > 1);
        let tag = match name {
            "ol" => "ol",
            "dl" => "dl",
            _ => "ul",
        };
        let written = start
            .filter(|_| tag == "ol")
            .map_or_else(String::new, |start| format!(" start=\"{start}\""));
        self.push(name, tag, &written);
        if let (Some(open), Some(start)) = (self.stack.last_mut(), start) {
            open.count = start - 1;
        }
    }

    fn open_item(&mut self, name: &str, attributes: &Attributes) {
        if self.in_cell() {
            self.cell_gap(" \u{b7} ");
            return;
        }
        self.end_block();
        // The item before it, if its end was left to be understood.
        let list = self
            .stack
            .iter()
            .rposition(|open| matches!(open.tag, "ul" | "ol" | "dl"));
        let Some(list) = list else { return };
        if self.stack[list + 1..]
            .iter()
            .any(|open| open.tag == "table")
        {
            return;
        }
        self.pop_to(list + 1);
        if name == "dt" {
            self.cut(false);
            self.push(name, "dt", "");
            self.push("", "b", "");
        } else if name == "dd" || self.stack[list].tag == "dl" {
            self.cut(false);
            self.push(name, "dd", "");
        } else if !attributes.has_class(&["gallerybox"]) {
            self.item(name);
        }
    }

    fn open_table(&mut self, attributes: &Attributes) {
        if self.inside("table") {
            self.end_block();
            self.nested += 1;
            return;
        }
        self.end_block();
        if self.layout > 0
            || attributes.has_class(&["highlighttable"])
            || attributes.get("role") == Some("presentation")
        {
            self.layout += 1;
            return;
        }
        if attributes.has_class(&["infobox"])
            && self.aside_from.is_none()
            && self.page.headings.iter().all(|heading| heading.level < 2)
            && self.stack.is_empty()
        {
            self.aside_from = Some((self.stack.len(), self.out.len()));
        }
        self.push("table", "table", "");
    }

    /// Stops treating the table being read as one, because it turned out to
    /// hold something a cell cannot.
    fn dissolve_table(&mut self) {
        if let Some(table) = self.stack.iter().rposition(|open| open.tag == "table") {
            self.pop_to(table);
            self.layout += 1 + self.nested;
            self.nested = 0;
            self.end_aside();
        }
    }

    fn open_row(&mut self) {
        if self.nested > 0 || self.layout > 0 {
            self.end_block();
            return;
        }
        let Some(table) = self.stack.iter().rposition(|open| open.tag == "table") else {
            return;
        };
        self.pop_to(table + 1);
        if self.stack[table].begun {
            self.cut(false);
        } else {
            self.stack[table].begun = true;
            self.out.push_str("<table>");
        }
        self.push("tr", "tr", "");
    }

    fn open_cell(&mut self, name: &str, attributes: &Attributes) {
        if self.nested > 0 || self.layout > 0 {
            self.end_block();
            return;
        }
        let Some(table) = self.stack.iter().rposition(|open| open.tag == "table") else {
            return;
        };
        if !self.stack[table..].iter().any(|open| open.tag == "tr") {
            self.open_row();
        }
        while self.stack.last().is_some_and(|open| open.tag != "tr") {
            self.pop();
        }
        let mut written = String::new();
        for reach in ["colspan", "rowspan"] {
            if let Some(value) = attributes.number(reach).filter(|value| *value > 1) {
                written.push_str(&format!(" {reach}=\"{value}\""));
            }
        }
        self.push(name, if name == "th" { "th" } else { "td" }, &written);
    }

    /// Finishes a row, once it is known what was in it.
    fn end_row(&mut self, open: &Open) {
        let row = self.out[open.inside..].to_owned();
        let cells = row.matches("</td>").count() + row.matches("</th>").count();
        let empty = Tokens::new(&row).all(|token| match token {
            Token::Text(text) => text.trim().is_empty(),
            Token::Open(inside) => tag_name(inside) != "math",
            Token::Close(_) => true,
        });
        self.fresh = true;
        if cells == 0 || empty {
            self.out.truncate(open.at);
            return;
        }
        if cells == 1 && row.contains("colspan=") {
            // One cell across the whole table is a line of its own: the name
            // of the group of rows under it, or a note on them. Kept in the
            // table it would be squeezed into the first column.
            let from = row.find('>').map_or(0, |end| end + 1);
            let to = row.rfind("</t").unwrap_or(row.len());
            let words = row[from..to].to_owned();
            self.out.truncate(open.at);
            self.close_table();
            self.out.push_str("<p>");
            if row.starts_with("<th") {
                self.out.push_str("<b>");
                self.out
                    .push_str(&words.replace("<b>", "").replace("</b>", ""));
                self.out.push_str("</b>");
            } else {
                self.out.push_str(&words);
            }
            self.out.push_str("</p><table>");
            return;
        }
        if row.contains("<td") && row.contains("<th") {
            let said = |cells: &str| {
                Tokens::new(cells)
                    .any(|token| matches!(token, Token::Text(text) if !text.trim().is_empty()))
            };
            if row
                .split_once("</th>")
                .is_some_and(|(_, rest)| !said(rest) && !rest.contains("<math"))
            {
                // A label with nothing beside it, whose value was a picture
                // or was left out.
                self.out.truncate(open.at);
                return;
            }
            // The label of a row is not the heading of a column, and one
            // heading cell would have the whole row set as headings.
            self.out.truncate(open.inside);
            self.out
                .push_str(&row.replace("<th", "<td").replace("</th>", "</td>"));
        }
        self.out.push_str("</tr>");
    }

    /// Takes a finished box of facts out of the page, to be put back after
    /// the introduction.
    fn end_aside(&mut self) {
        if let Some((depth, from)) = self.aside_from {
            if self.stack.len() <= depth {
                self.aside_from = None;
                self.aside.push_str(&self.out[from..]);
                self.out.truncate(from);
                self.fresh = true;
            }
        }
    }

    fn place_aside(&mut self) {
        if !self.aside.is_empty() && self.stack.is_empty() {
            self.cut(false);
            let aside = std::mem::take(&mut self.aside);
            self.out.push_str(&aside);
            self.fresh = true;
        }
    }

    fn picture(&mut self, attributes: &Attributes) {
        let small = |name| attributes.number(name).is_some_and(|size| size < 40);
        let Some(source) = attributes
            .get("src")
            .or_else(|| attributes.get("data-src"))
            .map(str::trim)
            .filter(|source| !source.is_empty() && !small("width") && !small("height"))
        else {
            return;
        };
        let alt = one_line(attributes.get("alt").unwrap_or_default());
        let Some(name) = self.resolve.picture(source) else {
            return;
        };
        let mut written = String::from("<img src=\"");
        escape_value(&mut written, &name);
        written.push_str("\" alt=\"");
        escape_value(&mut written, &alt);
        written.push_str("\">");
        if self.inside("table") {
            self.pictures.push_str(&written);
            return;
        }
        // A picture stands between blocks, so the paragraph it was written in
        // ends before it.
        self.end_block();
        if matches!(self.block(), "" | "blockquote") {
            self.cut(false);
        }
        self.out.push_str(&written);
        self.fresh = true;
        self.space = false;
    }

    fn close(&mut self, name: &str) {
        if self.inside("pre") {
            if name == "pre" {
                self.close_from(name, 0);
            }
            return;
        }
        match name {
            "table" => {
                if self.nested > 0 {
                    self.nested -= 1;
                    self.end_block();
                } else if self.layout > 0 {
                    self.layout -= 1;
                    self.end_block();
                } else {
                    self.close_from(name, 0);
                    self.end_aside();
                }
            }
            "tr" | "td" | "th" if self.nested > 0 || self.layout > 0 => self.end_block(),
            "a" => {
                self.link = None;
                self.close_from(name, self.floor());
            }
            "p" | "div" | "section" | "figure" | "article" | "header" | "aside" => {
                self.close_from(name, self.floor());
                self.end_block();
            }
            "li" | "dd" | "dt" | "ul" | "ol" | "dl" | "menu" if self.in_cell() => {
                self.cell_gap(" ");
            }
            _ => self.close_from(name, self.floor()),
        }
    }

    /// How far down an end tag may reach: never out of the cell or the table
    /// it is written in.
    fn floor(&self) -> usize {
        self.stack
            .iter()
            .rposition(|open| is_cell(open.tag) || matches!(open.tag, "tr" | "table"))
            .unwrap_or(0)
    }

    fn close_from(&mut self, name: &str, floor: usize) {
        if let Some(at) = self.stack[floor..]
            .iter()
            .rposition(|open| open.source == name)
        {
            self.pop_to(floor + at);
        }
    }

    fn finish(mut self) -> Page {
        self.pop_to(0);
        self.end_aside();
        if !self.aside.is_empty() {
            let aside = std::mem::take(&mut self.aside);
            self.out.push_str(&aside);
        }
        self.page.html = self.out;
        self.page
    }
}

#[cfg(test)]
mod tests;
