//! Making a page of a pack into a document the book reader can show.

use crate::pack;
use kobo_doc::{Block, Contents, Document};
use kobo_sdk::{action_id, ActionId, DisplayMetrics};
use std::fmt::Write as _;

/// A site that cannot exist, for links that lead to other articles.
///
/// The book reader hands a tap on a link to a site to whoever opened the
/// book, under the address as its name. A link to another article is written
/// as one of those, and taken back when it is tapped, so nothing under this
/// name is ever asked for over the network.
const INSIDE: &str = "https://pack.invalid/";

/// What a continued line of a listing begins with.
const CONTINUED: &str = "\u{21b3} ";
/// The longest line whose breaks are marked. Longer ones are data rather than
/// code, and measuring one takes as long as the whole of the rest.
const MAX_MARKED: usize = 1000;

/// Where a link inside a pack leads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Target {
    pub article: u32,
    /// The heading, or nothing for the top.
    pub fragment: String,
}

pub(crate) struct Article {
    pub document: Document,
    /// Links that leave this page for another of the same pack, by the tap
    /// that follows them.
    pub links: Vec<(ActionId, Target)>,
}

/// Reads the page `html`, which is article `number`.
///
/// `more` says that the article goes on in another part, so that a heading
/// which is not here may be there.
pub(crate) fn article(
    title: &str,
    html: &str,
    number: u32,
    more: bool,
    metrics: &DisplayMetrics,
) -> Article {
    let mut document = if html.contains("<pre>") {
        kobo_doc::html::parse(&marked(html, metrics))
    } else {
        kobo_doc::html::parse(html)
    };
    document.title = Some(title.to_owned());
    document.contents = contents(&document);
    let mut links = Vec::new();
    for link in &mut document.links {
        let Some((article, fragment)) = pack::link_target(&link.target) else {
            continue;
        };
        let fragment = fragment.to_owned();
        if article == number && document.anchors.contains_key(&fragment) {
            link.target = fragment;
            continue;
        }
        if article == number && !more && !fragment.is_empty() {
            // A heading that was cut away with what stood under it.
            link.target.clear();
            continue;
        }
        let target = Target { article, fragment };
        let place = links
            .iter()
            .position(|(_, known)| *known == target)
            .unwrap_or(links.len());
        let url = format!("{INSIDE}{place}");
        if place == links.len() {
            links.push((action_id(&url), target));
        }
        link.target = url;
    }
    Article { document, links }
}

/// Whether an address is one of this module's.
pub(crate) fn is_inside(url: &str) -> bool {
    url.starts_with(INSIDE)
}

/// The headings of a long article, for the list it is found by.
///
/// All of them stand under the title. The book reader takes a first level of
/// contents for chapters and gives each a new page, and an article of short
/// sections would be mostly white.
fn contents(document: &Document) -> Vec<Contents> {
    let headings: Vec<(usize, u8, &str)> = document
        .blocks
        .iter()
        .enumerate()
        .skip(1)
        .filter_map(|(block, held)| match held {
            Block::Heading { level, text } if !text.trim().is_empty() => {
                Some((block, *level, text.trim()))
            }
            _ => None,
        })
        .collect();
    let top = headings
        .iter()
        .map(|(_, level, _)| *level)
        .min()
        .unwrap_or(1);
    if headings.len() < 2 {
        return Vec::new();
    }
    let title = Contents {
        title: document.title.clone().unwrap_or_default(),
        block: 0,
        depth: 0,
    };
    std::iter::once(title)
        .chain(headings.into_iter().map(|(block, level, title)| Contents {
            title: title.to_owned(),
            block,
            depth: level - top + 1,
        }))
        .collect()
}

/// Breaks the long lines of every listing where the page will break them, and
/// begins each continued line with an arrow.
///
/// Without a mark there is no telling a line the author broke from one the
/// page did, and in a shell command or a language where the breaks count that
/// is the difference between copying it right and copying it wrong.
///
/// A listing is drawn at the text size of the whole reader and not at the size
/// chosen for the words of the page, so it is measured at the first of them.
fn marked(html: &str, metrics: &DisplayMetrics) -> String {
    let width = metrics.book_page_area(false).width;
    let mut out = String::with_capacity(html.len() + html.len() / 16);
    let mut rest = html;
    kobo_ui::with_text_scale(metrics.text_scale, || {
        while let Some((before, after)) = rest.split_once("<pre>") {
            let (listing, after) = after.split_once("</pre>").unwrap_or((after, ""));
            out.push_str(before);
            out.push_str("<pre>");
            for (at, line) in listing.split('\n').enumerate() {
                if at > 0 {
                    out.push('\n');
                }
                let line = plain(line);
                for (at, piece) in pieces(&line, width, metrics).iter().enumerate() {
                    if at > 0 {
                        let _ = write!(out, "\n{CONTINUED}");
                    }
                    escape(piece, &mut out);
                }
            }
            out.push_str("</pre>");
            rest = after;
        }
    });
    out.push_str(rest);
    out
}

/// A line cut where the page would cut it, with room left for the marks.
fn pieces(line: &str, width: i32, metrics: &DisplayMetrics) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = line.trim_end().to_owned();
    if rest.len() > MAX_MARKED {
        return vec![rest];
    }
    loop {
        let lead = if out.is_empty() { "" } else { CONTINUED };
        let whole = format!("{lead}{rest}");
        let set = kobo_ui::command_lines(&whole, width, metrics);
        if rest.is_empty() || set == [whole] {
            out.push(rest);
            return out;
        }
        // Where the page breaks a line at a space, the piece before it is
        // still how the line begins. Where a word is wider than the page it
        // drops the spaces before the word, and an indent with them, so there
        // the word is cut here instead, at the last letter that fits.
        let words = set
            .first()
            .and_then(|first| first.strip_prefix(lead))
            .filter(|first| !first.trim().is_empty() && rest.starts_with(first))
            .map(str::len);
        let fitting = || {
            let ends: Vec<usize> = rest
                .char_indices()
                .map(|(at, letter)| at + letter.len_utf8())
                .collect();
            let count = ends.partition_point(|end| {
                let piece = format!("{lead}{}", &rest[..*end]);
                rest[..*end].trim().is_empty()
                    || kobo_ui::command_lines(&piece, width, metrics) == [piece]
            });
            ends.get(count.max(1) - 1).copied().unwrap_or(rest.len())
        };
        let at = words.unwrap_or_else(fitting);
        let left = rest[at..].trim_start().to_owned();
        rest.truncate(at);
        out.push(rest);
        if left.is_empty() {
            return out;
        }
        rest = left;
    }
}

/// A listing's text as it was before it was written as HTML. The converter
/// writes these three and no others.
fn plain(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn escape(text: &str, out: &mut String) {
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(character),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::CLARA_BW_METRICS;

    fn built(html: &str) -> Article {
        article("Knot", html, 7, false, &CLARA_BW_METRICS)
    }

    #[test]
    fn links_to_other_articles_are_kept_apart_from_links_on_the_page() {
        let made = built(
            "<h1>Knot</h1><p>See <a href=\"@3#Use\">bends</a>, <a href=\"@7#Here\">below</a>, \
             <a href=\"@3#Use\">bends again</a>, <a href=\"@7#Gone\">gone</a> and \
             <a href=\"https://example.org/\">a site</a>.</p>\
             <h2><span id=\"Here\"></span>Here</h2><p>Words.</p>",
        );
        let targets: Vec<&str> = made
            .document
            .links
            .iter()
            .map(|link| link.target.as_str())
            .collect();
        assert_eq!(
            targets,
            [
                "https://pack.invalid/0",
                "Here",
                "https://pack.invalid/0",
                "",
                "https://example.org/"
            ]
        );
        assert_eq!(
            made.links,
            [(
                action_id("https://pack.invalid/0"),
                Target {
                    article: 3,
                    fragment: "Use".to_owned()
                }
            )]
        );
        assert!(made.document.destination(&made.document.links[1]).is_some());
        assert!(is_inside(targets[0]) && !is_inside(targets[4]));
    }

    #[test]
    fn the_headings_under_the_title_become_the_contents() {
        let made = built(
            "<h1>Knot</h1><p>Words.</p><h2>Use</h2><p>Words.</p><h3>At sea</h3><p>Words.</p>",
        );
        let listed: Vec<(&str, u8)> = made
            .document
            .contents
            .iter()
            .map(|entry| (entry.title.as_str(), entry.depth))
            .collect();
        assert_eq!(listed, [("Knot", 0), ("Use", 1), ("At sea", 2)]);
        assert!(built("<h1>Knot</h1><p>Words.</p><h2>Use</h2>")
            .document
            .contents
            .is_empty());
    }

    #[test]
    fn a_long_line_of_a_listing_shows_where_the_page_broke_it() {
        let command = "cargo run --release --package tools -- --input a.txt --output b.txt \
                       --format plain --verbose --jobs 4 && echo 'x < y'";
        let html = format!(
            "<h1>Run</h1><pre>    short\n{}</pre>",
            command.replace('&', "&amp;").replace('<', "&lt;")
        );
        let made = built(&html);
        let text = made
            .document
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::Preformatted(text) => Some(text.clone()),
                _ => None,
            })
            .expect("the listing is still a listing");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "    short", "an indent is kept");
        assert!(lines.len() > 2, "{lines:?}");
        assert!(!lines[1].starts_with(CONTINUED));
        assert!(lines[2..].iter().all(|line| line.starts_with(CONTINUED)));
        let joined: Vec<&str> = lines[1..]
            .iter()
            .map(|line| line.trim_start_matches(CONTINUED))
            .collect();
        assert_eq!(joined.join(" "), command);
        // What was marked is what is drawn: no line is broken a second time.
        let width = CLARA_BW_METRICS.book_page_area(false).width;
        assert_eq!(
            kobo_ui::command_lines(&text, width, &CLARA_BW_METRICS).len(),
            lines.len()
        );
    }

    #[test]
    fn a_listing_is_broken_for_the_size_it_is_drawn_at_and_not_that_of_the_words() {
        let mut metrics = CLARA_BW_METRICS;
        metrics.text_scale = kobo_ui::TextScale::Largest;
        let html = format!("<h1>Run</h1><pre>{}</pre>", "install the tool ".repeat(8));
        let made = article("Run", &html, 7, false, &metrics);
        let text = made
            .document
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::Preformatted(text) => Some(text.clone()),
                _ => None,
            })
            .expect("the listing is still a listing");
        let width = metrics.book_page_area(false).width;
        let drawn = kobo_ui::with_text_scale(metrics.text_scale, || {
            kobo_ui::command_lines(&text, width, &metrics)
        });
        assert_eq!(drawn.len(), text.lines().count(), "{drawn:?}");
        assert!(drawn[1..].iter().all(|line| line.starts_with(CONTINUED)));
    }

    #[test]
    fn an_indented_word_wider_than_the_page_keeps_its_indent_and_is_marked() {
        let word = "context.set_screen(self.screen(".to_owned() + &"x".repeat(60);
        let made = built(&format!("<h1>Run</h1><pre>    {word}</pre>"));
        let text = made
            .document
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::Preformatted(text) => Some(text.clone()),
                _ => None,
            })
            .expect("the listing is still a listing");
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].starts_with("    context."), "{lines:?}");
        assert!(lines.len() > 1);
        assert!(lines[1..].iter().all(|line| line.starts_with(CONTINUED)));
        let width = CLARA_BW_METRICS.book_page_area(false).width;
        assert_eq!(
            kobo_ui::command_lines(&text, width, &CLARA_BW_METRICS),
            lines
        );
        let joined: String = lines
            .iter()
            .map(|line| line.trim_start_matches(CONTINUED).trim_start())
            .collect();
        assert_eq!(joined, word);
    }

    #[test]
    fn a_line_with_no_place_to_break_is_still_read_to_its_end() {
        let made = built(&format!("<h1>Key</h1><pre>{}</pre>", "ab".repeat(150)));
        let text = made
            .document
            .blocks
            .iter()
            .find_map(|block| block.text())
            .map(str::to_owned);
        assert!(text.is_some());
        let letters: usize = made
            .document
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Preformatted(text) => {
                    Some(text.chars().filter(char::is_ascii_lowercase).count())
                }
                _ => None,
            })
            .sum();
        assert_eq!(letters, 300);
    }
}
