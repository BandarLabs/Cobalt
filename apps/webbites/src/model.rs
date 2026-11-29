//! What the app holds about a `WebBites` account: feeds, articles, bookmarks.
//!
//! Everything here is bounded, because the whole of it is written to the
//! reader's storage after every sync and read back at every start. Text from
//! the server is tidied on the way in (one line, no emoji the panel's face
//! cannot draw) so that a title never breaks a screen.

use kobo_json::Value;
use std::fmt::Write as _;

/// Articles kept per list, and the most one list may ever grow to.
pub const MAX_ITEMS: usize = 150;
pub const MAX_SUBSCRIPTIONS: usize = 200;
pub const MAX_BOOKMARKS: usize = 100;
const MAX_TITLE: usize = 200;
const MAX_EXCERPT: usize = 240;
const MAX_TEXT: usize = 1200;
/// The most one article's text may weigh, as the reader opens it.
pub const MAX_BODY: usize = 480 * 1024;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Subscription {
    pub id: String,
    pub title: String,
    pub unread: u32,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Item {
    pub id: String,
    pub feed_id: String,
    pub feed: String,
    pub title: String,
    /// ISO 8601, as the server sent it; shown as a day.
    pub published: String,
    pub excerpt: String,
    pub read: bool,
    pub later: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Bookmark {
    pub id: String,
    pub title: String,
    pub url: String,
    pub author: String,
    pub description: String,
    pub summary: String,
    pub note: String,
    pub created: String,
}

/// One page of a list, and where the next one starts.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next: Option<String>,
}

/// The AI summary of an article, when the server has written one.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Summary {
    pub tldr: String,
    pub points: Vec<(String, String)>,
}

/// An article as the reader opens it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Detail {
    pub id: String,
    pub title: String,
    pub feed: String,
    pub author: String,
    pub published: String,
    pub rss_html: String,
    pub rss_text: String,
    pub extracted_url: Option<String>,
    pub extracted_text: String,
    pub summary: Option<Summary>,
}

/// Everything shown without the network, which is what is saved.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Cache {
    pub subs: Vec<Subscription>,
    pub total_unread: u32,
    pub unread: Vec<Item>,
    pub unread_next: Option<String>,
    pub later: Vec<Item>,
    pub later_next: Option<String>,
    pub bookmarks: Vec<Bookmark>,
    pub bookmarks_next: Option<String>,
}

/// One line of plain text no longer than `limit` characters.
///
/// Whitespace runs collapse, controls and the pictographs the reader's face
/// has no glyph for are dropped, and a cut ends in an ellipsis.
#[must_use]
pub fn tidy(text: &str, limit: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut gap = false;
    for c in text.chars() {
        if c.is_whitespace() || c == '\u{200b}' {
            gap = !out.is_empty();
            continue;
        }
        if c.is_control() || !drawable(c) {
            continue;
        }
        if count >= limit {
            out.push('\u{2026}');
            return out;
        }
        if gap {
            out.push(' ');
            count += 1;
            gap = false;
        }
        out.push(c);
        count += 1;
    }
    out
}

/// Pictographs and joiners are drawn as empty boxes by the reader's typeface.
const fn drawable(c: char) -> bool {
    !matches!(
        c as u32,
        0x200d | 0xfe00..=0xfe0f | 0x2600..=0x27bf | 0x1f000..=0x1faff | 0xe0000..=0xe007f
    )
}

/// An id the server may have issued: short, and nothing that could be a path.
#[must_use]
pub fn valid_id(text: &str) -> bool {
    (8..=32).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// `2026-11-29T08:13:20.000Z` as `29 Nov 2026`; anything else as nothing.
#[must_use]
pub fn day(stamp: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut parts = stamp.get(..10).unwrap_or("").split('-');
    let (Some(year), Some(month), Some(day)) = (parts.next(), parts.next(), parts.next()) else {
        return String::new();
    };
    match (
        year.parse::<u16>(),
        month.parse::<usize>().ok().filter(|m| (1..=12).contains(m)),
        day.parse::<u8>(),
    ) {
        (Ok(year), Some(month), Ok(day)) if (1..=31).contains(&day) => {
            format!("{day} {} {year}", MONTHS[month - 1])
        }
        _ => String::new(),
    }
}

fn text_of(value: &Value, key: &str, limit: usize) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(|text| tidy(text, limit))
        .unwrap_or_default()
}

fn cursor_of(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|cursor| {
            (1..=128).contains(&cursor.len())
                && cursor
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
        .map(str::to_owned)
}

/// A `before` value for the bookmark list: an instant, nothing else.
pub(crate) fn instant_of(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|stamp| {
            (20..=30).contains(&stamp.len())
                && stamp
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b':' | b'.' | b'T' | b'Z'))
        })
        .map(str::to_owned)
}

pub(crate) fn count_of(value: &Value, key: &str) -> u32 {
    value
        .get(key)
        .and_then(Value::as_i64)
        .map_or(0, |n| u32::try_from(n.max(0)).unwrap_or(u32::MAX))
}

impl Subscription {
    pub(crate) fn from_json(value: &Value) -> Option<Self> {
        let id = value.get("id")?.as_str().filter(|id| valid_id(id))?;
        let named = |text: String| Some(text).filter(|text| !text.is_empty());
        let title = named(text_of(value, "title", MAX_TITLE))
            .or_else(|| {
                value
                    .get("feed")
                    .and_then(|feed| named(text_of(feed, "title", MAX_TITLE)))
            })
            .unwrap_or_else(|| "Untitled feed".into());
        Some(Self {
            id: id.to_owned(),
            title,
            unread: count_of(value, "unreadCount"),
        })
    }
}

impl Item {
    pub(crate) fn from_json(value: &Value) -> Option<Self> {
        let id = value.get("id")?.as_str().filter(|id| valid_id(id))?;
        let title = text_of(value, "title", MAX_TITLE);
        Some(Self {
            id: id.to_owned(),
            feed_id: value
                .get("feedId")
                .and_then(Value::as_str)
                .filter(|id| valid_id(id))
                .unwrap_or_default()
                .to_owned(),
            feed: text_of(value, "feedTitle", MAX_TITLE),
            title: if title.is_empty() {
                "Untitled".into()
            } else {
                title
            },
            published: value
                .get("publishedAt")
                .and_then(Value::as_str)
                .filter(|stamp| stamp.len() <= 40)
                .unwrap_or_default()
                .to_owned(),
            excerpt: text_of(value, "excerpt", MAX_EXCERPT),
            read: value
                .get("isRead")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            later: value
                .get("isReadLater")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }

    fn to_json(&self) -> Value {
        Value::Object(vec![
            ("id".into(), self.id.as_str().into()),
            ("feedId".into(), self.feed_id.as_str().into()),
            ("feedTitle".into(), self.feed.as_str().into()),
            ("title".into(), self.title.as_str().into()),
            ("publishedAt".into(), self.published.as_str().into()),
            ("excerpt".into(), self.excerpt.as_str().into()),
            ("isRead".into(), self.read.into()),
            ("isReadLater".into(), self.later.into()),
        ])
    }
}

/// The AI summary object, flattened to what the reader shows.
fn summary_of(value: &Value) -> Option<Summary> {
    let tldr = text_of(value, "tldr", MAX_TEXT);
    let points: Vec<(String, String)> = value
        .get("pointsThatBestDescribeThePage")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|point| {
            let title = text_of(point, "title", MAX_TITLE);
            let line = text_of(point, "oneLineDescription", MAX_EXCERPT);
            (!title.is_empty() || !line.is_empty()).then_some((title, line))
        })
        .take(8)
        .collect();
    (!tldr.is_empty() || !points.is_empty()).then_some(Summary { tldr, points })
}

impl Summary {
    /// The summary as one run of text, for a place that has no markup.
    #[must_use]
    pub fn to_lines(&self) -> String {
        let mut out = self.tldr.clone();
        for (title, line) in &self.points {
            if !out.is_empty() {
                out.push(' ');
            }
            let _ = write!(out, "{title}. {line}");
        }
        tidy(&out, MAX_TEXT)
    }
}

impl Bookmark {
    pub(crate) fn from_json(value: &Value) -> Option<Self> {
        let id = value.get("id")?.as_str().filter(|id| valid_id(id))?;
        let title = text_of(value, "title", MAX_TITLE);
        let summary = value.get("summary").map_or_else(String::new, |summary| {
            summary.as_str().map_or_else(
                || summary_of(summary).map_or_else(String::new, |parsed| parsed.to_lines()),
                |text| tidy(text, MAX_TEXT),
            )
        });
        Some(Self {
            id: id.to_owned(),
            title: if title.is_empty() {
                "Untitled".into()
            } else {
                title
            },
            url: value
                .get("url")
                .and_then(Value::as_str)
                .filter(|url| url.len() <= 2048 && !url.chars().any(char::is_control))
                .unwrap_or_default()
                .to_owned(),
            author: text_of(value, "author", MAX_TITLE),
            description: text_of(value, "description", MAX_TEXT),
            summary,
            note: [
                text_of(value, "note", MAX_TEXT),
                text_of(value, "textNote", MAX_TEXT),
            ]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
            created: value
                .get("createdAt")
                .and_then(Value::as_str)
                .filter(|stamp| stamp.len() <= 40)
                .unwrap_or_default()
                .to_owned(),
        })
    }

    fn to_json(&self) -> Value {
        Value::Object(vec![
            ("id".into(), self.id.as_str().into()),
            ("title".into(), self.title.as_str().into()),
            ("url".into(), self.url.as_str().into()),
            ("author".into(), self.author.as_str().into()),
            ("description".into(), self.description.as_str().into()),
            ("summary".into(), self.summary.as_str().into()),
            ("note".into(), self.note.as_str().into()),
            ("createdAt".into(), self.created.as_str().into()),
        ])
    }
}

impl Detail {
    pub(crate) fn from_json(value: &Value) -> Option<Self> {
        let item = value.get("item").unwrap_or(value);
        let id = item.get("id")?.as_str().filter(|id| valid_id(id))?;
        let long = |key: &str| {
            item.get(key)
                .and_then(Value::as_str)
                .filter(|text| text.len() <= MAX_BODY)
                .unwrap_or_default()
                .to_owned()
        };
        let title = text_of(item, "title", MAX_TITLE);
        Some(Self {
            id: id.to_owned(),
            title: if title.is_empty() {
                "Untitled".into()
            } else {
                title
            },
            feed: text_of(item, "feedTitle", MAX_TITLE),
            author: text_of(item, "author", MAX_TITLE),
            published: item
                .get("publishedAt")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .chars()
                .take(40)
                .collect(),
            rss_html: long("rssContentHtml"),
            rss_text: long("rssContentText"),
            extracted_url: item
                .get("extractedFileUrl")
                .and_then(Value::as_str)
                .filter(|url| {
                    url.len() <= 2048
                        && url.starts_with("https://")
                        && !url.chars().any(|c| c.is_control() || c == ' ')
                })
                .map(str::to_owned),
            extracted_text: long("extractedText"),
            summary: item.get("aiSummary").and_then(summary_of),
        })
    }
}

impl Cache {
    /// The unread count of one feed, after a local change to one of its
    /// articles. A count never goes below nothing.
    pub fn adjust(&mut self, feed_id: &str, delta: i32) {
        let apply = |count: u32| {
            if delta >= 0 {
                count.saturating_add(delta.unsigned_abs())
            } else {
                count.saturating_sub(delta.unsigned_abs())
            }
        };
        if let Some(sub) = self.subs.iter_mut().find(|sub| sub.id == feed_id) {
            sub.unread = apply(sub.unread);
        }
        self.total_unread = apply(self.total_unread);
    }

    /// Sets the read state of an article everywhere it is held, and keeps the
    /// counts in step. Returns the feed it belongs to when the state changed.
    pub fn set_read(&mut self, id: &str, read: bool) -> Option<String> {
        let mut changed = None;
        for item in self.unread.iter_mut().chain(self.later.iter_mut()) {
            if item.id == id {
                if item.read != read && changed.is_none() {
                    changed = Some(item.feed_id.clone());
                }
                item.read = read;
            }
        }
        if let Some(feed) = &changed {
            self.adjust(feed, if read { -1 } else { 1 });
        }
        changed
    }

    /// Puts an article on the Read later shelf, or takes it off.
    pub fn set_later(&mut self, id: &str, later: bool) {
        let mut found: Option<Item> = None;
        for item in self.unread.iter_mut().chain(self.later.iter_mut()) {
            if item.id == id {
                item.later = later;
                found.get_or_insert_with(|| item.clone());
            }
        }
        if !later {
            self.later.retain(|item| item.id != id);
        } else if !self.later.iter().any(|item| item.id == id) {
            if let Some(item) = found {
                self.later.insert(0, item);
            }
        }
    }

    /// Everything of one feed, or of every feed, read at once.
    pub fn mark_all_read(&mut self, feed_id: Option<&str>) {
        for item in self.unread.iter_mut().chain(self.later.iter_mut()) {
            if feed_id.is_none_or(|feed| item.feed_id == feed) {
                item.read = true;
            }
        }
        for sub in &mut self.subs {
            if feed_id.is_none_or(|feed| sub.id == feed) {
                sub.unread = 0;
            }
        }
        self.total_unread = self.subs.iter().map(|sub| sub.unread).sum();
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let cursor = |next: &Option<String>| next.as_deref().map_or(Value::Null, Value::from);
        let items = |items: &[Item]| Value::Array(items.iter().map(Item::to_json).collect());
        Value::Object(vec![
            (
                "subscriptions".into(),
                Value::Array(
                    self.subs
                        .iter()
                        .map(|sub| {
                            Value::Object(vec![
                                ("id".into(), sub.id.as_str().into()),
                                ("title".into(), sub.title.as_str().into()),
                                ("unreadCount".into(), sub.unread.into()),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("totalUnread".into(), self.total_unread.into()),
            ("unread".into(), items(&self.unread)),
            ("unreadNext".into(), cursor(&self.unread_next)),
            ("later".into(), items(&self.later)),
            ("laterNext".into(), cursor(&self.later_next)),
            (
                "bookmarks".into(),
                Value::Array(self.bookmarks.iter().map(Bookmark::to_json).collect()),
            ),
            ("bookmarksNext".into(), cursor(&self.bookmarks_next)),
        ])
        .to_json()
        .into_bytes()
    }

    /// Reads a saved cache back. Anything that does not parse is nothing:
    /// a cache is a copy, and the next sync makes a new one.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let value = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
        if !matches!(value, Value::Object(_)) {
            return None;
        }
        let list = |key: &str| value.get(key).and_then(Value::as_array).unwrap_or_default();
        Some(Self {
            subs: list("subscriptions")
                .iter()
                .filter_map(Subscription::from_json)
                .take(MAX_SUBSCRIPTIONS)
                .collect(),
            total_unread: count_of(&value, "totalUnread"),
            unread: list("unread")
                .iter()
                .filter_map(Item::from_json)
                .take(MAX_ITEMS)
                .collect(),
            unread_next: cursor_of(&value, "unreadNext"),
            later: list("later")
                .iter()
                .filter_map(Item::from_json)
                .take(MAX_ITEMS)
                .collect(),
            later_next: cursor_of(&value, "laterNext"),
            bookmarks: list("bookmarks")
                .iter()
                .filter_map(Bookmark::from_json)
                .take(MAX_BOOKMARKS)
                .collect(),
            bookmarks_next: instant_of(&value, "bookmarksNext"),
        })
    }
}

pub(crate) fn cursor(value: &Value, key: &str) -> Option<String> {
    cursor_of(value, key)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Plain text as paragraphs of markup.
fn paragraphs(text: &str) -> String {
    text.split("\n\n")
        .map(str::trim)
        .filter(|paragraph| !paragraph.is_empty())
        .fold(String::new(), |mut out, paragraph| {
            let _ = write!(out, "<p>{}</p>", escape(paragraph));
            out
        })
}

/// Removes `[Image: caption url]` markers and image tags: this reader has no
/// use for pictures, and a marker in the middle of a paragraph is noise.
#[must_use]
pub fn without_images(markup: &str) -> String {
    let mut out = String::with_capacity(markup.len());
    let mut rest = markup;
    loop {
        let marker = rest.find("[Image:");
        let tag = rest
            .as_bytes()
            .windows(4)
            .position(|w| w[0] == b'<' && w[1..4].eq_ignore_ascii_case(b"img"));
        let (at, closer) = match (marker, tag) {
            (Some(m), Some(t)) if t < m => (t, '>'),
            (Some(m), _) => (m, ']'),
            (None, Some(t)) => (t, '>'),
            (None, None) => break,
        };
        out.push_str(&rest[..at]);
        let Some(end) = rest[at..].find(closer) else {
            rest = "";
            break;
        };
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    out
}

fn byline(parts: &[&str]) -> String {
    let line = parts
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" - ");
    if line.is_empty() {
        line
    } else {
        format!("<p><em>{}</em></p>", escape(&line))
    }
}

impl Detail {
    /// The markup the reader opens: the AI summary first, as a short block,
    /// then the article. `file` is the extracted article file when it came;
    /// without it the extracted text is read, and without that the body the
    /// feed itself carried.
    #[must_use]
    pub fn markup(&self, file: Option<&str>) -> String {
        let mut out = byline(&[&self.feed, &self.author, &day(&self.published)]);
        if let Some(summary) = &self.summary {
            out.push_str("<h2>Summary</h2>");
            if !summary.tldr.is_empty() {
                let _ = write!(out, "<p>{}</p>", escape(&summary.tldr));
            }
            if !summary.points.is_empty() {
                out.push_str("<ul>");
                for (title, line) in &summary.points {
                    let _ = write!(
                        out,
                        "<li><strong>{}</strong> {}</li>",
                        escape(title),
                        escape(line)
                    );
                }
                out.push_str("</ul>");
            }
            out.push_str("<h2>Article</h2>");
        }
        let body = match file.map(str::trim).filter(|file| !file.is_empty()) {
            Some(file) => without_images(file),
            None if !self.extracted_text.trim().is_empty() => {
                paragraphs(&without_images(&self.extracted_text))
            }
            None if !self.rss_html.trim().is_empty() => without_images(&self.rss_html),
            None => paragraphs(&without_images(&self.rss_text)),
        };
        out.push_str(&body);
        out
    }
}

impl Bookmark {
    /// What a bookmark can be read as. The service's bookmark list carries the
    /// description, the summary and the notes but not the saved page text.
    #[must_use]
    pub fn markup(&self) -> String {
        let mut out = byline(&[&self.author, &day(&self.created)]);
        if !self.url.is_empty() {
            let _ = write!(out, "<p>{}</p>", escape(&self.url));
        }
        for (heading, text) in [
            ("Description", &self.description),
            ("Summary", &self.summary),
            ("Notes", &self.note),
        ] {
            if !text.is_empty() {
                let _ = write!(out, "<h2>{heading}</h2><p>{}</p>", escape(text));
            }
        }
        if out.is_empty() {
            out.push_str("<p>This bookmark has no description or notes to show.</p>");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidy_makes_one_short_drawable_line() {
        assert_eq!(tidy("  A\n\tlong   title  ", 50), "A long title");
        assert_eq!(tidy("Fire \u{1f525} news \u{2728}", 50), "Fire news");
        assert_eq!(tidy("abcdefghij", 5), "abcde\u{2026}");
        assert_eq!(tidy("abcde", 5), "abcde");
        assert_eq!(tidy("", 5), "");
    }

    #[test]
    fn days_are_said_or_left_out() {
        assert_eq!(day("2026-11-29T08:13:20.000Z"), "29 Nov 2026");
        assert_eq!(day("2026-13-29"), "");
        assert_eq!(day("yesterday"), "");
        assert_eq!(day(""), "");
    }

    #[test]
    fn image_markers_and_tags_are_removed() {
        assert_eq!(
            without_images(
                "<p>One [Image: a cat https://x.example/c.jpg] two</p><img src=\"a\"><IMG alt=x>end"
            ),
            "<p>One  two</p>end"
        );
        assert_eq!(without_images("broken [Image: never closed"), "broken ");
        assert_eq!(without_images("plain"), "plain");
    }

    #[test]
    fn the_cache_survives_a_round_trip_and_junk_is_nothing() {
        let cache = Cache {
            subs: vec![Subscription {
                id: "AbCdEfGh12".into(),
                title: "A \"feed\"".into(),
                unread: 3,
            }],
            total_unread: 3,
            unread: vec![Item {
                id: "ItemItem01".into(),
                feed_id: "AbCdEfGh12".into(),
                feed: "A \"feed\"".into(),
                title: "Title".into(),
                published: "2026-11-29T08:13:20.000Z".into(),
                excerpt: "Words".into(),
                read: false,
                later: true,
            }],
            unread_next: Some("abc_-9".into()),
            bookmarks_next: Some("2026-11-29T08:13:20.000Z".into()),
            ..Cache::default()
        };
        assert_eq!(Cache::decode(&cache.encode()), Some(cache));
        assert_eq!(Cache::decode(b"not json"), None);
        assert_eq!(Cache::decode(b"[]"), None);
        assert_eq!(Cache::decode(b"{}").map(|c| c.subs.len()), Some(0));
    }

    #[test]
    fn local_changes_keep_the_counts_in_step() {
        let item = |id: &str| Item {
            id: id.into(),
            feed_id: "AbCdEfGh12".into(),
            ..Item::default()
        };
        let mut cache = Cache {
            subs: vec![Subscription {
                id: "AbCdEfGh12".into(),
                title: "Feed".into(),
                unread: 2,
            }],
            total_unread: 2,
            unread: vec![item("ItemItem01"), item("ItemItem02")],
            ..Cache::default()
        };
        assert_eq!(
            cache.set_read("ItemItem01", true).as_deref(),
            Some("AbCdEfGh12")
        );
        assert_eq!((cache.subs[0].unread, cache.total_unread), (1, 1));
        assert_eq!(cache.set_read("ItemItem01", true), None, "already read");
        cache.set_read("ItemItem01", false);
        assert_eq!(cache.total_unread, 2);
        cache.set_later("ItemItem02", true);
        assert_eq!(cache.later.len(), 1);
        cache.set_later("ItemItem02", false);
        assert!(cache.later.is_empty());
        cache.mark_all_read(Some("AbCdEfGh12"));
        assert!(cache.unread.iter().all(|i| i.read));
        assert_eq!(cache.total_unread, 0);
    }

    #[test]
    fn the_reader_gets_the_summary_then_the_best_body() {
        let detail = Detail {
            title: "T".into(),
            feed: "Feed".into(),
            rss_html: "<p>from the feed</p>".into(),
            extracted_text: "from text\n\nsecond [Image: x y]".into(),
            summary: Some(Summary {
                tldr: "Short & sweet".into(),
                points: vec![("Point".into(), "line".into())],
            }),
            ..Detail::default()
        };
        let with_file = detail.markup(Some("<p>from the file</p>"));
        let summary_at = with_file.find("Short &amp; sweet").unwrap();
        assert!(summary_at < with_file.find("from the file").unwrap());
        assert!(!with_file.contains("from text"));
        let without_file = detail.markup(None);
        assert!(without_file.contains("<p>from text</p><p>second</p>"));
        let feed_only = Detail {
            extracted_text: String::new(),
            summary: None,
            ..detail
        };
        assert!(feed_only.markup(None).contains("from the feed"));
        assert!(!feed_only.markup(None).contains("Summary"));
    }
}
