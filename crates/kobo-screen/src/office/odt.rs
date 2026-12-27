//! Documents in the open format, which `LibreOffice` and others write.

use super::{add, page, together, Part};
use crate::pdf::layout::Run;
use kobo_doc::zip::Archive;
use roxmltree::{Document, Node};
use std::collections::HashMap;

/// How a style has words set, where it says.
#[derive(Clone, Default)]
struct Style {
    parent: String,
    is_bold: Option<bool>,
    is_italic: Option<bool>,
    raised: i8,
    is_hidden: bool,
}

struct Reader {
    styles: HashMap<String, Style>,
    /// Lists that are numbered, by the names of their styles and how deep.
    numbered: Vec<(String, usize)>,
    parts: Vec<Part>,
    notes: Vec<Part>,
}

pub(super) fn parts(archive: &Archive) -> Option<Vec<Part>> {
    let content = page(archive, "content.xml")?;
    let content = Document::parse(&content).ok()?;
    let mut reader = Reader {
        styles: HashMap::new(),
        numbered: Vec::new(),
        parts: Vec::new(),
        notes: Vec::new(),
    };
    if let Some(styles) = page(archive, "styles.xml") {
        if let Ok(styles) = Document::parse(&styles) {
            reader.learn(styles.root());
        }
    }
    reader.learn(content.root());
    let mut all = content.descendants();
    let body = all.find(|node| is(*node, "text") && node.parent().is_some_and(|up| is(up, "body")));
    reader.read(body?, 0, "");
    let Reader {
        mut parts,
        mut notes,
        ..
    } = reader;
    parts.append(&mut notes);
    Some(parts)
}

fn is(node: Node, name: &str) -> bool {
    node.tag_name().name() == name
}

/// The value of an attribute, whatever it is one of.
fn value<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    let mut all = node.attributes();
    all.find(|attribute| attribute.name() == name)
        .map(|attribute| attribute.value())
}

impl Reader {
    fn learn(&mut self, root: Node) {
        for node in root.descendants() {
            let Some(name) = value(node, "name") else {
                continue;
            };
            if is(node, "style") {
                let mut style = Style {
                    parent: value(node, "parent-style-name")
                        .unwrap_or_default()
                        .to_owned(),
                    ..Style::default()
                };
                let set = node.children().find(|child| is(*child, "text-properties"));
                if let Some(set) = set {
                    let weight = value(set, "font-weight");
                    style.is_bold = weight.map(|weight| {
                        weight == "bold" || weight.parse::<u32>().is_ok_and(|weight| weight >= 600)
                    });
                    style.is_italic =
                        value(set, "font-style").map(|slant| matches!(slant, "italic" | "oblique"));
                    let position = value(set, "text-position").unwrap_or_default();
                    style.raised = match position.split_whitespace().next() {
                        Some("super") => 1,
                        Some("sub") => -1,
                        Some(by) => {
                            let by: f64 = by.trim_end_matches('%').parse().unwrap_or(0.0);
                            i8::from(by > 0.0) - i8::from(by < 0.0)
                        }
                        None => 0,
                    };
                    style.is_hidden = value(set, "display") == Some("none");
                }
                self.styles.insert(name.to_owned(), style);
            } else if is(node, "list-style") {
                for level in node.children() {
                    let depth = value(level, "level").and_then(|level| level.parse().ok());
                    if let Some(depth) = depth.filter(|_| is(level, "list-level-style-number")) {
                        self.numbered.push((name.to_owned(), depth));
                    }
                }
            }
        }
    }

    /// Adds what a style, and those it is made from, say to how words are set.
    fn set(&self, name: &str, before: &Run) -> Option<Run> {
        let mut out = before.clone();
        let (mut is_bold, mut is_italic) = (None, None);
        let mut next = name;
        for _ in 0..12 {
            let Some(style) = self.styles.get(next) else {
                break;
            };
            if style.is_hidden {
                return None;
            }
            is_bold = is_bold.or(style.is_bold);
            is_italic = is_italic.or(style.is_italic);
            if out.raised == 0 {
                out.raised = style.raised;
            }
            next = &style.parent;
        }
        out.is_bold = is_bold.unwrap_or(out.is_bold);
        out.is_italic = is_italic.unwrap_or(out.is_italic);
        Some(out)
    }

    /// Reads what is in a part of the body. `list` is the style of the list
    /// that it is in, and `depth` how many lists that is.
    fn read(&mut self, node: Node, depth: usize, list: &str) {
        for child in node.children() {
            match child.tag_name().name() {
                "h" => {
                    let level = value(child, "outline-level").and_then(|level| level.parse().ok());
                    let runs = self.runs(child);
                    self.parts.push(Part::Heading(level.unwrap_or(1), runs));
                }
                "p" => self.paragraph(child, depth, list),
                "list" => {
                    let own = value(child, "style-name").unwrap_or(list);
                    for item in child.children().filter(Node::is_element) {
                        self.read(item, depth + 1, own);
                    }
                }
                "table" => {
                    let table = self.table(child);
                    self.parts.push(table);
                }
                // A list of the parts of a document says on which page of
                // paper each is.
                "table-of-content" | "tracked-changes" | "annotation" | "sequence-decls" => {}
                _ if child.is_element() => self.read(child, depth, list),
                _ => {}
            }
        }
    }

    fn paragraph(&mut self, node: Node, depth: usize, list: &str) {
        let pictures = self.parts.len();
        let runs = self.runs(node);
        let style = value(node, "style-name").unwrap_or_default();
        let part = if depth > 0 {
            let is_numbered = self.numbered.contains(&(list.to_owned(), depth));
            Part::Item(depth - 1, is_numbered, runs)
        } else if self.is_from(style, "Title") {
            Part::Heading(1, runs)
        } else {
            Part::Paragraph(runs)
        };
        // Its pictures come after its words.
        self.parts.insert(pictures, part);
    }

    fn is_from(&self, style: &str, named: &str) -> bool {
        let mut next = style;
        for _ in 0..12 {
            if next == named {
                return true;
            }
            match self.styles.get(next) {
                Some(style) => next = &style.parent,
                None => return false,
            }
        }
        false
    }

    fn table(&mut self, node: Node) -> Part {
        let mut rows = Vec::new();
        let all = node.descendants().filter(|row| is(*row, "table-row"));
        // The rows of a table in one of its cells are that one's.
        let is_own = |row: &Node| {
            let mut above = row.ancestors().skip(1);
            above.find(|up| is(*up, "table")) == Some(node)
        };
        for row in all.filter(is_own) {
            let cells = row.children().filter(|cell| is(*cell, "table-cell"));
            let mut out = Vec::new();
            for cell in cells {
                let before = std::mem::take(&mut self.parts);
                self.read(cell, 0, "");
                out.push(together(std::mem::replace(&mut self.parts, before)));
            }
            rows.push(out);
        }
        Part::Table(rows)
    }

    fn runs(&mut self, node: Node) -> Vec<Run> {
        let mut out = Vec::new();
        let style = value(node, "style-name").unwrap_or_default();
        if let Some(set) = self.set(style, &Run::default()) {
            self.words(node, &set, &mut out);
        }
        out
    }

    fn words(&mut self, node: Node, set: &Run, out: &mut Vec<Run>) {
        for child in node.children() {
            if let Some(words) = child.text().filter(|_| child.is_text()) {
                // Space between two words is one space however it is written.
                let starts = words.starts_with(char::is_whitespace);
                let ends = words.ends_with(char::is_whitespace);
                let middle = words.split_whitespace().collect::<Vec<_>>().join(" ");
                let before = if starts { " " } else { "" };
                let after = if ends && !middle.is_empty() { " " } else { "" };
                add(out, &format!("{before}{middle}{after}"), set);
                continue;
            }
            match child.tag_name().name() {
                "span" => {
                    let style = value(child, "style-name").unwrap_or_default();
                    if let Some(set) = self.set(style, set) {
                        self.words(child, &set, out);
                    }
                }
                "a" => {
                    let address = value(child, "href").unwrap_or_default();
                    let link = if address.starts_with("http") {
                        address
                    } else {
                        ""
                    };
                    let set = Run {
                        link: link.to_owned(),
                        ..set.clone()
                    };
                    self.words(child, &set, out);
                }
                "s" | "tab" => add(out, " ", set),
                "line-break" => add(out, "\n", set),
                "note" => self.note(child, set, out),
                "frame" => self.frame(child),
                "annotation" | "tracked-changes" | "annotation-end" => {}
                _ => self.words(child, set, out),
            }
        }
    }

    fn note(&mut self, node: Node, set: &Run, out: &mut Vec<Run>) {
        let part = |name: &str| node.children().find(|child| is(*child, name));
        let mark = part("note-citation")
            .and_then(|mark| mark.text())
            .unwrap_or("*");
        let raised = Run {
            raised: 1,
            ..set.clone()
        };
        add(out, mark, &raised);
        let Some(body) = part("note-body") else {
            return;
        };
        let before = std::mem::take(&mut self.parts);
        self.read(body, 0, "");
        let words = together(std::mem::replace(&mut self.parts, before));
        let mut runs = Vec::new();
        add(&mut runs, &format!("{mark} "), &Run::default());
        for run in words {
            add(&mut runs, &run.text, &run);
        }
        self.notes.push(Part::Note(runs));
    }

    fn frame(&mut self, node: Node) {
        let images = node.children().filter(|child| is(*child, "image"));
        let names: Vec<String> = images
            .filter_map(|image| value(image, "href"))
            .map(|name| name.trim_start_matches("./").to_owned())
            .collect();
        if names.is_empty() {
            // A box of words set beside the text.
            for child in node.children().filter(|child| is(*child, "text-box")) {
                self.read(child, 0, "");
            }
        } else {
            self.parts.push(Part::Picture(names));
        }
    }
}
