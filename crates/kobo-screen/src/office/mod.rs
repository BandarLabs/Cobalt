//! Documents from word processors, read from their files.
//!
//! Some word processors tell only of the paragraphs that are on the screen.
//! The rest is in the file, and the file is a folder of plain pages in one
//! piece that says what every paragraph is.

mod odt;
mod word;

use crate::pdf::layout::{text, Run};
use crate::pdf::reader;
use crate::writer::Written;
use kobo_doc::zip::Archive;
use std::fs;
use std::path::Path;

/// The largest document that is opened.
const MOST_BYTES: u64 = 200 << 20;

/// How deep a list may go. Beyond it a list says nothing by going deeper.
const DEEPEST: usize = 6;

/// The room there is for a picture on the reader, in dots.
const ROOM: (u32, u32) = (960, 1240);

/// A part of a document that is read as one thing.
#[derive(Clone, Debug, PartialEq)]
enum Part {
    Heading(usize, Vec<Run>),
    Paragraph(Vec<Run>),
    /// An item of a list, how deep in it, and whether the list is numbered.
    Item(usize, bool, Vec<Run>),
    /// Rows of cells.
    Table(Vec<Vec<Vec<Run>>>),
    /// The names of a picture in the file, any of which will do.
    Picture(Vec<String>),
    /// Something from the foot of a page, with its number.
    Note(Vec<Run>),
}

/// Whether a file is of a kind that is read here, by its name.
#[must_use]
pub fn is_known(file: &Path) -> bool {
    kind(file).is_some()
}

#[derive(Clone, Copy)]
enum Kind {
    Odt,
    Word,
}

fn kind(file: &Path) -> Option<Kind> {
    let ending = file.extension()?.to_string_lossy().to_lowercase();
    match ending.as_str() {
        "odt" | "ott" => Some(Kind::Odt),
        "docx" | "docm" | "dotx" => Some(Kind::Word),
        _ => None,
    }
}

/// Reads a document and puts its pictures in a folder.
#[must_use]
pub fn read(file: &Path, folder: &Path) -> Option<Written> {
    let kind = kind(file)?;
    if fs::metadata(file).ok()?.len() > MOST_BYTES {
        return None;
    }
    let bytes = fs::read(file).ok()?;
    let archive = Archive::open(&bytes).ok()?;
    let parts = match kind {
        Kind::Odt => odt::parts(&archive)?,
        Kind::Word => word::parts(&archive)?,
    };
    let written = write(&parts, |names| draw(&archive, names, folder));
    (written.letters + written.pictures > 0).then_some(written)
}

/// One of the pages in the file, as words.
fn page(archive: &Archive, name: &str) -> Option<String> {
    String::from_utf8(archive.read(name).ok()?).ok()
}

/// Puts a picture in the folder, and gives the name it has there and its size.
/// Drawings are often there twice, the second time for programs that cannot
/// draw.
fn draw(archive: &Archive, names: &[String], folder: &Path) -> Option<(String, u32, u32)> {
    names.iter().find_map(|name| {
        let picture = kobo_image::decode(&archive.read(name).ok()?).ok()?;
        let picture = picture.fit(ROOM.0, ROOM.1).ok()?;
        let (width, height) = (picture.width(), picture.height());
        let bytes = kobo_image::encode_png_grey(width, height, picture.grey()).ok()?;
        let plain = |letter: char| {
            if letter.is_ascii_alphanumeric() {
                letter
            } else {
                '-'
            }
        };
        let own: String = name.chars().map(plain).collect();
        let own = format!("{own}.png");
        fs::write(folder.join(&own), bytes).ok()?;
        Some((own, width, height))
    })
}

fn write(parts: &[Part], mut draw: impl FnMut(&[String]) -> Option<(String, u32, u32)>) -> Written {
    let mut out = Written::default();
    // The lists that are open, and whether each of them is numbered.
    let mut lists: Vec<bool> = Vec::new();
    let mut notes = Vec::new();
    for part in parts {
        if let Part::Item(depth, is_numbered, runs) = part {
            let depth = (*depth).min(DEEPEST);
            while lists.len() > depth + 1 {
                out.html += end_of(lists.pop());
            }
            if lists.len() == depth + 1 && lists.last() != Some(is_numbered) {
                out.html += end_of(lists.pop());
            }
            while lists.len() <= depth {
                out.html += if *is_numbered { "\n<ol>" } else { "\n<ul>" };
                lists.push(*is_numbered);
            }
            out.html += &format!("<li>{}</li>", html(runs));
            count(&mut out, runs);
            continue;
        }
        while let Some(list) = lists.pop() {
            out.html += end_of(Some(list));
        }
        match part {
            Part::Heading(level, runs) => {
                let level = (*level).clamp(1, 6);
                let words = text(runs);
                let words = words.trim();
                if words.is_empty() {
                    continue;
                }
                out.headings += 1;
                out.letters += words.chars().count();
                let words = crate::writer::escaped(words);
                out.html += &format!("\n<h{level}>{words}</h{level}>");
            }
            Part::Paragraph(runs) if !is_blank(runs) => {
                out.html += &format!("\n<p>{}</p>", html(runs));
                count(&mut out, runs);
            }
            Part::Table(rows) => table(&mut out, rows),
            Part::Picture(names) => {
                if let Some((name, width, height)) = draw(names) {
                    out.pictures += 1;
                    out.html += &format!(
                        "\n<figure><img src=\"{name}\" alt=\"\" width=\"{width}\" \
                         height=\"{height}\"></figure>"
                    );
                }
            }
            Part::Note(runs) => notes.push(runs),
            Part::Paragraph(_) | Part::Item(..) => {}
        }
    }
    while let Some(list) = lists.pop() {
        out.html += end_of(Some(list));
    }
    if !notes.is_empty() {
        out.html += "\n<h2>Notes</h2>";
        for runs in notes {
            out.html += &format!("\n<p><small>{}</small></p>", html(runs));
            count(&mut out, runs);
        }
    }
    out
}

/// Some words, with the lines ended where whoever wrote them ended them.
fn html(runs: &[Run]) -> String {
    reader::html(runs).replace('\n', "<br>")
}

fn end_of(list: Option<bool>) -> &'static str {
    if list == Some(true) {
        "</ol>"
    } else {
        "</ul>"
    }
}

fn is_blank(runs: &[Run]) -> bool {
    runs.iter().all(|run| run.text.trim().is_empty())
}

fn count(out: &mut Written, runs: &[Run]) {
    let words = text(runs);
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let letters = words.chars().count();
    out.letters += letters;
    out.prose += letters;
    if letters > 0 {
        out.paragraphs.push(words);
    }
}

fn table(out: &mut Written, rows: &[Vec<Vec<Run>>]) {
    // One with a single cell is a box round something.
    if let [row] = rows {
        if let [only] = row.as_slice() {
            out.html += &format!("\n<p>{}</p>", html(only));
            return count(out, only);
        }
    }
    out.html += "\n<table>";
    for row in rows {
        out.html += "<tr>";
        for cell in row {
            out.html += &format!("<td>{}</td>", html(cell));
            count(out, cell);
        }
        out.html += "</tr>";
    }
    out.html += "</table>";
}

/// Adds words to the end of some, to the last run of them when that is set the
/// same way.
fn add(runs: &mut Vec<Run>, words: &str, style: &Run) {
    if words.is_empty() {
        return;
    }
    match runs.last_mut() {
        Some(last)
            if last.is_bold == style.is_bold
                && last.is_italic == style.is_italic
                && last.raised == style.raised
                && last.link == style.link =>
        {
            last.text.push_str(words);
        }
        _ => runs.push(Run {
            text: words.to_owned(),
            ..style.clone()
        }),
    }
}

/// The words of a cell or a note, which may be several paragraphs, in one.
fn together(parts: Vec<Part>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for part in parts {
        let mut runs = match part {
            Part::Heading(_, runs) | Part::Paragraph(runs) | Part::Item(_, _, runs) => runs,
            Part::Table(rows) => rows.into_iter().flatten().flatten().collect(),
            Part::Picture(_) | Part::Note(_) => continue,
        };
        if !out.is_empty() && !is_blank(&runs) {
            add(&mut out, " ", &Run::default());
        }
        out.append(&mut runs);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(words: &str) -> Vec<Run> {
        vec![Run {
            text: words.to_owned(),
            ..Run::default()
        }]
    }

    #[test]
    fn a_list_in_a_list_is_closed_before_what_follows_it() {
        let parts = [
            Part::Item(0, false, run("Birds")),
            Part::Item(1, true, run("Heron")),
            Part::Item(0, false, run("Fish")),
            Part::Paragraph(run("That is all.")),
        ];
        let written = write(&parts, |_| None);
        assert_eq!(
            written.html.replace('\n', ""),
            "<ul><li>Birds</li><ol><li>Heron</li></ol><li>Fish</li></ul><p>That is all.</p>"
        );
        assert_eq!(written.paragraphs.len(), 4);
    }

    #[test]
    fn a_document_from_either_word_processor_says_the_same() {
        let odt = r#"<office:document-content
            xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
            xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
            xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
            xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
            xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
            xmlns:xlink="http://www.w3.org/1999/xlink">
            <office:automatic-styles>
            <style:style style:name="T1"><style:text-properties fo:font-weight="bold"/></style:style>
            <text:list-style style:name="L1"><text:list-level-style-number text:level="1"/></text:list-style>
            </office:automatic-styles><office:body><office:text>
            <text:h text:outline-level="1">Herons</text:h>
            <text:p>They <text:span text:style-name="T1">stand</text:span> still<text:note
            ><text:note-citation>1</text:note-citation><text:note-body><text:p>For hours.</text:p
            ></text:note-body></text:note>. See <text:a xlink:href="https://example.org/a">more</text:a>.</text:p>
            <text:list text:style-name="L1"><text:list-item><text:p>First</text:p></text:list-item></text:list>
            <table:table><table:table-row><table:table-cell><text:p>Bird</text:p></table:table-cell>
            <table:table-cell><text:p>Legs</text:p></table:table-cell></table:table-row></table:table>
            </office:text></office:body></office:document-content>"#;
        let word = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Herons</w:t></w:r></w:p>
            <w:p><w:r><w:t xml:space="preserve">They </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>stand</w:t></w:r
            ><w:r><w:t xml:space="preserve"> still</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r
            ><w:del><w:r><w:delText>, asleep</w:delText></w:r></w:del
            ><w:r><w:t xml:space="preserve">. See </w:t></w:r><w:hyperlink r:id="rId4"><w:r><w:t>more</w:t></w:r
            ></w:hyperlink><w:r><w:t>.</w:t></w:r></w:p>
            <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:t>First</w:t></w:r></w:p>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>Bird</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Legs</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            </w:body></w:document>"#;
        let styles = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:style w:styleId="Heading1"><w:name w:val="heading 1"/></w:style></w:styles>"#;
        let numbers = r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:abstractNum w:abstractNumId="7"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum>
            <w:num w:numId="3"><w:abstractNumId w:val="7"/></w:num></w:numbering>"#;
        let links = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId4" Target="https://example.org/a" TargetMode="External"/></Relationships>"#;
        let notes = r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:footnote w:id="2"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>For hours.</w:t></w:r></w:p></w:footnote></w:footnotes>"#;
        let file = |members: &[(&str, &str)]| {
            let owned = members
                .iter()
                .map(|(name, page)| ((*name).to_owned(), page.as_bytes().to_vec()));
            kobo_doc::zip::stored(&owned.collect::<Vec<_>>()).unwrap()
        };
        let odt = file(&[("content.xml", odt)]);
        let word = file(&[
            ("word/document.xml", word),
            ("word/styles.xml", styles),
            ("word/numbering.xml", numbers),
            ("word/_rels/document.xml.rels", links),
            ("word/footnotes.xml", notes),
        ]);
        let expected = "<h1>Herons</h1>\n<p>They <strong>stand</strong> still<sup>1</sup>. See \
            <a href=\"https://example.org/a\">more</a>.</p>\n<ol><li>First</li></ol>\
            \n<table><tr><td>Bird</td><td>Legs</td></tr></table>\
            \n<h2>Notes</h2>\n<p><small>1 For hours.</small></p>";
        let odt = odt::parts(&Archive::open(&odt).unwrap()).unwrap();
        assert_eq!(write(&odt, |_| None).html.trim(), expected);
        let word = word::parts(&Archive::open(&word).unwrap()).unwrap();
        assert_eq!(write(&word, |_| None).html.trim(), expected);
    }
}
