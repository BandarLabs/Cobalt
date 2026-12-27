//! Finding the order a manual is meant to be read in.
//!
//! The two generators most documentation is made with both write their
//! contents into their pages: mdBook as one list, Sphinx as a list on each
//! page of the pages under it. Any other folder is read in the order of its
//! files.

use crate::clean::region;
use crate::markup::{is_raw, tag_name, Attributes, Token, Tokens};
use crate::pack::{one_line, Entry, MAX_CONTENTS_ENTRIES};
use kobo_html::decode_entities;
use std::collections::BTreeSet;

/// The pages of a folder, as the tree needs to know them.
pub(crate) trait Pages {
    /// The number of the page an address on the page at `base` leads to, and
    /// the heading it names.
    fn page(&self, base: &str, address: &str) -> Option<(u32, String)>;
    /// The path of a page.
    fn path(&self, page: u32) -> &str;
    /// Its title.
    fn title(&self, page: u32) -> &str;
    /// Its markup, whole.
    fn source(&self, page: u32) -> String;
    fn count(&self) -> u32;
}

/// The contents of a manual.
///
/// `outline` is the file that holds nothing but the contents, which newer
/// mdBooks write once instead of on every page.
pub(crate) fn tree(pages: &dyn Pages, front: Option<u32>, outline: Option<&str>) -> Vec<Entry> {
    let mut out = Vec::new();
    if let Some(outline) = outline {
        chapters(outline, "toc.html", pages, &mut out);
    }
    if out.is_empty() {
        if let Some(front) = front {
            chapters(&pages.source(front), pages.path(front), pages, &mut out);
        }
    }
    if out.is_empty() {
        if let Some(front) = front {
            let mut seen = BTreeSet::from([front]);
            out.push(entry(0, front, "", pages.title(front)));
            toctree(pages, front, 0, &mut seen, &mut out);
            if out.len() == 1 {
                out.clear();
            }
        }
    }
    if out.is_empty() {
        return by_folder(pages, front);
    }
    let reached: BTreeSet<u32> = out.iter().filter_map(|entry| entry.article).collect();
    let rest: Vec<u32> = (0..pages.count())
        .filter(|page| !reached.contains(page))
        .collect();
    if !rest.is_empty() {
        out.push(heading(0, "Other pages"));
        out.extend(
            rest.iter()
                .map(|page| entry(1, *page, "", pages.title(*page))),
        );
    }
    out.truncate(MAX_CONTENTS_ENTRIES);
    out
}

fn entry(depth: u8, page: u32, fragment: &str, title: &str) -> Entry {
    Entry {
        depth,
        article: Some(page),
        fragment: fragment.to_owned(),
        title: title.to_owned(),
    }
}

fn heading(depth: u8, title: &str) -> Entry {
    Entry {
        depth,
        title: title.to_owned(),
        ..Entry::default()
    }
}

/// Reads an mdBook's list of chapters.
fn chapters(source: &str, base: &str, pages: &dyn Pages, out: &mut Vec<Entry>) {
    let mut tokens = Tokens::new(source);
    // How many lists deep the reading is, once it is inside the chapters.
    let mut depth = 0u8;
    let mut under = 0u8;
    while let Some(token) = tokens.next() {
        match token {
            Token::Open(inside) => {
                let name = tag_name(inside);
                if is_raw(&name) {
                    tokens.skip_raw(&name);
                    continue;
                }
                let attributes = Attributes::read(inside);
                match name.as_str() {
                    "ol" if depth > 0 || attributes.has_class(&["chapter"]) => {
                        depth = depth.saturating_add(1);
                    }
                    "li" if depth > 0 && attributes.has_class(&["part-title"]) => {
                        let title = words_of(&mut tokens, "li");
                        if !title.is_empty() {
                            out.push(heading(0, &title));
                            under = 1;
                        }
                    }
                    "a" if depth > 0 => {
                        let title = words_of(&mut tokens, "a");
                        let Some(href) = attributes.get("href") else {
                            continue;
                        };
                        if let Some((page, fragment)) = pages.page(base, href) {
                            let title = if title.is_empty() {
                                pages.title(page)
                            } else {
                                title.as_str()
                            };
                            out.push(entry(depth - 1 + under, page, &fragment, title));
                        }
                    }
                    _ => {}
                }
            }
            Token::Close(inside) if depth > 0 && tag_name(inside) == "ol" => {
                depth -= 1;
                if depth == 0 {
                    return;
                }
            }
            Token::Close(_) | Token::Text(_) => {}
        }
    }
}

/// Reads the pages Sphinx lists under `page`, and the pages under those.
fn toctree(
    pages: &dyn Pages,
    page: u32,
    depth: u8,
    seen: &mut BTreeSet<u32>,
    out: &mut Vec<Entry>,
) {
    if depth > 8 || out.len() >= MAX_CONTENTS_ENTRIES {
        return;
    }
    let source = pages.source(page);
    let mut found = listed(region(&source).1);
    if found.is_empty() && depth == 0 {
        // A front page may hide its list and leave it to the menu beside it.
        found = listed(&source);
    }
    let mut under = depth;
    for line in found {
        match line {
            Listed::Caption(title) => {
                out.push(heading(depth, &title));
                under = depth + 1;
            }
            Listed::Page(href, title) => {
                let Some((child, _)) = pages.page(pages.path(page), &href) else {
                    continue;
                };
                if seen.insert(child) {
                    out.push(entry(under, child, "", &title));
                    toctree(pages, child, under + 1, seen, out);
                }
            }
        }
    }
    // A caption over nothing says nothing.
    while out.last().is_some_and(|entry| entry.article.is_none()) {
        out.pop();
    }
}

enum Listed {
    Caption(String),
    Page(String, String),
}

/// The first level of every list of pages in some markup.
fn listed(source: &str) -> Vec<Listed> {
    let mut out = Vec::new();
    let mut tokens = Tokens::new(source);
    while let Some(token) = tokens.next() {
        let Token::Open(inside) = token else { continue };
        let name = tag_name(inside);
        if is_raw(&name) {
            tokens.skip_raw(&name);
            continue;
        }
        let attributes = Attributes::read(inside);
        if name == "span" && attributes.has_class(&["caption-text"]) {
            // Pictures have captions of the same class, and are not over a
            // list. One that is followed by another replaces it.
            let title = words_of(&mut tokens, "span");
            if let Some(Listed::Caption(last)) = out.last_mut() {
                *last = title;
            } else {
                out.push(Listed::Caption(title));
            }
        } else if name == "li" && attributes.has_class(&["toctree-l1"]) {
            for token in tokens.by_ref() {
                let Token::Open(inside) = token else { continue };
                if tag_name(inside) == "a" {
                    if let Some(href) = Attributes::read(inside).get("href") {
                        out.push(Listed::Page(href.to_owned(), String::new()));
                    }
                    break;
                }
            }
            if let Some(Listed::Page(_, title)) = out.last_mut() {
                if title.is_empty() {
                    *title = words_of(&mut tokens, "a");
                }
            }
        }
    }
    if matches!(out.last(), Some(Listed::Caption(_))) {
        out.pop();
    }
    out
}

/// The words up to the end of the element just opened.
fn words_of(tokens: &mut Tokens, name: &str) -> String {
    let mut out = String::new();
    let mut deep = 1usize;
    for token in tokens.by_ref() {
        match token {
            Token::Text(text) => out.push_str(&decode_entities(text)),
            Token::Open(inside) if tag_name(inside) == name => deep += 1,
            Token::Close(inside) if tag_name(inside) == name => {
                deep -= 1;
                if deep == 0 {
                    break;
                }
            }
            Token::Open(_) | Token::Close(_) => {}
        }
    }
    one_line(&out)
}

/// Lists the pages as their files lie, each folder over what is in it, after
/// the page the manual opens on.
fn by_folder(pages: &dyn Pages, front: Option<u32>) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    let mut open: Vec<String> = Vec::new();
    let others = (0..pages.count()).filter(|page| Some(*page) != front);
    for page in front.into_iter().chain(others) {
        let path = pages.path(page);
        let mut folders: Vec<String> = path.split('/').map(str::to_owned).collect();
        folders.pop();
        let shared = open
            .iter()
            .zip(&folders)
            .take_while(|(left, right)| left == right)
            .count();
        for (depth, folder) in folders.iter().enumerate().skip(shared) {
            let depth = u8::try_from(depth).unwrap_or(u8::MAX);
            out.push(heading(depth, &folder.replace(['_', '-'], " ")));
        }
        let depth = u8::try_from(folders.len()).unwrap_or(u8::MAX);
        out.push(entry(depth, page, "", pages.title(page)));
        open = folders;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder held in memory: each page's path, title and markup.
    struct Shelf(Vec<(&'static str, &'static str, &'static str)>);

    impl Pages for Shelf {
        fn page(&self, _base: &str, address: &str) -> Option<(u32, String)> {
            let (path, fragment) = address.split_once('#').unwrap_or((address, ""));
            let at = self.0.iter().position(|(known, ..)| *known == path)?;
            Some((u32::try_from(at).ok()?, fragment.to_owned()))
        }
        fn path(&self, page: u32) -> &str {
            self.0[page as usize].0
        }
        fn title(&self, page: u32) -> &str {
            self.0[page as usize].1
        }
        fn source(&self, page: u32) -> String {
            self.0[page as usize].2.to_owned()
        }
        fn count(&self) -> u32 {
            u32::try_from(self.0.len()).unwrap_or(0)
        }
    }

    fn said(entries: &[Entry]) -> Vec<String> {
        entries
            .iter()
            .map(|entry| {
                let page = entry
                    .article
                    .map_or("-".to_owned(), |page| page.to_string());
                format!("{} {page} {}", entry.depth, entry.title)
            })
            .collect()
    }

    #[test]
    fn an_mdbook_is_read_in_the_order_of_its_chapters() {
        let outline = "<ol class=\"chapter\"><li class=\"chapter-item\">\
            <a href=\"intro.html\">Introduction</a></li><li class=\"part-title\">User guide</li>\
            <li class=\"chapter-item\"><a href=\"install.html\"><strong>1.</strong> Installing</a>\
            <a class=\"toggle\"><div>x</div></a></li><li><ol class=\"section\"><li>\
            <a href=\"build.html\"><strong>1.1.</strong> Building</a></li></ol></li></ol>\
            <a href=\"lost.html\">not a chapter</a>";
        let shelf = Shelf(vec![
            ("build.html", "Building", ""),
            ("install.html", "Installing", ""),
            ("intro.html", "Introduction", ""),
            ("lost.html", "Lost", ""),
        ]);
        assert_eq!(
            said(&tree(&shelf, Some(2), Some(outline))),
            [
                "0 2 Introduction",
                "0 - User guide",
                "1 1 1. Installing",
                "2 0 1.1. Building",
                "0 - Other pages",
                "1 3 Lost",
            ]
        );
    }

    #[test]
    fn a_sphinx_manual_is_followed_from_page_to_page() {
        let shelf = Shelf(vec![
            (
                "index.html",
                "Welcome",
                "<div role=\"main\"><div class=\"toctree-wrapper\"><p class=\"caption\">\
                 <span class=\"caption-text\">Guide</span></p><ul>\
                 <li class=\"toctree-l1\"><a href=\"a.html\">First</a><ul>\
                 <li class=\"toctree-l2\"><a href=\"a.html#part\">Part</a></li></ul></li>\
                 </ul></div></div>",
            ),
            (
                "a.html",
                "First",
                "<div role=\"main\"><li class=\"toctree-l1\"><a href=\"b.html\">Second</a></li>\
                 <li class=\"toctree-l1\"><a href=\"index.html\">Back</a></li></div>",
            ),
            ("b.html", "Second", "<div role=\"main\"></div>"),
        ]);
        assert_eq!(
            said(&tree(&shelf, Some(0), None)),
            ["0 0 Welcome", "0 - Guide", "1 1 First", "2 2 Second"]
        );
    }

    #[test]
    fn any_other_folder_is_read_as_its_files_lie() {
        let shelf = Shelf(vec![
            ("api/list.html", "List", ""),
            ("api/more/map.html", "Map", ""),
            ("index.html", "Home", "<p>Hello</p>"),
        ]);
        assert_eq!(
            said(&tree(&shelf, Some(2), None)),
            ["0 2 Home", "0 - api", "1 0 List", "1 - more", "2 1 Map"]
        );
    }
}
