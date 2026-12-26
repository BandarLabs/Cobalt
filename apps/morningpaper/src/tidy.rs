//! Turning the HTML a publisher sends into the words of a printed story.
//!
//! A story in a feed arrives wearing its web page: share buttons, sign-up
//! forms, tracking pictures, "read more" links and a closing line about where
//! the post first appeared. None of that belongs on paper. What is kept is a
//! short list of things print has always had (paragraphs, headings, quotations,
//! lists, emphasis) and everything else is dropped rather than guessed at.

use crate::feed::escape;
use kobo_html::{attribute, decode_entities, element_name, skip_element};
use std::fmt::Write as _;

/// How many words a minute a paper's reading time is worked out at. People
/// reading for themselves are usually measured between 200 and 260.
pub const WORDS_A_MINUTE: u32 = 230;

/// Fewer words than this is an announcement of a story, not the story. Such
/// items go under In brief, where a couple of lines is what is expected.
pub const WHOLE_STORY: u32 = 160;

/// Letters of the opening kept for the front page, which never has room for
/// more than this at any text size.
const OPENING: usize = 1_200;

/// The one picture a story is printed with.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Photo {
    pub url: String,
    pub caption: String,
}

/// A story ready to be set.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Tidied {
    /// Paragraphs, headings below the first level, quotations and lists, all
    /// closed properly and holding no links and no pictures.
    pub html: String,
    pub words: u32,
    /// The opening paragraphs as plain text, one to a line.
    pub opening: String,
    pub photo: Option<Photo>,
}

impl Tidied {
    /// Whether the feed sent the story or only a few lines about it.
    #[must_use]
    pub const fn is_whole(&self) -> bool {
        self.words >= WHOLE_STORY
    }
}

/// Reading time for a number of words, to the nearest minute.
#[must_use]
pub const fn minutes_for(words: u32) -> u32 {
    let minutes = (words + WORDS_A_MINUTE / 2) / WORDS_A_MINUTE;
    if minutes == 0 {
        1
    } else {
        minutes
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Paragraph,
    Heading,
    Item,
    Quote,
    Listing,
    Caption,
}

/// One block while it is being gathered.
#[derive(Debug)]
struct Piece {
    kind: Kind,
    html: String,
    plain: String,
}

/// Elements whose insides are never part of a story.
const DROPPED: [&str; 16] = [
    "script", "style", "iframe", "noscript", "form", "svg", "video", "audio", "button", "object",
    "embed", "template", "select", "nav", "math", "table",
];

/// Marks of emphasis worth keeping, by the name each is written out as.
fn emphasis(name: &str) -> Option<&'static str> {
    Some(match name {
        "strong" | "b" => "strong",
        "em" | "i" | "cite" => "em",
        "sup" => "sup",
        "sub" => "sub",
        "code" => "code",
        _ => return None,
    })
}

struct Setter {
    pieces: Vec<Piece>,
    kind: Kind,
    html: String,
    plain: String,
    /// Emphasis still open, so a block that ends in the middle of it can be
    /// closed properly and the next one opened in it.
    marks: Vec<&'static str>,
    /// Lists open around here, and the number the next item of each takes;
    /// nothing for a list that is not numbered.
    lists: Vec<Option<u32>>,
    quotes: usize,
    photo: Option<Photo>,
    /// Whether the last picture seen is the one kept and its caption is
    /// still to come.
    awaiting_caption: bool,
}

/// Tidies one story. `title` is taken out of the body when the publisher
/// repeated it there, since the paper prints it above.
#[must_use]
pub fn tidy(source: &str, title: &str) -> Tidied {
    let mut setter = Setter {
        pieces: Vec::new(),
        kind: Kind::Paragraph,
        html: String::new(),
        plain: String::new(),
        marks: Vec::new(),
        lists: Vec::new(),
        quotes: 0,
        photo: None,
        awaiting_caption: false,
    };
    let mut rest = source;
    while let Some(at) = rest.find('<') {
        setter.words(&rest[..at]);
        rest = &rest[at..];
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.find("-->").map_or("", |end| &after[end + 3..]);
            continue;
        }
        let Some(end) = rest.find('>') else {
            rest = "";
            break;
        };
        let inside = &rest[1..end];
        let starts_a_tag = inside.starts_with(|letter: char| {
            letter.is_ascii_alphabetic() || matches!(letter, '/' | '!')
        });
        if !starts_a_tag {
            // A less-than sign in the writing itself.
            setter.words("&lt;");
            rest = &rest[1..];
            continue;
        }
        rest = &rest[end + 1..];
        let name = element_name(inside);
        if inside.starts_with('/') {
            setter.close(&name);
        } else if DROPPED.contains(&name.as_str()) {
            if !inside.ends_with('/') {
                rest = skip_element(rest, &name);
            }
        } else {
            setter.open(&name, inside);
        }
    }
    setter.words(rest);
    setter.finish();
    set(setter.pieces, setter.photo, title)
}

impl Setter {
    /// Adds a run of the source's own text, entities and all.
    fn words(&mut self, raw: &str) {
        if raw.is_empty() {
            return;
        }
        let spoken = decode_entities(raw);
        if self.kind == Kind::Listing {
            self.plain.push_str(&spoken);
            escape(&spoken, &mut self.html);
            return;
        }
        let mut words = spoken.split_whitespace().peekable();
        if words.peek().is_none() || spoken.starts_with(char::is_whitespace) {
            self.space();
        }
        let mut first = true;
        for word in words {
            if !first {
                self.space();
            }
            first = false;
            self.plain.push_str(word);
            escape(word, &mut self.html);
        }
        if !first && spoken.ends_with(char::is_whitespace) {
            self.space();
        }
    }

    /// One space between words, however many the source had.
    fn space(&mut self) {
        if !self.plain.is_empty() && !self.plain.ends_with(char::is_whitespace) {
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
            "br" => {
                if self.kind == Kind::Listing {
                    self.plain.push('\n');
                    self.html.push('\n');
                } else if !self.plain.trim().is_empty() {
                    self.plain.push('\n');
                    self.html.push_str("<br>");
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => self.start(Kind::Heading),
            "blockquote" => {
                self.flush();
                self.quotes += 1;
                self.settle();
            }
            "ul" | "ol" => {
                self.flush();
                self.lists.push((name == "ol").then_some(1));
            }
            "li" => {
                self.start(Kind::Item);
                // The mark is written into the item. A list broken up by a
                // paragraph inside it would otherwise start again at one.
                let mark = match self.lists.last_mut() {
                    Some(Some(number)) => {
                        let mark = format!("{number}. ");
                        *number += 1;
                        mark
                    }
                    _ => "\u{2022} ".to_owned(),
                };
                self.html.push_str(&mark);
            }
            "pre" => self.start(Kind::Listing),
            "figcaption" => self.start(Kind::Caption),
            "img" => self.picture(inside),
            "p" | "div" | "section" | "article" | "figure" | "hr" | "dt" | "dd" | "aside"
            | "header" | "footer" | "main" | "address" => {
                // A paragraph that opens inside a list item or a caption is
                // still that item or caption.
                if !(matches!(self.kind, Kind::Item | Kind::Caption) && self.plain.is_empty()) {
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
                // Closed in the order they were opened, whatever the source
                // did, so the page is never left in italics.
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
            "ul" | "ol" => {
                self.flush();
                self.lists.pop();
                self.settle();
            }
            "figure" => {
                self.flush();
                self.awaiting_caption = false;
                self.settle();
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "pre" | "figcaption" | "p" | "div"
            | "section" | "article" | "dt" | "dd" | "aside" | "header" | "footer" | "main"
            | "address" => {
                self.flush();
                self.settle();
            }
            _ => {}
        }
    }

    /// The kind of block loose words here belong to.
    fn settle(&mut self) {
        self.kind = if self.quotes > 0 {
            Kind::Quote
        } else {
            Kind::Paragraph
        };
    }

    fn start(&mut self, kind: Kind) {
        self.flush();
        self.kind = kind;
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
        if plain.trim().is_empty() {
            return;
        }
        if self.kind == Kind::Caption {
            if self.awaiting_caption {
                if let Some(photo) = &mut self.photo {
                    if photo.caption.is_empty() {
                        photo.caption = plain.split_whitespace().collect::<Vec<_>>().join(" ");
                    }
                }
            }
            return;
        }
        self.pieces.push(Piece {
            kind: self.kind,
            html,
            plain,
        });
    }

    fn finish(&mut self) {
        // Emphasis nobody closed ends with the story.
        self.flush();
    }

    /// Takes the first real photograph and passes over everything else a
    /// feed calls a picture: counters, badges, faces and buttons.
    fn picture(&mut self, inside: &str) {
        self.awaiting_caption = false;
        if self.photo.is_some() {
            return;
        }
        let Some(url) = ["src", "data-src"]
            .iter()
            .filter_map(|name| attribute(inside, name))
            .map(decode_entities)
            .find(|url| url.starts_with("https://") || url.starts_with("//"))
        else {
            return;
        };
        let url = if url.starts_with("//") {
            format!("https:{url}")
        } else {
            url
        };
        let small = |name| {
            attribute(inside, name)
                .and_then(|size| size.trim_end_matches("px").parse::<u32>().ok())
                .is_some_and(|size| size < 200)
        };
        if small("width") || small("height") || !is_photograph(&url) {
            return;
        }
        self.photo = Some(Photo {
            url,
            caption: String::new(),
        });
        self.awaiting_caption = true;
    }
}

/// Whether an address looks like a photograph in a form this reader can draw.
fn is_photograph(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let path = lower.split(['?', '#']).next().unwrap_or(&lower);
    let undrawable = [".gif", ".svg", ".webp", ".avif", ".ico"]
        .iter()
        .any(|ending| path.ends_with(ending));
    let furniture = [
        "gravatar",
        "avatar",
        "emoji",
        "badge",
        "-logo",
        "/logo",
        "-icon",
        "/icons/",
        "/count",
        "pixel",
        "spacer",
        "/modules/",
    ]
    .iter()
    .any(|word| path.contains(word));
    !undrawable && !furniture && url.len() <= 1_800
}

/// Lines a publisher's page puts round a story that are not part of it.
fn is_furniture(piece: &Piece, title: &str) -> bool {
    let words = piece.plain.split_whitespace().collect::<Vec<_>>();
    let plain = words.join(" ");
    let lower = plain.to_lowercase();
    if plain.eq_ignore_ascii_case(title) {
        return true;
    }
    if lower.starts_with("the post ") && lower.contains(" appeared first on ") {
        return true;
    }
    // Only with nothing but a link after them, and the link is gone.
    if words.len() < 30
        && [
            "read more:",
            "read next:",
            "[read more",
            "read also:",
            "see also:",
            "related:",
            "listen to this article",
            "sign up for",
            "subscribe to",
        ]
        .iter()
        .any(|start| lower.starts_with(start))
    {
        return true;
    }
    matches!(
        lower.trim_end_matches([':', '.', '\u{2026}']),
        "advertisement"
            | "share"
            | "share this"
            | "print"
            | "print article"
            | "close"
            | "subscribe"
            | "sign up"
            | "newsletter"
            | "donate"
            | "captcha"
            | "expand menu"
            | "read more"
            | "continue reading"
            | "send us a tip"
            | "\u{3b4}"
            | "\u{394}"
    )
}

/// Puts the blocks that are the story back together.
fn set(pieces: Vec<Piece>, photo: Option<Photo>, title: &str) -> Tidied {
    let mut tidied = Tidied {
        photo,
        ..Tidied::default()
    };
    let mut kept: Vec<Piece> = pieces
        .into_iter()
        .filter(|piece| !is_furniture(piece, title))
        .collect();
    // A heading with nothing after it introduced something that was dropped.
    while kept.last().is_some_and(|piece| piece.kind == Kind::Heading) {
        kept.pop();
    }
    for piece in &kept {
        let words = piece.plain.split_whitespace().count();
        tidied.words = tidied
            .words
            .saturating_add(u32::try_from(words).unwrap_or(u32::MAX));
        let html = piece.html.trim();
        let _ = match piece.kind {
            // Below the story's own title whatever level the publisher used,
            // so a new story is the only thing that starts a page.
            Kind::Heading => write!(tidied.html, "<h3>{html}</h3>"),
            Kind::Quote => write!(tidied.html, "<blockquote><p>{html}</p></blockquote>"),
            Kind::Listing => write!(tidied.html, "<pre>{}</pre>", piece.html),
            Kind::Paragraph | Kind::Item | Kind::Caption => write!(tidied.html, "<p>{html}</p>"),
        };
        if matches!(piece.kind, Kind::Paragraph | Kind::Quote) && tidied.opening.len() < OPENING {
            if !tidied.opening.is_empty() {
                tidied.opening.push('\n');
            }
            let line = piece.plain.split_whitespace().collect::<Vec<_>>().join(" ");
            tidied.opening.push_str(cut(&line, OPENING));
        }
    }
    tidied
}

/// At most `limit` bytes of `text`, ending at the end of a word.
#[must_use]
pub fn cut(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let end = text[..end].rfind(char::is_whitespace).unwrap_or(end);
    text[..end].trim_end()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_story_keeps_its_words_and_loses_its_web_page() {
        let story = tidy(
            r#"<style>p{color:red}</style><h1>Ferry returns</h1>
<p>The <a href="https://example.org">ferry</a> came <b>back <i>at</b> six</i>.</p>
<div class="share"><button>Share</button></div><p>Read more: <a href="x">Another thing</a></p>
<p>The post Ferry returns appeared first on Harbour News.</p>"#,
            "Ferry returns",
        );
        assert_eq!(
            story.html,
            "<p>The ferry came <strong>back <em>at</em></strong><em> six</em>.</p>"
        );
        assert_eq!(story.words, 6);
        assert_eq!(story.opening, "The ferry came back at six.");
    }

    #[test]
    fn lists_quotations_and_headings_are_kept_in_order() {
        let story = tidy(
            "<h2>Before</h2><ol><li>First</li><li><p>Second</p></li></ol><blockquote>Said</blockquote><ul><li>Dot</li></ul><h2>Nothing after</h2>",
            "",
        );
        assert_eq!(
            story.html,
            "<h3>Before</h3><p>1. First</p><p>2. Second</p><blockquote><p>Said</p></blockquote><p>\u{2022} Dot</p>"
        );
    }

    #[test]
    fn the_first_photograph_is_kept_with_its_caption_and_a_counter_is_not() {
        let story = tidy(
            r#"<img src="https://a.example/count.gif" width="1" height="1"><figure><img
src="https://a.example/bridge.jpg?w=1050&amp;h=700"><figcaption>The bridge. <span>A. Lens</span></figcaption></figure><p>Text.</p>
<figure><img src="https://a.example/two.jpg"><figcaption>Not this.</figcaption></figure>"#,
            "",
        );
        assert_eq!(
            story.photo,
            Some(Photo {
                url: "https://a.example/bridge.jpg?w=1050&h=700".into(),
                caption: "The bridge. A. Lens".into(),
            })
        );
        assert_eq!(story.html, "<p>Text.</p>");
    }

    #[test]
    fn a_picture_this_reader_cannot_draw_is_passed_over() {
        for url in [
            "https://a.example/x.webp",
            "https://a.example/x.svg",
            "https://a.example/site-logo.png",
            "http://a.example/plain.jpg",
        ] {
            assert_eq!(
                tidy(&format!("<img src=\"{url}\">"), "").photo,
                None,
                "{url}"
            );
        }
    }

    #[test]
    fn damaged_html_is_read_as_far_as_it_makes_sense() {
        assert_eq!(
            tidy("<p>2 < 3 and <b>bold", "").html,
            "<p>2 &lt; 3 and <strong>bold</strong></p>"
        );
        assert_eq!(tidy("<p>Kept<p", "").opening, "Kept");
        assert_eq!(tidy("</b></li></ul></blockquote>", ""), Tidied::default());
        assert_eq!(tidy("<script>never closed", ""), Tidied::default());
    }

    #[test]
    fn reading_time_is_rounded_and_never_nothing() {
        assert_eq!(minutes_for(0), 1);
        assert_eq!(minutes_for(460), 2);
        assert_eq!(minutes_for(1_150), 5);
    }

    #[test]
    fn text_is_cut_between_words_and_never_inside_a_letter() {
        assert_eq!(cut("one two three", 9), "one two");
        assert_eq!(cut("caf\u{e9}s", 4), "caf");
        assert_eq!(cut("short", 40), "short");
    }
}
