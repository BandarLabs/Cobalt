//! Sets a paper as a page the shared reader can open.
//!
//! The archive sends papers in the markup journals exchange with each other,
//! which says what every part is: a heading, a citation, a table's foot. The
//! shared reader opens web pages, and already sets their formulas, tables and
//! figures. So a paper is written out here as the plainest page that keeps
//! all of its parts, with its licence and its authors at the top, which is
//! what the licences ask for.

use crate::inline::{
    escaped, formula, has_formula, inside, is_blank, is_silent, joined, run, text_of, trimmed,
};
use crate::licence::{figure_is_borrowed, Licence};
use crate::reference;
use crate::search::plain;
use crate::tree::{Element, Part, Source};
use std::fmt::Write as _;

/// The most authors named at the head of a paper. Some have four thousand.
const AUTHORS_NAMED: usize = 12;

/// A paper ready to be opened.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Page {
    pub html: String,
    /// The title as plain words, where the paper has one.
    pub title: Option<String>,
    /// The licence the paper itself states.
    pub licence: Option<Licence>,
}

/// Sets a paper. `files` names the pictures the archive has beside it.
pub fn set(markup: &str, files: &[String], searched: &Licence) -> Option<Page> {
    let source = Source::new(markup);
    let tree = source.tree();
    let article = tree.first("article")?;
    let meta = article.at(&["front", "article-meta"])?;
    let licence = meta.child("permissions").and_then(Licence::from_paper);
    let mut writer = Writer {
        out: String::with_capacity(markup.len()),
        floats: Vec::new(),
        files,
    };
    writer.head(article, meta, licence.as_ref().unwrap_or(searched));
    writer.article(article, meta);
    if !markup.contains("</article>") {
        writer.para(
            "The paper is longer than this reader can fetch. This is only its beginning.",
            "",
        );
    }
    let title = meta.at(&["title-group", "article-title"]);
    let title = title.map(|title| plain(&trimmed(title)));
    Some(Page {
        html: writer.out,
        title: title.filter(|title| !title.is_empty()),
        licence,
    })
}

struct Writer<'t> {
    out: String,
    /// Figures and tables given after the text, until the sentence that
    /// mentions them is reached.
    floats: Vec<(String, &'t Element<'t>)>,
    files: &'t [String],
}

/// Whether an element stands by itself on the page, rather than in a line.
fn stands(name: &str) -> bool {
    matches!(
        name,
        "p" | "sec"
            | "fig"
            | "fig-group"
            | "table-wrap"
            | "table-wrap-group"
            | "boxed-text"
            | "disp-formula"
            | "disp-formula-group"
            | "list"
            | "def-list"
            | "disp-quote"
            | "preformat"
            | "code"
            | "graphic"
            | "supplementary-material"
            | "table"
            | "statement"
            | "speech"
            | "verse-group"
            | "ref-list"
            | "app"
            | "fn-group"
            | "glossary"
            | "ack"
            | "notes"
    )
}

fn anchor(element: &Element<'_>) -> String {
    let id = element.attribute("id");
    if id.is_empty() {
        String::new()
    } else {
        format!(" id=\"{}\"", escaped(&id))
    }
}

/// "2.1 Methods", from a label and a title.
fn titled(element: &Element<'_>) -> String {
    ["label", "title"]
        .iter()
        .filter_map(|part| element.child(part))
        .map(trimmed)
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn caption(element: &Element<'_>) -> String {
    element.child("caption").map(joined).unwrap_or_default()
}

fn both(first: &str, second: &str) -> String {
    [first, second]
        .iter()
        .filter(|text| !text.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ")
}

fn strong(text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!("<strong>{text}</strong>")
    }
}

impl<'t> Writer<'t> {
    fn para(&mut self, markup: &str, attributes: &str) {
        if !is_blank(markup) {
            let _ = writeln!(self.out, "<p{attributes}>{}</p>", markup.trim());
        }
    }

    fn small(&mut self, markup: &str, attributes: &str) {
        if !is_blank(markup) {
            let markup = markup.trim();
            let _ = writeln!(self.out, "<p{attributes}><small>{markup}</small></p>");
        }
    }

    fn heading(&mut self, markup: &str, level: usize, attributes: &str) {
        if !is_blank(markup) {
            let level = level.min(6);
            let _ = writeln!(
                self.out,
                "<h{level}{attributes}>{}</h{level}>",
                markup.trim()
            );
        }
    }

    fn open(&mut self, tag: &str) {
        let _ = writeln!(self.out, "<{tag}>");
    }

    /// The title, who wrote it, where it was published, and its licence.
    fn head(&mut self, article: &Element<'_>, meta: &Element<'_>, licence: &Licence) {
        let title = meta.at(&["title-group", "article-title"]).map(trimmed);
        self.heading(title.as_deref().unwrap_or("Untitled"), 1, "");
        let mut people = Vec::new();
        for group in meta.children().filter(|part| part.name == "contrib-group") {
            for contributor in group.children().filter(|part| part.name == "contrib") {
                let kind = contributor.attribute("contrib-type");
                if kind.is_empty() || kind == "author" {
                    people.extend(person(contributor));
                }
            }
        }
        let more = people.len().saturating_sub(AUTHORS_NAMED);
        people.truncate(AUTHORS_NAMED);
        let mut names = people.join(", ");
        if more > 0 {
            let others = if more == 1 { "other" } else { "others" };
            let _ = write!(names, " and {more} {others}");
        }
        self.para(&names, "");
        let journal = article
            .at(&["front", "journal-meta"])
            .and_then(|journal| journal.first("journal-title"))
            .map(trimmed)
            .unwrap_or_default();
        let year = meta
            .children()
            .filter(|part| part.name == "pub-date")
            .find_map(|date| date.child("year"))
            .map(trimmed)
            .unwrap_or_default();
        let mut facts = both(&journal, &year);
        if !facts.is_empty() {
            facts.push_str(". ");
        }
        let name = escaped(&licence.name);
        if !licence.link.is_empty() {
            let _ = write!(
                facts,
                "Licence: <a href=\"{}\">{name}</a>. ",
                escaped(&licence.link)
            );
        } else if !name.is_empty() {
            let _ = write!(facts, "Licence: {name}. ");
        }
        let doi = meta
            .children()
            .find(|part| part.name == "article-id" && part.attribute("pub-id-type") == "doi")
            .map(Element::words)
            .filter(|doi| doi.starts_with("10."));
        if let Some(doi) = doi {
            let doi = escaped(&doi);
            let _ = write!(facts, "<a href=\"https://doi.org/{doi}\">doi:{doi}</a>. ");
        }
        facts.push_str("Set as pages for this reader.");
        self.small(&facts, "");
    }

    fn article(&mut self, article: &'t Element<'t>, meta: &'t Element<'t>) {
        for group in article
            .children()
            .filter(|part| part.name == "floats-group")
        {
            for (at, float) in group.children().enumerate() {
                let mut id = float.attribute("id");
                if id.is_empty() {
                    id = format!("float-{at}");
                }
                self.floats.push((id, float));
            }
        }
        for part in meta.children() {
            let kind = part.attribute("abstract-type");
            // A line for the contents page of an issue, or a picture for it.
            let short = matches!(
                kind.as_str(),
                "toc" | "graphical" | "teaser" | "web-summary" | "precis"
            );
            if matches!(part.name, "abstract" | "trans-abstract") && !short {
                self.section(part, 2, "Abstract");
            }
        }
        for part in article
            .child("body")
            .into_iter()
            .flat_map(Element::children)
        {
            self.block(part, 2);
        }
        if article
            .child("body")
            .is_none_or(|body| body.parts.is_empty())
        {
            self.para(
                "The archive does not have the text of this paper, only what is here.",
                "",
            );
        }
        if !self.floats.is_empty() {
            self.heading("Figures and tables", 2, "");
            while !self.floats.is_empty() {
                let (_, float) = self.floats.remove(0);
                self.block(float, 2);
            }
        }
        for part in article
            .child("back")
            .into_iter()
            .flat_map(Element::children)
        {
            self.block(part, 2);
        }
    }

    /// Everything inside an element that holds paragraphs, some of which may
    /// be written as loose lines between them.
    fn blocks(&mut self, element: &'t Element<'t>, level: usize) {
        self.mixed(element, level, "");
    }

    /// Lines and blocks together, which is how the journals write a paragraph
    /// with a list or a formula in the middle of it.
    fn mixed(&mut self, element: &'t Element<'t>, level: usize, attributes: &str) {
        let mut attributes = attributes;
        let mut loose = String::new();
        for (at, part) in element.parts.iter().enumerate() {
            match part {
                Part::Element(child) if stands(child.name) => {
                    self.para(&loose, attributes);
                    if !is_blank(&loose) {
                        attributes = "";
                    }
                    loose.clear();
                    self.block(child, level);
                }
                Part::Element(child) => loose.push_str(&run(child)),
                Part::Text(_) => loose.push_str(&text_of(part, element.parts.get(at + 1))),
            }
        }
        self.para(&loose, attributes);
    }

    fn section(&mut self, element: &'t Element<'t>, level: usize, instead: &str) {
        let title = titled(element);
        let title = if title.is_empty() { instead } else { &title };
        self.heading(title, level, &anchor(element));
        let inner = if title.is_empty() { level } else { level + 1 };
        for part in element.children() {
            if !matches!(part.name, "label" | "title" | "sec-meta") {
                self.block(part, inner);
            }
        }
    }

    fn block(&mut self, element: &'t Element<'t>, level: usize) {
        match element.name {
            "ack" => self.section(element, level, "Acknowledgements"),
            "glossary" => self.section(element, level, "Abbreviations"),
            "app" => self.section(element, level, "Appendix"),
            "fn-group" => self.section(element, level, "Notes"),
            "sec" | "notes" | "bio" | "app-group" | "statement" | "speech" | "verse-group" => {
                self.section(element, level, "");
            }
            "p" => {
                self.mixed(element, level, &anchor(element));
                self.floats_cited(element, level);
            }
            "fig" => self.figure(element, level),
            "table-wrap" => self.table_with_title(element),
            "fig-group" | "table-wrap-group" => {
                let title = both(&titled(element), &caption(element));
                self.para(&title, &anchor(element));
                self.rest(element, level);
            }
            "boxed-text" => {
                self.open("blockquote");
                let title = strong(&both(&titled(element), &caption(element)));
                self.para(&title, &anchor(element));
                self.rest(element, level);
                self.open("/blockquote");
            }
            "disp-formula" => self.displayed(element),
            "list" => self.list(element, level),
            "def-list" => self.definitions(element, level),
            "disp-quote" => {
                self.open("blockquote");
                self.blocks(element, level);
                self.open("/blockquote");
            }
            "preformat" | "code" => {
                let mut text = String::new();
                element.raw(&mut text);
                let _ = writeln!(self.out, "<pre>{}</pre>", escaped(&text));
            }
            "table" => self.table(element),
            "graphic" => self.pictures(&[element], "", "", "Figure"),
            "supplementary-material" => {
                let title = both(&titled(element), &caption(element));
                self.para(&title, &anchor(element));
            }
            "fn" | "def" => self.para(&joined(element), &anchor(element)),
            "label" | "title" | "subtitle" | "attrib" | "verse-line" => {
                self.para(&inside(element), "");
            }
            "ref-list" => self.references(element, level),
            name if is_silent(name) => {}
            _ => self.blocks(element, level),
        }
    }

    /// What is in a group besides its title.
    fn rest(&mut self, element: &'t Element<'t>, level: usize) {
        for part in element.children() {
            if !matches!(part.name, "label" | "title" | "caption") {
                self.block(part, level);
            }
        }
    }

    /// Puts a figure given after the text under the paragraph that first
    /// mentions it.
    fn floats_cited(&mut self, paragraph: &Element<'_>, level: usize) {
        if self.floats.is_empty() {
            return;
        }
        for citation in paragraph.all() {
            if citation.name != "xref" {
                continue;
            }
            for target in citation.attribute("rid").split_whitespace() {
                let found = self.floats.iter().position(|(id, _)| id == target);
                if let Some(at) = found {
                    let (_, float) = self.floats.remove(at);
                    self.block(float, level);
                }
            }
        }
    }

    fn displayed(&mut self, element: &'t Element<'t>) {
        let art = art_of(element);
        if !art.is_empty() && !has_formula(element) {
            // Older papers have only a picture of it.
            let number = element.child("label").map(trimmed).unwrap_or_default();
            self.pictures(&art, &number, &anchor(element), "Formula");
            return;
        }
        let _ = writeln!(self.out, "{}", formula(element, true));
    }

    fn list(&mut self, element: &'t Element<'t>, level: usize) {
        let tag = if element.attribute("list-type") == "order" {
            "ol"
        } else {
            "ul"
        };
        self.para(&strong(&titled(element)), "");
        self.open(tag);
        for item in element.children().filter(|part| part.name == "list-item") {
            let label = item.child("label").map(trimmed).unwrap_or_default();
            let mut lines = Vec::new();
            let mut inner = Vec::new();
            for part in item.children().filter(|part| part.name != "label") {
                let simple = part.name == "p" && !part.children().any(|part| stands(part.name));
                if simple && inner.is_empty() {
                    lines.push(trimmed(part));
                } else {
                    inner.push(part);
                }
            }
            let _ = writeln!(self.out, "<li>{}</li>", both(&label, &lines.join("<br>")));
            for part in inner {
                self.block(part, level);
            }
        }
        self.open(&format!("/{tag}"));
    }

    fn definitions(&mut self, element: &'t Element<'t>, level: usize) {
        self.heading(&titled(element), level, "");
        for item in element.children().filter(|part| part.name == "def-item") {
            let term = item.child("term").map(trimmed).unwrap_or_default();
            let meaning = item.child("def").map(joined).unwrap_or_default();
            self.para(&both(&strong(&term), &meaning), "");
        }
    }

    fn figure(&mut self, element: &'t Element<'t>, level: usize) {
        let label = titled(element);
        let words = both(&strong(&label), &caption(element));
        let alt = element.child("label").map(Element::words);
        let alt = alt.filter(|alt| !alt.is_empty());
        let alt = alt.as_deref().unwrap_or("Figure");
        if figure_is_borrowed(element) {
            let words = both(
                &words,
                "(This figure has a copyright of its own and is not shown.)",
            );
            self.para(&words, &anchor(element));
        } else {
            self.pictures(&art_of(element), &words, &anchor(element), alt);
        }
        for part in element.children() {
            if matches!(part.name, "p" | "attrib" | "disp-formula" | "table") {
                self.block(part, level);
            }
        }
    }

    /// Pictures with one caption under them. One the archive does not have,
    /// or that is in a format this reader cannot draw, is said to be missing.
    fn pictures(&mut self, art: &[&Element<'_>], words: &str, attributes: &str, told: &str) {
        let shown: Vec<String> = art
            .iter()
            .filter_map(|art| self.file(&art.attribute("href")))
            .collect();
        let missing = if !shown.is_empty() || art.is_empty() {
            ""
        } else if art.iter().any(|art| self.has(&art.attribute("href"))) {
            "(The picture is in a format this reader cannot show.)"
        } else {
            "(The archive has no copy of this picture that can be fetched.)"
        };
        let words = both(words, missing);
        if shown.is_empty() {
            self.para(&words, attributes);
            return;
        }
        let _ = writeln!(self.out, "<figure{attributes}>");
        for file in shown {
            let (file, told) = (escaped(&file), escaped(told));
            let _ = writeln!(self.out, "<img src=\"{file}\" alt=\"{told}\">");
        }
        if !words.is_empty() {
            let _ = writeln!(self.out, "<figcaption>{words}</figcaption>");
        }
        self.open("/figure");
    }

    /// The name of a picture this reader can draw, given the name the paper
    /// uses. Papers name some of them without saying what kind they are.
    fn file(&self, name: &str) -> Option<String> {
        self.copies(name)
            .find(|file| {
                let file = file.to_ascii_lowercase();
                [".jpg", ".jpeg", ".png"]
                    .iter()
                    .any(|ending| file.ends_with(ending))
            })
            .cloned()
    }

    fn has(&self, name: &str) -> bool {
        self.copies(name).next().is_some()
    }

    /// Every file that is this picture, in one format or another.
    fn copies<'n>(&'n self, name: &'n str) -> impl Iterator<Item = &'n String> {
        fn stem(name: &str) -> &str {
            const KINDS: [&str; 9] = [
                "jpg", "jpeg", "png", "gif", "tif", "tiff", "webp", "svg", "eps",
            ];
            match name.rsplit_once('.') {
                Some((stem, kind)) if KINDS.contains(&kind.to_ascii_lowercase().as_str()) => stem,
                _ => name,
            }
        }
        self.files
            .iter()
            .filter(move |file| !name.is_empty() && stem(file) == stem(name))
    }

    fn table_with_title(&mut self, element: &'t Element<'t>) {
        let title = both(&strong(&titled(element)), &caption(element));
        self.para(&title, &anchor(element));
        let tables: Vec<&'t Element<'t>> = element
            .all()
            .into_iter()
            .filter(|part| part.name == "table")
            .collect();
        for table in &tables {
            self.table(table);
        }
        if tables.is_empty() {
            self.pictures(&art_of(element), "", "", "Table");
        }
        for foot in element
            .children()
            .filter(|part| part.name == "table-wrap-foot")
        {
            for note in foot.children() {
                self.small(&joined(note), &anchor(note));
            }
        }
    }

    fn table(&mut self, element: &Element<'_>) {
        self.open("table");
        for part in element.children() {
            if part.name == "tr" {
                self.table_row(part, false);
            }
            for row in part.children().filter(|row| row.name == "tr") {
                self.table_row(row, part.name == "thead");
            }
        }
        self.open("/table");
    }

    fn table_row(&mut self, row: &Element<'_>, head: bool) {
        self.out.push_str("<tr>");
        for cell in row.children() {
            let tag = if head || cell.name == "th" {
                "th"
            } else {
                "td"
            };
            let _ = write!(self.out, "<{tag}");
            for name in ["colspan", "rowspan"] {
                let reach = cell.attribute(name).parse::<u16>().unwrap_or(1);
                if reach > 1 {
                    let _ = write!(self.out, " {name}=\"{reach}\"");
                }
            }
            let _ = write!(self.out, ">{}</{tag}>", trimmed(cell));
        }
        self.out.push_str("</tr>\n");
    }

    fn references(&mut self, element: &'t Element<'t>, level: usize) {
        let title = titled(element);
        let title = if title.is_empty() {
            "References"
        } else {
            &title
        };
        self.heading(title, level, &anchor(element));
        for part in element.children() {
            match part.name {
                "ref-list" => self.references(part, level + 1),
                "ref" => self.para(&reference::entry(part), &anchor(part)),
                "p" => self.block(part, level),
                _ => {}
            }
        }
    }
}

/// The pictures of a figure at the size it is read at, without the thumbnails
/// and the copies made for the printed page.
fn art_of<'t>(element: &'t Element<'_>) -> Vec<&'t Element<'t>> {
    element
        .all()
        .into_iter()
        .filter(|part| matches!(part.name, "graphic" | "inline-graphic"))
        .filter(|part| part.attribute("content-type") != "thumb")
        .filter(|part| part.attribute("specific-use") != "print-only")
        .collect()
}

fn person(contributor: &Element<'_>) -> Option<String> {
    let name = contributor.first("name");
    let part = |part: &str| {
        name.and_then(|name| name.child(part))
            .map(trimmed)
            .unwrap_or_default()
    };
    let name = both(&part("given-names"), &part("surname"));
    if !name.is_empty() {
        return Some(name);
    }
    // A group that signs as one. Its members may be listed inside it.
    let group = contributor.first("collab")?;
    let name = if let Some(institution) = group.child("institution") {
        trimmed(institution)
    } else {
        let mut own = String::new();
        for part in &group.parts {
            if let Part::Text(text) = part {
                own.push_str(text);
            }
        }
        escaped(own.trim())
    };
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORM: &str = include_str!("../fixtures/papers/PMC539064.xml");
    const PLANT: &str = include_str!("../fixtures/papers/PMC6323098.xml");

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    /// A paper with this for its text and that for its end.
    fn page(body: &str, rest: &str, files: &[&str]) -> String {
        let markup = format!(
            "<!DOCTYPE article><article><front><article-meta><title-group><article-title>T\
             </article-title></title-group></article-meta></front><body>{body}</body>{rest}</article>"
        );
        set(&markup, &names(files), &Licence::default())
            .expect("a paper")
            .html
    }

    /// The letters of some markup, with no spaces.
    fn letters(markup: &str) -> String {
        let source = Source::new(markup);
        let tree = source.tree();
        tree.words().replace(' ', "")
    }

    #[test]
    fn no_paragraph_heading_or_cell_of_a_real_paper_is_lost() {
        for (markup, figures) in [
            (WORM, &["pbio.0030030.g001.jpg"][..]),
            (
                PLANT,
                &[
                    "phytokeys-114-115-g001.jpg",
                    "phytokeys-114-115-g002.jpg",
                    "phytokeys-114-115-g003.jpg",
                ][..],
            ),
        ] {
            let page = set(markup, &names(figures), &Licence::default()).expect("a paper");
            let shown = letters(&page.html);
            let source = Source::new(markup);
            let tree = source.tree();
            let body = tree.first("body").expect("a text");
            let mut checked = 0;
            for part in body.all() {
                let plain = part
                    .children()
                    .all(|child| child.children().next().is_none());
                if matches!(part.name, "p" | "title" | "td" | "th") && plain {
                    let words = part.words().replace(' ', "");
                    assert!(shown.contains(&words), "lost: {words}");
                    checked += 1;
                }
            }
            assert!(checked > 5);
            for figure in figures {
                assert!(page.html.contains(&format!("<img src=\"{figure}\"")));
            }
        }
    }

    #[test]
    fn a_real_paper_begins_with_its_authors_journal_and_licence() {
        let page = set(PLANT, &[], &Licence::default()).expect("a paper");
        assert_eq!(page.licence.as_ref().map(|l| l.name.as_str()), Some("CC0"));
        let head: Vec<&str> = page.html.lines().take(3).collect();
        assert!(head[0].starts_with("<h1><em>Tacca"), "{}", head[0]);
        assert!(head[1].contains("Hoang"), "{}", head[1]);
        assert!(head[2].contains("PhytoKeys 2018. Licence: "), "{}", head[2]);
        assert!(page.html.contains("<table>"));
        assert!(page.html.contains("colspan=\"4\""));
    }

    #[test]
    fn a_paper_cut_anywhere_gives_a_page_or_nothing_and_never_fails() {
        for markup in [WORM, PLANT] {
            for end in (0..markup.len()).step_by(499) {
                if let Some(start) = markup.get(..end) {
                    if let Some(page) = set(start, &[], &Licence::default()) {
                        assert!(page.html.contains("only its beginning"));
                    }
                }
            }
        }
    }

    #[test]
    fn a_figure_given_after_the_text_is_put_where_it_is_first_mentioned() {
        let floats = "<floats-group><fig id=\"F1\"><label>Figure 1</label><caption><p>Rice.</p>\
                      </caption><graphic xlink:href=\"a.jpg\"/></fig><table-wrap id=\"T9\">\
                      <label>Table 9</label><table><tr><td>x</td></tr></table></table-wrap>\
                      </floats-group>";
        let body = "<p>One (<xref ref-type=\"fig\" rid=\"F1\">1</xref>).</p><p>Two.</p>";
        let page = page(body, floats, &["a.jpg"]);
        let at = |words: &str| {
            page.find(words)
                .unwrap_or_else(|| panic!("{words}: {page}"))
        };
        assert!(at("One (") < at("<img src=\"a.jpg\""));
        assert!(at("<img src=\"a.jpg\"") < at("Two."));
        assert!(at("Two.") < at("Figures and tables"));
        assert!(at("Figures and tables") < at("Table 9"));
        assert_eq!(page.matches("Rice.").count(), 1);
    }

    #[test]
    fn a_picture_that_cannot_be_shown_leaves_its_words_and_says_why() {
        let figure =
            "<fig id=\"F1\"><caption><p>Rice.</p></caption><graphic xlink:href=\"a\"/></fig>";
        assert!(page(figure, "", &["a.webp"]).contains("a format this reader cannot show"));
        assert!(page(figure, "", &[]).contains("has no copy of this picture"));
        assert!(page(figure, "", &["a.webp", "a.jpg"]).contains("<img src=\"a.jpg\""));
        let borrowed = figure.replace("Rice.", "Rice. Reprinted with permission.");
        let page = page(&borrowed, "", &["a.jpg"]);
        assert!(!page.contains("<img"));
        assert!(page.contains("copyright of its own"));
    }

    #[test]
    fn a_formula_that_is_only_a_picture_is_shown_as_one_with_its_number() {
        let body = "<disp-formula id=\"E1\"><label>(1)</label><graphic xlink:href=\"e1.gif\"/>\
                    </disp-formula><disp-formula>a = b</disp-formula>";
        let page = page(body, "", &["e1.jpg"]);
        assert!(page.contains("<figure id=\"E1\">\n<img src=\"e1.jpg\" alt=\"Formula\">"));
        assert!(page.contains("<figcaption>(1)</figcaption>"));
        assert!(page.contains("<p>a = b</p>"));
    }

    #[test]
    fn a_paragraph_with_a_list_in_it_keeps_the_words_on_both_sides() {
        let body =
            "<p id=\"P1\">Before <list list-type=\"order\"><list-item><p>one</p></list-item>\
                    <list-item><label>b</label><p>two</p></list-item></list> after.</p>";
        let page = page(body, "", &[]);
        let expected = "<p id=\"P1\">Before</p>\n<ol>\n<li>one</li>\n<li>b two</li>\n</ol>\n\
                        <p>after.</p>";
        assert!(page.contains(expected), "{page}");
    }

    #[test]
    fn sections_boxes_and_references_have_their_headings() {
        let body = "<sec id=\"S1\"><label>1</label><title>Aims</title><sec><title>Rice</title>\
                    <p>x</p></sec></sec><boxed-text><caption><title>Box 1</title></caption>\
                    <p>y</p></boxed-text>";
        let back = "<back><ack><p>Thanks.</p></ack><ref-list><ref id=\"B1\"><label>1</label>\
                    <mixed-citation>A book.</mixed-citation></ref></ref-list></back>";
        let page = page(body, back, &[]);
        for part in [
            "<h2 id=\"S1\">1 Aims</h2>\n<h3>Rice</h3>\n<p>x</p>",
            "<blockquote>\n<p><strong>Box 1</strong></p>\n<p>y</p>\n</blockquote>",
            "<h2>Acknowledgements</h2>\n<p>Thanks.</p>",
            "<h2>References</h2>\n<p id=\"B1\">1. A book.</p>",
        ] {
            assert!(page.contains(part), "{part}\nin\n{page}");
        }
    }

    #[test]
    fn a_paper_the_archive_has_only_the_start_of_says_so() {
        let markup = "<article><front><article-meta><abstract><p>Old.</p></abstract>\
                      </article-meta></front></article>";
        let page = set(markup, &[], &Licence::default()).unwrap();
        assert!(page.html.contains("<h2>Abstract</h2>\n<p>Old.</p>"));
        assert!(page.html.contains("does not have the text"));
        assert_eq!(
            set("<html><p>No</p></html>", &[], &Licence::default()),
            None
        );
        assert_eq!(set("", &[], &Licence::default()), None);
    }
}
