//! Reading one feed into the stories it carries.
//!
//! A feed is cut into its items first and each item is read by itself. A
//! publisher's feed can be close to a megabyte, the paper only ever uses the
//! newest few stories in it, and an item that is damaged should cost that item
//! and nothing after it.

use kobo_xml::{scan, Event};

/// One story as its publisher sent it. `body` is HTML nobody has tidied yet.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Item {
    pub title: String,
    pub link: String,
    pub author: String,
    /// When it was published, in milliseconds since 1970, if the feed says.
    pub stamp: Option<u64>,
    pub body: String,
}

/// What one feed held.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Feed {
    pub title: String,
    /// The language the feed says it is in, such as `en-US`.
    pub language: Option<String>,
    pub items: Vec<Item>,
}

/// The longest body kept for one story. The longest story met in any of the
/// starter feeds is a third of this; past it is a page that carried its whole
/// site along.
const MAX_BODY: usize = 384 * 1024;

/// Reads at most `most` items from the front of a feed, which is where the
/// newest are.
///
/// `None` when the bytes are not a feed at all, such as a sign-in page
/// answering in place of one.
#[must_use]
pub fn read(bytes: &[u8], most: usize) -> Option<Feed> {
    let text = as_text(bytes);
    let head = text.get(..floor(&text, 2_048)).unwrap_or_default();
    let element = if head.contains("<feed") {
        "entry"
    } else if head.contains("<rss") || head.contains("<rdf:RDF") {
        "item"
    } else {
        return None;
    };
    let first = opening(&text, element, 0).unwrap_or(text.len());
    let mut feed = head_of(&text[..first]);
    let mut from = first;
    while feed.items.len() < most {
        let Some(start) = opening(&text, element, from) else {
            break;
        };
        let close = format!("</{element}>");
        // A feed cut short by the size limit ends inside a story. Half a
        // story is not printed as though it were a whole one.
        let Some(end) = text[start..].find(&close).map(|at| start + at) else {
            break;
        };
        let item = item_of(&text[start..end]);
        if !item.title.is_empty() || !item.body.is_empty() {
            feed.items.push(item);
        }
        from = end + close.len();
    }
    Some(feed)
}

/// The bytes as text. Nearly every feed is UTF-8; the few old ones that name
/// Latin-1 in their first line are read as that, because taking them for
/// UTF-8 loses every accent in them.
fn as_text(bytes: &[u8]) -> String {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).to_ascii_lowercase();
    if head.contains("encoding=\"iso-8859-1\"") || head.contains("encoding=\"windows-1252\"") {
        return bytes.iter().map(|&byte| char::from(byte)).collect();
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// The largest character boundary at or below `at`.
fn floor(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Where the next `<name>` or `<name ...>` starts, and not `<names>`.
fn opening(text: &str, name: &str, from: usize) -> Option<usize> {
    let wanted = format!("<{name}");
    let mut from = from;
    while let Some(at) = text.get(from..)?.find(&wanted).map(|at| from + at) {
        let after = text.as_bytes().get(at + wanted.len());
        if after.is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b'>') {
            return Some(at);
        }
        from = at + wanted.len();
    }
    None
}

/// The feed's own title and language, from what comes before its first item.
fn head_of(text: &str) -> Feed {
    let mut feed = Feed::default();
    let mut decoded = Vec::new();
    let mut steps = Vec::new();
    scan(text, &mut decoded, |event| steps.push(event));
    let mut open: Vec<&str> = Vec::new();
    for event in steps {
        match event {
            Event::Open { name, attributes } => {
                if feed.language.is_none() && (name == "feed" || name == "rss") {
                    feed.language = kobo_xml::attribute(attributes, "xml:lang");
                }
                open.push(name);
            }
            Event::Close { .. } => {
                open.pop();
            }
            Event::Text(_) | Event::Owned(_) => {
                let words = said(event, &decoded).trim();
                if words.is_empty() {
                    continue;
                }
                // The title of the feed sits directly in the channel. The
                // picture a channel names has a title too, one step deeper.
                let within = open.len().checked_sub(2).and_then(|at| open.get(at));
                match open.last().copied() {
                    Some("title")
                        if feed.title.is_empty()
                            && within.is_some_and(|name| *name == "channel" || *name == "feed") =>
                    {
                        feed.title = line(words);
                    }
                    Some("language") if feed.language.is_none() => {
                        feed.language = Some(words.to_owned());
                    }
                    _ => {}
                }
            }
        }
    }
    feed
}

/// The words an event carries.
fn said<'a>(event: Event<'a>, decoded: &'a [String]) -> &'a str {
    match event {
        Event::Text(text) => text,
        Event::Owned(at) => decoded.get(at).map_or("", String::as_str),
        Event::Open { .. } | Event::Close { .. } => "",
    }
}

/// One line of plain words from a title or a name, which publishers send with
/// markup and entities in it as often as without.
fn line(text: &str) -> String {
    kobo_html::to_text(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_body(name: &str) -> bool {
    matches!(
        name,
        "content:encoded" | "content" | "description" | "summary"
    )
}

/// Reads one item, from its opening tag up to but not including its close.
fn item_of(text: &str) -> Item {
    let mut decoded = Vec::new();
    let mut steps = Vec::new();
    scan(text, &mut decoded, |event| steps.push(event));
    let mut item = Item::default();
    let mut open: Vec<&str> = Vec::new();
    // What has been gathered for the child of the item now open.
    let mut words = String::new();
    let mut plain = false;
    for event in steps {
        match event {
            Event::Open { name, attributes } => {
                if open.len() == 1 {
                    words.clear();
                    plain = kobo_xml::attribute(attributes, "type").as_deref() == Some("text")
                        || (name == "content" && kobo_xml::attribute(attributes, "type").is_none());
                    if name == "link" && item.link.is_empty() {
                        let relation = kobo_xml::attribute(attributes, "rel");
                        if relation.is_none_or(|relation| relation == "alternate") {
                            item.link = kobo_xml::attribute(attributes, "href").unwrap_or_default();
                        }
                    }
                } else if open.get(1).copied().is_some_and(is_body) {
                    // Atom may send a story as real elements rather than as
                    // text holding HTML, and they are put back as they were.
                    words.push('<');
                    words.push_str(name);
                    words.push(' ');
                    words.push_str(attributes.trim());
                    words.push('>');
                }
                open.push(name);
            }
            Event::Close { name } => {
                if open.len() == 2 {
                    keep(&mut item, open[1], &words, plain);
                    words.clear();
                } else if open.len() > 2 && open[1] == "author" && name == "name" {
                    item.author = line(&words);
                } else if open.len() > 2 && is_body(open[1]) {
                    words.push_str("</");
                    words.push_str(name);
                    words.push('>');
                }
                open.pop();
            }
            Event::Text(_) | Event::Owned(_) => {
                let text = said(event, &decoded);
                if open.len() > 2 && is_body(open[1]) {
                    escape(text, &mut words);
                } else {
                    words.push_str(text);
                }
            }
        }
    }
    item
}

/// Files what one child of an item said.
fn keep(item: &mut Item, name: &str, words: &str, plain: bool) {
    let trimmed = words.trim();
    if trimmed.is_empty() {
        return;
    }
    match name {
        "title" if item.title.is_empty() => item.title = line(trimmed),
        "link" if item.link.is_empty() => trimmed.clone_into(&mut item.link),
        "guid" | "id" if item.link.is_empty() && trimmed.starts_with("https://") => {
            trimmed.clone_into(&mut item.link);
        }
        "dc:creator" | "author" if item.author.is_empty() => item.author = line(trimmed),
        "pubDate" | "published" | "dc:date" => {
            item.stamp = moment(trimmed).or(item.stamp);
        }
        "updated" if item.stamp.is_none() => item.stamp = moment(trimmed),
        _ if is_body(name) && trimmed.len() > item.body.len() && trimmed.len() <= MAX_BODY => {
            // A feed that sends both a summary and the story names them
            // differently from the next feed. The longer one is the story.
            if plain && !trimmed.contains("</") {
                item.body.clear();
                for paragraph in trimmed.split("\n\n") {
                    item.body.push_str("<p>");
                    escape(paragraph, &mut item.body);
                    item.body.push_str("</p>");
                }
            } else {
                trimmed.clone_into(&mut item.body);
            }
        }
        _ => {}
    }
}

/// Writes text so that it reads as itself inside HTML.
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

/// A feed's date in milliseconds since 1970.
///
/// Atom writes `2026-12-25T06:30:00Z`, which the shared reader of stamps
/// takes as it is. RSS writes `Fri, 25 Dec 2026 06:30:00 +0000`, which is
/// turned round into the first form here.
#[must_use]
pub fn moment(stamp: &str) -> Option<u64> {
    if let Some(millis) = kobo_sdk::when::stamp_millis(stamp) {
        return Some(millis);
    }
    let mut parts = stamp
        .split_once(", ")
        .map_or(stamp, |(_, rest)| rest)
        .split_whitespace();
    let day: u8 = parts.next()?.parse().ok()?;
    let month = parts.next()?;
    let month = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ]
    .iter()
    .position(|name| month.to_ascii_lowercase().starts_with(name))?
        + 1;
    let year: u16 = parts.next()?.parse().ok()?;
    let year = if year < 100 { year + 2_000 } else { year };
    let clock = parts.next().unwrap_or("00:00:00");
    // The American zone names are allowed by the format and still used. One
    // that is not known is read as Greenwich, at worst a few hours out.
    let zone = match parts.next().unwrap_or("Z") {
        zone if zone.starts_with(['+', '-']) => zone.to_owned(),
        "EST" | "CDT" => "-0500".to_owned(),
        "EDT" => "-0400".to_owned(),
        "CST" | "MDT" => "-0600".to_owned(),
        "MST" | "PDT" => "-0700".to_owned(),
        "PST" => "-0800".to_owned(),
        _ => "Z".to_owned(),
    };
    kobo_sdk::when::stamp_millis(&format!("{year:04}-{month:02}-{day:02}T{clock}{zone}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RSS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel><title>The Harbour &amp; Hill</title><language>en-GB</language>
<image><title>A badge</title></image>
<item><title>Ferry <![CDATA[<i>Wren</i>]]> returns</title><link>https://example.org/wren</link>
<dc:creator>A. Keeper</dc:creator><pubDate>Fri, 25 Dec 2026 06:30:00 +0100</pubDate>
<description>A short line.</description>
<content:encoded><![CDATA[<p>The ferry came back at six.</p><p>The crew went home &amp; slept.</p>]]></content:encoded></item>
<item><title>Second</title><guid>https://example.org/second</guid><description>&lt;p&gt;Only this.&lt;/p&gt;</description></item>
<item><title>Cut off"#;

    #[test]
    fn an_rss_feed_gives_its_name_its_language_and_its_whole_stories() {
        let feed = read(RSS.as_bytes(), 10).expect("a feed");
        assert_eq!(feed.title, "The Harbour & Hill");
        assert_eq!(feed.language.as_deref(), Some("en-GB"));
        assert_eq!(feed.items.len(), 2, "half a story is left out");
        let first = &feed.items[0];
        assert_eq!(first.title, "Ferry Wren returns");
        assert_eq!(first.link, "https://example.org/wren");
        assert_eq!(first.author, "A. Keeper");
        assert!(first.body.starts_with("<p>The ferry came back at six.</p>"));
        assert_eq!(first.stamp, moment("2026-12-25T05:30:00Z"));
        assert_eq!(feed.items[1].body, "<p>Only this.</p>");
        assert_eq!(feed.items[1].link, "https://example.org/second");
    }

    #[test]
    fn an_atom_feed_is_read_whether_its_stories_are_text_or_elements() {
        let feed = read(
            br#"<feed xml:lang="en"><title>Notes</title>
<entry><title>One</title><link rel="self" href="https://example.org/self"/>
<link rel="alternate" href="https://example.org/one"/><author><name>B. Pilot</name></author>
<updated>2026-12-24T10:00:00Z</updated><published>2026-12-23T10:00:00Z</published>
<content type="xhtml"><div><p>Real <em>elements</em> &amp; words.</p></div></content></entry>
<entry><title>Two</title><content type="html">&lt;p&gt;Escaped.&lt;/p&gt;</content></entry></feed>"#,
            10,
        )
        .expect("a feed");
        assert_eq!(feed.language.as_deref(), Some("en"));
        assert_eq!(feed.items[0].link, "https://example.org/one");
        assert_eq!(feed.items[0].author, "B. Pilot");
        assert_eq!(feed.items[0].stamp, moment("2026-12-23T10:00:00Z"));
        assert!(feed.items[0].body.contains("<em >elements</em>"));
        assert!(feed.items[0].body.contains("&amp; words."));
        assert_eq!(feed.items[1].body, "<p>Escaped.</p>");
    }

    #[test]
    fn a_page_that_is_not_a_feed_is_refused() {
        assert_eq!(read(b"<!doctype html><title>Sign in</title>", 10), None);
        assert_eq!(read(b"", 10), None);
        assert_eq!(read(&[0xff, 0x00, 0x3c], 10), None);
    }

    #[test]
    fn no_more_items_are_read_than_were_asked_for() {
        assert_eq!(read(RSS.as_bytes(), 1).expect("a feed").items.len(), 1);
    }

    #[test]
    fn an_old_feed_in_latin_one_keeps_its_accents() {
        let mut bytes =
            b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><rss><channel><title>Caf".to_vec();
        bytes.push(0xe9);
        bytes.extend_from_slice(b"</title><item><title>x</title></item></channel></rss>");
        assert_eq!(read(&bytes, 5).expect("a feed").title, "Caf\u{e9}");
    }

    #[test]
    fn dates_in_both_forms_name_the_same_moment() {
        assert_eq!(
            moment("Fri, 25 Dec 2026 06:30:00 EST"),
            moment("2026-12-25T11:30:00Z")
        );
        assert_eq!(
            moment("5 Jan 26 06:30 +0000"),
            moment("2026-01-05T06:30:00Z")
        );
        assert_eq!(moment("next Tuesday"), None);
    }
}
