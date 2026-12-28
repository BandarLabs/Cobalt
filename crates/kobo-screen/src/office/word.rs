//! Documents in the format Word writes.

use super::{add, page, together, Part};
use crate::pdf::layout::Run;
use kobo_doc::zip::Archive;
use roxmltree::{Document, Node};
use std::collections::{HashMap, HashSet};

/// How a style has words set, where it says, and what kind of paragraph it is.
#[derive(Clone, Default)]
struct Style {
    parent: String,
    is_bold: Option<bool>,
    is_italic: Option<bool>,
    level: Option<usize>,
    /// The list its paragraphs are items of.
    list: Option<String>,
}

#[derive(Default)]
struct Reader {
    styles: HashMap<String, Style>,
    /// The lists and levels that are numbered.
    numbered: HashSet<(String, usize)>,
    /// Where in the file or on the web each name leads.
    links: HashMap<String, String>,
    /// The notes, by their numbers in the file.
    notes: HashMap<String, Vec<Run>>,
    parts: Vec<Part>,
    /// The notes there have been marks of, in order.
    noted: Vec<Part>,
}

pub(super) fn parts(archive: &Archive) -> Option<Vec<Part>> {
    let content = page(archive, "word/document.xml")?;
    let content = Document::parse(&content).ok()?;
    let mut reader = Reader::default();
    let mut learn = |name: &str, learn: fn(&mut Reader, Node)| {
        if let Some(page) = page(archive, name) {
            if let Ok(page) = Document::parse(&page) {
                learn(&mut reader, page.root_element());
            }
        }
    };
    learn("word/styles.xml", Reader::learn_styles);
    learn("word/numbering.xml", Reader::learn_numbers);
    learn("word/footnotes.xml", |reader, root| {
        reader.learn_notes(root, "footnote");
    });
    learn("word/endnotes.xml", |reader, root| {
        reader.learn_notes(root, "endnote");
    });
    // After the notes, whose own links have the same names as the text's.
    learn("word/_rels/document.xml.rels", Reader::learn_links);
    let body = child(content.root_element(), "body")?;
    reader.read(body);
    let Reader {
        mut parts,
        mut noted,
        ..
    } = reader;
    parts.append(&mut noted);
    Some(parts)
}

fn is(node: Node, name: &str) -> bool {
    node.tag_name().name() == name
}

fn child<'a, 'b>(node: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    node.children().find(|child| is(*child, name))
}

/// The value of an attribute, whatever it is one of.
fn value<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    let mut all = node.attributes();
    all.find(|attribute| attribute.name() == name)
        .map(|attribute| attribute.value())
}

/// The value of something that has only that, a level down.
fn of<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    value(child(node, name)?, "val")
}

/// Whether something is on, where it is said at all.
fn is_on(node: Node, name: &str) -> Option<bool> {
    let own = child(node, name)?;
    Some(!matches!(
        value(own, "val"),
        Some("0" | "false" | "off" | "none")
    ))
}

impl Reader {
    fn learn_styles(&mut self, root: Node) {
        for node in root.children().filter(|node| is(*node, "style")) {
            let Some(id) = value(node, "styleId") else {
                continue;
            };
            let name = of(node, "name").unwrap_or_default().to_lowercase();
            let level = match name.strip_prefix("heading ") {
                Some(level) => level.parse().ok(),
                None => (name == "title").then_some(1),
            };
            let set = child(node, "rPr");
            let list = child(node, "pPr").and_then(|own| child(own, "numPr"));
            self.styles.insert(
                id.to_owned(),
                Style {
                    parent: of(node, "basedOn").unwrap_or_default().to_owned(),
                    is_bold: set.and_then(|set| is_on(set, "b")),
                    is_italic: set.and_then(|set| is_on(set, "i")),
                    level,
                    list: list.and_then(|list| of(list, "numId")).map(str::to_owned),
                },
            );
        }
    }

    fn learn_numbers(&mut self, root: Node) {
        let mut kinds: HashSet<(&str, usize)> = HashSet::new();
        for list in root.children().filter(|node| is(*node, "abstractNum")) {
            let id = value(list, "abstractNumId").unwrap_or_default();
            for level in list.children().filter(|node| is(*node, "lvl")) {
                let depth = value(level, "ilvl").and_then(|depth| depth.parse().ok());
                let is_numbered = !matches!(of(level, "numFmt"), Some("bullet" | "none") | None);
                if let Some(depth) = depth.filter(|_| is_numbered) {
                    kinds.insert((id, depth));
                }
            }
        }
        for list in root.children().filter(|node| is(*node, "num")) {
            let id = value(list, "numId").unwrap_or_default();
            let kind = of(list, "abstractNumId").unwrap_or_default();
            let levels = kinds.iter().filter(|(own, _)| *own == kind);
            self.numbered
                .extend(levels.map(|(_, depth)| (id.to_owned(), *depth)));
        }
    }

    fn learn_notes(&mut self, root: Node, kind: &str) {
        for note in root.children().filter(|node| is(*node, kind)) {
            let Some(id) = value(note, "id") else {
                continue;
            };
            self.read(note);
            let words = together(std::mem::take(&mut self.parts));
            self.notes.insert(format!("{kind}{id}"), words);
        }
    }

    fn learn_links(&mut self, root: Node) {
        for link in root.children().filter(Node::is_element) {
            if let (Some(id), Some(target)) = (value(link, "Id"), value(link, "Target")) {
                self.links.insert(id.to_owned(), target.to_owned());
            }
        }
    }

    fn styled<T>(&self, name: &str, ask: impl Fn(&Style) -> Option<T>) -> Option<T> {
        let mut next = name;
        for _ in 0..12 {
            let style = self.styles.get(next)?;
            if let Some(said) = ask(style) {
                return Some(said);
            }
            next = &style.parent;
        }
        None
    }

    fn read(&mut self, node: Node) {
        for child in node.children() {
            match child.tag_name().name() {
                "p" => self.paragraph(child),
                "tbl" => {
                    let table = self.table(child);
                    self.parts.push(table);
                }
                // A list of the parts of a document says on which page of
                // paper each is.
                "sdt" if is_contents(child) => {}
                "del" | "moveFrom" | "sectPr" => {}
                _ if child.is_element() => self.read(child),
                _ => {}
            }
        }
    }

    fn paragraph(&mut self, node: Node) {
        let about = child(node, "pPr");
        let style = about
            .and_then(|about| of(about, "pStyle"))
            .unwrap_or_default();
        let outline = about.and_then(|about| of(about, "outlineLvl"));
        let outline = outline
            .and_then(|level| level.parse::<usize>().ok())
            .filter(|level| *level < 9)
            .map(|level| level + 1);
        let level = self.styled(style, |style| style.level).or(outline);
        let set = Run {
            is_bold: self.styled(style, |style| style.is_bold) == Some(true),
            is_italic: self.styled(style, |style| style.is_italic) == Some(true),
            ..Run::default()
        };
        let own = about.and_then(|about| child(about, "numPr"));
        let list = own
            .and_then(|own| of(own, "numId").map(str::to_owned))
            .or_else(|| self.styled(style, |style| style.list.clone()))
            // A list of this number is none at all.
            .filter(|list| list != "0");
        let depth = own
            .and_then(|own| of(own, "ilvl"))
            .and_then(|depth| depth.parse().ok())
            .unwrap_or(0);
        let pictures = self.parts.len();
        let mut runs = Vec::new();
        self.words(node, &set, &mut runs);
        let part = match (level, list) {
            (Some(level), _) => Part::Heading(level, runs),
            (None, Some(list)) => {
                let is_numbered = self.numbered.contains(&(list, depth));
                Part::Item(depth, is_numbered, runs)
            }
            (None, None) => Part::Paragraph(runs),
        };
        // Its pictures come after its words.
        self.parts.insert(pictures, part);
    }

    fn table(&mut self, node: Node) -> Part {
        let mut rows = Vec::new();
        for row in node.children().filter(|row| is(*row, "tr")) {
            let mut out = Vec::new();
            for cell in row.children().filter(|cell| is(*cell, "tc")) {
                let before = std::mem::take(&mut self.parts);
                self.read(cell);
                out.push(together(std::mem::replace(&mut self.parts, before)));
            }
            rows.push(out);
        }
        Part::Table(rows)
    }

    fn words(&mut self, node: Node, set: &Run, out: &mut Vec<Run>) {
        for child in node.children() {
            match child.tag_name().name() {
                "r" => self.run(child, set, out),
                "hyperlink" => {
                    let link = value(child, "id").and_then(|id| self.links.get(id));
                    let link = link.filter(|link| link.starts_with("http"));
                    let set = Run {
                        link: link.cloned().unwrap_or_default(),
                        ..set.clone()
                    };
                    self.words(child, &set, out);
                }
                "oMath" | "oMathPara" => {
                    let set = Run {
                        is_italic: true,
                        ..set.clone()
                    };
                    let all = child.descendants().filter(|node| is(*node, "t"));
                    for words in all.filter_map(|node| node.text()) {
                        add(out, words, &set);
                    }
                }
                "pPr" | "del" | "moveFrom" => {}
                _ if child.is_element() => self.words(child, set, out),
                _ => {}
            }
        }
    }

    fn run(&mut self, node: Node, set: &Run, out: &mut Vec<Run>) {
        let mut set = set.clone();
        if let Some(own) = child(node, "rPr") {
            if is_on(own, "vanish") == Some(true) {
                return;
            }
            let style = of(own, "rStyle").unwrap_or_default();
            let is_bold = is_on(own, "b").or_else(|| self.styled(style, |style| style.is_bold));
            let is_italic = is_on(own, "i").or_else(|| self.styled(style, |style| style.is_italic));
            set.is_bold = is_bold.unwrap_or(set.is_bold);
            set.is_italic = is_italic.unwrap_or(set.is_italic);
            set.raised = match of(own, "vertAlign") {
                Some("superscript") => 1,
                Some("subscript") => -1,
                _ => 0,
            };
        }
        for part in node.children() {
            match part.tag_name().name() {
                "t" => {
                    let words = part.text().unwrap_or_default().replace('\n', " ");
                    add(out, &words, &set);
                }
                "tab" => add(out, " ", &set),
                "br" | "cr" => add(out, "\n", &set),
                "noBreakHyphen" => add(out, "-", &set),
                "footnoteReference" => self.note(part, "footnote", &set, out),
                "endnoteReference" => self.note(part, "endnote", &set, out),
                "drawing" | "pict" | "AlternateContent" => self.drawing(part),
                _ => {}
            }
        }
    }

    fn note(&mut self, node: Node, kind: &str, set: &Run, out: &mut Vec<Run>) {
        let id = value(node, "id").unwrap_or_default();
        let words = self.notes.get(&format!("{kind}{id}")).cloned();
        let Some(words) = words else {
            return;
        };
        let mark = (self.noted.len() + 1).to_string();
        let raised = Run {
            raised: 1,
            ..set.clone()
        };
        add(out, &mark, &raised);
        let mut runs = Vec::new();
        add(&mut runs, &format!("{mark} "), &Run::default());
        for run in words {
            add(&mut runs, &run.text, &run);
        }
        self.noted.push(Part::Note(runs));
    }

    fn drawing(&mut self, node: Node) {
        // The same thing may be there again for older programs.
        let own = child(node, "Choice").unwrap_or(node);
        let pictures = own
            .descendants()
            .filter_map(|part| match part.tag_name().name() {
                "blip" => value(part, "embed"),
                "imagedata" => value(part, "id"),
                _ => None,
            });
        let names: Vec<String> = pictures
            .filter_map(|id| self.links.get(id))
            .map(|name| match name.strip_prefix('/') {
                Some(name) => name.to_owned(),
                None => format!("word/{name}"),
            })
            .collect();
        for name in names {
            self.parts.push(Part::Picture(vec![name]));
        }
        // A box of words set beside the text.
        let boxes = own.descendants().filter(|part| is(*part, "txbxContent"));
        for inside in boxes.collect::<Vec<_>>() {
            self.read(inside);
        }
    }
}

fn is_contents(node: Node) -> bool {
    let about = child(node, "sdtPr").and_then(|about| child(about, "docPartObj"));
    about.and_then(|about| of(about, "docPartGallery")) == Some("Table of Contents")
}
