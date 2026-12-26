//! What AO3 sends when a work is downloaded, made into the EPUB the shelf
//! keeps.
//!
//! AO3 used to hand over an EPUB, and may again. At the moment it offers one
//! HTML file holding the whole work. An EPUB is kept as it came. The HTML is
//! cut at its own chapters and written as an EPUB here, once, so a work opens
//! the same way whichever AO3 sent: chapters start a page, the contents list
//! names them, and a reading place is kept the way it always was.
//!
//! The HTML names its pictures by the address of the site each author put them
//! on. They are fetched and packed in with the words, because a work is saved
//! to be read away from Wi-Fi. One that will not come is left out.
//!
//! Anything else is refused. When AO3 will not make a file it answers with the
//! work's own page instead, and that page must never replace a good copy.

use crate::library::{plain, Work};
use kobo_doc::epub::{write_publication, Page, Publication, Resource};
use std::collections::VecDeque;

const PREFACE: &str = "<div id=\"preface\"";
const CHAPTERS: &str = "<div id=\"chapters\"";
const AFTERWORD: &str = "<div id=\"afterword\"";
/// Opens each chapter's title and notes.
const CHAPTER: &str = "<div class=\"meta group\"";
/// Closes each chapter's prose. AO3 writes it; an author cannot, because
/// comments are taken out of what authors post.
const CHAPTER_ENDS: &str = "<!--/chapter content-->";
const TITLE_MAX: usize = 180;

/// The most pictures fetched for one work. They come one at a time, so this is
/// also what a download may add in waiting.
const MAX_PICTURES: usize = 32;
/// The largest picture a book here can show, and the most of them together.
/// Both are what `kobo_doc` reads out of an EPUB; more would only fill the
/// shelf.
pub const PICTURE_BYTES: u32 = 2 * 1024 * 1024;
const ALL_PICTURES_BYTES: usize = 8 * 1024 * 1024;
const ADDRESS_MAX: usize = 2048;

/// The rules AO3's own page carries for its front matter.
const STYLE: &str = "p.message, .meta h1, .meta h2, .meta .byline { text-align: center; }";

/// A work as AO3 sent it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Sent {
    /// Ready to keep.
    Epub(Vec<u8>),
    /// To be kept once its pictures have been asked for.
    Html(Box<Draft>),
}

/// A work made from AO3's HTML, waiting for its pictures.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Draft {
    publication: Publication,
    /// Addresses not asked for yet.
    wanted: VecDeque<String>,
    /// The address each packed picture came from, in the order of the
    /// publication's resources.
    packed: Vec<String>,
}

impl Draft {
    /// The address of the next picture to ask for.
    pub fn next_picture(&self) -> Option<&str> {
        self.wanted.front().map(String::as_str)
    }

    /// Packs what came back for [`Self::next_picture`]. Anything but a picture
    /// a reader can draw is left out, as is one there is no room for.
    pub fn answer(&mut self, bytes: Vec<u8>) {
        let Some(address) = self.wanted.pop_front() else {
            return;
        };
        let (ending, media_type) = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            ("png", "image/png")
        } else if bytes.starts_with(b"\xff\xd8\xff") {
            ("jpg", "image/jpeg")
        } else {
            return;
        };
        let resources = &mut self.publication.resources;
        let held: usize = resources.iter().map(|picture| picture.bytes.len()).sum();
        if bytes.len() > PICTURE_BYTES as usize || held + bytes.len() > ALL_PICTURES_BYTES {
            return;
        }
        resources.push(Resource {
            name: format!("images/{}.{ending}", resources.len() + 1),
            media_type: media_type.to_owned(),
            bytes,
            cover: false,
        });
        self.packed.push(address);
    }

    /// The EPUB to keep.
    pub fn finish(mut self) -> Option<Vec<u8>> {
        for page in &mut self.publication.pages {
            page.body = with_picture_sources(&page.body, |source| {
                let address = picture_address(source)?;
                let at = self.packed.iter().position(|known| *known == address)?;
                Some(self.publication.resources[at].name.clone())
            });
        }
        write_publication(&self.publication).ok()
    }
}

/// `body` with the address of each picture put through `name`, which says
/// what to write in its place or leaves it alone.
fn with_picture_sources(body: &str, mut name: impl FnMut(&str) -> Option<String>) -> String {
    const PICTURE: &str = "<img ";
    const SOURCE: &str = " src=\"";
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(at) = rest.find(PICTURE) {
        let tag = &rest[at..];
        let end = tag.find('>').unwrap_or(tag.len());
        let source = tag[..end].find(SOURCE).and_then(|found| {
            let from = found + SOURCE.len();
            Some((from, from + tag[from..end].find('"')?))
        });
        if let Some((from, to)) = source {
            out.push_str(&rest[..at + from]);
            let written = &tag[from..to];
            out.push_str(name(written).as_deref().unwrap_or(written));
            rest = &tag[to..];
        } else {
            out.push_str(&rest[..at + end]);
            rest = &tag[end..];
        }
    }
    out.push_str(rest);
    out
}

/// Where a picture is fetched from. The reader only fetches over TLS, and
/// nearly every site that still has an old `http` picture serves it so too.
fn picture_address(source: &str) -> Option<String> {
    if source.len() > ADDRESS_MAX {
        return None;
    }
    let source = plain(source, ADDRESS_MAX);
    if source.starts_with("https://") {
        return Some(source);
    }
    let rest = source
        .strip_prefix("http://")
        .or_else(|| source.strip_prefix("//"))?;
    Some(format!("https://{rest}"))
}

/// Reads what was sent for `work`, or `None` when it is not the work.
pub fn read(work: &Work, bytes: Vec<u8>) -> Option<Sent> {
    if bytes.starts_with(b"PK\x03\x04") {
        return Some(Sent::Epub(bytes));
    }
    let html = String::from_utf8_lossy(&bytes);
    let publication = Publication {
        title: work.title.clone(),
        author: Some(work.author.clone()),
        identifier: Some(format!("urn:ao3:{}", work.id)),
        modified: format!("{}T00:00:00Z", work.updated),
        stylesheet: Some(STYLE.to_owned()),
        pages: pages(&html, &work.title)?,
        ..Publication::default()
    };
    let mut wanted = VecDeque::new();
    for page in &publication.pages {
        with_picture_sources(&page.body, |source| {
            let address = picture_address(source)?;
            if wanted.len() < MAX_PICTURES && !wanted.contains(&address) {
                wanted.push_back(address);
            }
            None
        });
    }
    Some(Sent::Html(Box::new(Draft {
        publication,
        wanted,
        packed: Vec::new(),
    })))
}

/// The preface, each chapter and the afterword, or `None` unless all three
/// parts are there. A file cut short has no afterword.
fn pages(html: &str, title: &str) -> Option<Vec<Page>> {
    let preface = html.find(PREFACE)?;
    let chapters = preface + html[preface..].find(CHAPTERS)?;
    let afterword = chapters + html[chapters..].rfind(AFTERWORD)?;
    let end = html.rfind("</body>").filter(|end| *end > afterword)?;

    let opened = chapters + html[chapters..afterword].find('>')? + 1;
    let mut pages = vec![Page {
        title: "Preface".to_owned(),
        body: html[preface..chapters].to_owned(),
    }];
    pages.extend(chapter_pages(&html[opened..afterword], title));
    // The preface points at notes that are on another page now.
    let last = pages.len() + 1;
    pages[0].body = pages[0].body.replace(
        "href=\"#endnotes\"",
        &format!("href=\"p{last}.xhtml#endnotes\""),
    );
    pages.push(Page {
        title: "Afterword".to_owned(),
        body: html[afterword..end].to_owned(),
    });
    Some(pages)
}

/// One page a chapter. A work posted as a single piece has no chapter titles
/// and is one page under its own.
fn chapter_pages(html: &str, title: &str) -> Vec<Page> {
    let mut starts = Vec::new();
    let mut from = 0;
    while let Some(at) = html[from..].find(CHAPTER) {
        let start = from + at;
        starts.push(start);
        let after = start + CHAPTER.len();
        from = html[after..]
            .find(CHAPTER_ENDS)
            .map_or(after, |end| after + end);
    }
    if starts.is_empty() {
        return vec![Page {
            title: title.to_owned(),
            body: html.to_owned(),
        }];
    }
    let ends = starts.iter().skip(1).copied().chain([html.len()]);
    starts
        .iter()
        .zip(ends)
        .enumerate()
        .map(|(index, (start, end))| {
            let body = &html[*start..end];
            Page {
                title: heading(body).unwrap_or_else(|| format!("Chapter {}", index + 1)),
                body: body.to_owned(),
            }
        })
        .collect()
}

/// The words of the first heading in a chapter.
fn heading(chapter: &str) -> Option<String> {
    let opened = chapter.find("<h2")?;
    let words = opened + chapter[opened..].find('>')? + 1;
    let closed = words + chapter[words..].find("</h2>")?;
    Some(plain(&chapter[words..closed], TITLE_MAX)).filter(|title| !title.is_empty())
}

/// The address of the HTML file for a work kept with an EPUB's address, which
/// is what every work saved before AO3 stopped making EPUBs carries.
pub fn html_instead(address: &str) -> Option<String> {
    if !address.starts_with("https://") {
        return None;
    }
    let (path, query) = address
        .split_once('?')
        .map_or((address, None), |(path, query)| (path, Some(query)));
    let mut html = format!("{}.html", path.strip_suffix(".epub")?);
    if let Some(query) = query {
        html.push('?');
        html.push_str(query);
    }
    Some(html)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The shape of AO3's HTML download, with made-up words in it.
    pub(crate) fn downloaded(chapters: &[(&str, &str)]) -> Vec<u8> {
        use std::fmt::Write as _;
        let mut body = String::new();
        if let [(_, prose)] = chapters {
            let _ = write!(
                body,
                "<h2 class=\"toc-heading\">A safe synthetic work</h2>\
                 <div class=\"userstuff\">{prose}</div>"
            );
        } else {
            for (at, (title, prose)) in chapters.iter().enumerate() {
                let number = at + 1;
                let _ = write!(
                    body,
                    "<div class=\"meta group\">\n<h2 class=\"heading\">\n Chapter {number}: \
                     {title}\n</h2></div>\n<!--chapter content-->\n<div class=\"userstuff\">\
                     {prose}</div>\n<!--/chapter content-->\n\
                     <div class=\"meta\" id=\"endnotes{number}\"><p>Chapter End Notes</p>\
                     <blockquote class=\"userstuff\"><p>Note {number}.</p></blockquote></div>"
                );
            }
        }
        format!(
            "<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Strict//EN\" \"\">\n<html><head>\
             <meta charset=\"utf-8\" /><title>A safe synthetic work - Example Author</title>\
             <style type=\"text/css\">.toc-heading {{ display: none; }}</style></head><body>\n\
             <div id=\"preface\">\n<h2 class=\"toc-heading\">Preface</h2>\
             <p class=\"message\"><b>A safe synthetic work</b><br />Posted originally on the \
             archive.</p><div class=\"meta\"><h1>A safe synthetic work</h1>\
             <div class=\"byline\">by Example Author</div>\
             <a href=\"#endnotes\">notes</a></div></div>\n\
             <div id=\"chapters\" class=\"userstuff\">{body}</div>\n\
             <div id=\"afterword\"><h2 class=\"toc-heading\">Afterword</h2>\
             <div id=\"endnotes\"><p>End Notes</p><p>Thank you.</p></div></div>\n\
             </body></html>"
        )
        .into_bytes()
    }

    fn work() -> Work {
        Work {
            id: "42".into(),
            title: "A safe synthetic work".into(),
            author: "Example Author".into(),
            updated: "2026-12-01".into(),
            ..Work::default()
        }
    }

    fn read(bytes: Vec<u8>) -> kobo_doc::Document {
        read_with(bytes, |_| Vec::new())
    }

    /// The document a download opens as, with each picture answered by `site`.
    fn read_with(bytes: Vec<u8>, site: impl Fn(&str) -> Vec<u8>) -> kobo_doc::Document {
        let Some(Sent::Html(mut draft)) = super::read(&work(), bytes) else {
            panic!("not a download AO3 makes");
        };
        while let Some(address) = draft.next_picture().map(str::to_owned) {
            draft.answer(site(&address));
        }
        let epub = draft.finish().expect("an EPUB");
        kobo_doc::read("work-42.epub", &epub).expect("an EPUB that opens")
    }

    fn png(bytes: usize) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.resize(bytes, 0);
        png
    }

    fn contents(document: &kobo_doc::Document) -> Vec<&str> {
        document
            .contents
            .iter()
            .map(|entry| entry.title.as_str())
            .collect()
    }

    fn words(document: &kobo_doc::Document) -> String {
        document
            .blocks
            .iter()
            .filter_map(|block| match block {
                kobo_doc::Block::Heading { text, .. } => Some(text.as_str()),
                other => match other {
                    kobo_doc::Block::Paragraph(text) | kobo_doc::Block::Quote(text) => {
                        Some(text.as_str())
                    }
                    _ => None,
                },
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn an_html_download_opens_with_a_contents_list_of_its_chapters() {
        let document = read(downloaded(&[
            ("The Gate &amp; the Key", "<p>First words.</p>"),
            ("Home", "<p>Last words.</p>"),
        ]));
        assert_eq!(
            contents(&document),
            [
                "Preface",
                "Chapter 1: The Gate & the Key",
                "Chapter 2: Home",
                "Afterword"
            ]
        );
        let words = words(&document);
        for expected in [
            "First words.",
            "Note 1.",
            "Last words.",
            "Note 2.",
            "Thank you.",
        ] {
            assert!(words.contains(expected), "{expected} is missing:\n{words}");
        }
    }

    #[test]
    fn a_work_in_one_piece_is_one_chapter_under_its_own_title() {
        let document = read(downloaded(&[("", "<p>All of it.</p>")]));
        assert_eq!(
            contents(&document),
            ["Preface", "A safe synthetic work", "Afterword"]
        );
        assert!(words(&document).contains("All of it."));
    }

    /// An author can write the same markup AO3 opens a chapter with.
    #[test]
    fn markup_inside_a_chapter_does_not_start_another() {
        let document = read(downloaded(&[
            (
                "A letter",
                "<div class=\"meta group\"><h2 class=\"heading\">Dear M</h2></div><p>Hello.</p>",
            ),
            ("The reply", "<p>Goodbye.</p>"),
        ]));
        assert_eq!(
            contents(&document),
            [
                "Preface",
                "Chapter 1: A letter",
                "Chapter 2: The reply",
                "Afterword"
            ]
        );
    }

    #[test]
    fn the_preface_still_leads_to_the_notes_at_the_end() {
        let document = read(downloaded(&[("One", "<p>1</p>"), ("Two", "<p>2</p>")]));
        let link = document
            .links
            .iter()
            .find(|link| document.destination(link).is_some())
            .expect("a link that goes somewhere");
        let at = document.destination(link).unwrap();
        assert!(at >= document.contents.last().unwrap().block, "{at}");
    }

    #[test]
    fn an_epub_is_kept_exactly_as_it_came() {
        let epub = b"PK\x03\x04 the rest".to_vec();
        assert_eq!(super::read(&work(), epub.clone()), Some(Sent::Epub(epub)));
    }

    #[test]
    fn a_page_that_is_not_the_work_and_a_work_cut_short_are_refused() {
        let page = b"<html><body><h2>A safe synthetic work</h2><p>We were not able to render \
                     this work.</p></body></html>";
        assert_eq!(super::read(&work(), page.to_vec()), None);
        assert_eq!(super::read(&work(), Vec::new()), None);
        let whole = downloaded(&[("One", "<p>1</p>"), ("Two", "<p>2</p>")]);
        let half = whole[..whole.len() * 2 / 3].to_vec();
        assert_eq!(super::read(&work(), half), None);
    }

    #[test]
    fn a_works_pictures_are_packed_in_and_the_missing_ones_left_out() {
        let html = downloaded(&[
            (
                "One",
                "<p>Before.</p><p><img alt=\"A gate\" src=\"https://art.example/gate.png\" /></p>\
                 <p><img src=\"http://old.example/key.jpg?a=1&amp;b=2\" alt=\"\" /></p>\
                 <p><img src=\"https://gone.example/lost.png\" /></p>",
            ),
            (
                "Two",
                "<p><img src=\"https://art.example/gate.png\" /></p><p>After.</p>",
            ),
        ]);
        let asked = std::cell::RefCell::new(Vec::new());
        let document = read_with(html, |address| {
            asked.borrow_mut().push(address.to_owned());
            match address {
                "https://art.example/gate.png" => png(64),
                "https://old.example/key.jpg?a=1&b=2" => b"\xff\xd8\xff\xe0 a photograph".to_vec(),
                _ => b"<html>Not here</html>".to_vec(),
            }
        });
        assert_eq!(
            asked.into_inner(),
            [
                "https://art.example/gate.png",
                "https://old.example/key.jpg?a=1&b=2",
                "https://gone.example/lost.png",
            ],
            "each picture is asked for once, over TLS"
        );
        assert_eq!(document.images.len(), 2);
        let shown = document
            .blocks
            .iter()
            .filter(|block| {
                matches!(block, kobo_doc::Block::Picture { name, .. }
                    if document.images.contains_key(name))
            })
            .count();
        assert_eq!(shown, 3, "one of the two is shown in both chapters");
        let words = words(&document);
        assert!(words.contains("Before.") && words.contains("After."));
    }

    #[test]
    fn pictures_stop_at_what_a_book_here_can_hold() {
        use std::fmt::Write as _;
        let mut prose = String::from("<p>Words.</p>");
        for at in 0..MAX_PICTURES + 8 {
            let _ = write!(prose, "<p><img src=\"https://art.example/{at}.png\" /></p>");
        }
        let html = downloaded(&[("One", &prose), ("Two", "<p>More.</p>")]);
        let asked = std::cell::Cell::new(0);
        let document = read_with(html, |address| {
            asked.set(asked.get() + 1);
            // The first is over the limit for one, and the rest pass the limit
            // for all of them at the fifth.
            png(if address.ends_with("/0.png") {
                PICTURE_BYTES as usize + 1
            } else {
                PICTURE_BYTES as usize
            })
        });
        assert_eq!(asked.get(), MAX_PICTURES);
        assert_eq!(
            document.images.len(),
            ALL_PICTURES_BYTES / PICTURE_BYTES as usize
        );
    }

    #[test]
    fn a_picture_with_no_address_a_reader_can_use_is_not_asked_for() {
        for source in [
            "",
            "lamp.png",
            "data:image/png;base64,AAAA",
            "ftp://a.example/1.png",
        ] {
            let html = downloaded(&[("One", &format!("<p>Words.<img src=\"{source}\" /></p>"))]);
            let Some(Sent::Html(draft)) = super::read(&work(), html) else {
                panic!("not a download AO3 makes");
            };
            assert_eq!(draft.next_picture(), None, "{source}");
        }
        assert_eq!(
            picture_address("//art.example/1.png").as_deref(),
            Some("https://art.example/1.png")
        );
    }

    #[test]
    fn an_epub_address_kept_from_before_leads_to_the_html_file() {
        assert_eq!(
            html_instead("https://archiveofourown.org/downloads/42/work.epub?updated_at=7")
                .as_deref(),
            Some("https://archiveofourown.org/downloads/42/work.html?updated_at=7")
        );
        assert_eq!(
            html_instead("https://archiveofourown.org/downloads/42/work.html"),
            None
        );
        assert_eq!(html_instead("work-123.epub"), None);
    }
}
