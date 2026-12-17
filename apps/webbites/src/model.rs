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
pub const MAX_BOARDS: usize = 100;
/// The most bookmarks of one board that are held for reading offline.
pub const MAX_BOARD_ITEMS: usize = 50;
const MAX_TITLE: usize = 200;
const MAX_EXCERPT: usize = 240;
const MAX_TEXT: usize = 1200;
/// The most articles held for one feed that is always kept offline.
pub const MAX_FEED_ITEMS: usize = 200;
/// The most one article's text may weigh, as the reader opens it.
pub const MAX_BODY: usize = 480 * 1024;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Subscription {
    pub id: String,
    pub title: String,
    pub unread: u32,
    /// The feed's own icon, when it has one.
    pub icon: String,
    /// The owner has automatic full-text extraction on for this feed.
    pub extraction: bool,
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
    /// The article's lead picture, an `https` address, for the list.
    pub image: String,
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
    /// A preview picture of the saved page, when it has one.
    pub image: String,
}

/// A board of saved bookmarks.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Board {
    pub id: String,
    pub name: String,
    pub count: u32,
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
    /// Where the article lives on the web, which pictures are named against.
    pub link: String,
    /// The lead picture, when the article has one.
    pub image: String,
    /// A saved bookmark rather than a feed article: read with its screenshot,
    /// address, description and notes around the saved page.
    pub bookmark: bool,
    pub screenshot: String,
    pub description: String,
    pub note: String,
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
    pub boards: Vec<Board>,
    /// The boards kept on the reader, by id.
    pub offline: Vec<String>,
    /// What each kept board held at the last sync, so it lists with no network.
    pub board_lists: Vec<(String, Vec<Bookmark>)>,
    /// The feeds whose latest articles are always kept on the reader, by id.
    pub offline_feeds: Vec<String>,
    /// The latest articles of each of those feeds at the last sync.
    pub feed_lists: Vec<(String, Vec<Item>)>,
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

/// An `http` or `https` address the server sent, or nothing: short, and with
/// no space or control character that could break a request line.
fn web_address(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|url| {
            url.len() <= 1024
                && (url.starts_with("https://") || url.starts_with("http://"))
                && !url.chars().any(|c| c.is_control() || c == ' ')
        })
        .unwrap_or_default()
        .to_owned()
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
            // The service nests it under the feed; the kept copy holds it flat.
            icon: Some(web_address(value, "iconUrl"))
                .filter(|icon| !icon.is_empty())
                .or_else(|| {
                    value
                        .get("feed")
                        .map(|feed| web_address(feed, "iconUrl"))
                        .filter(|icon| !icon.is_empty())
                })
                .unwrap_or_default(),
            extraction: value
                .get("extractionEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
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
            image: web_address(value, "imageUrl"),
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
            ("imageUrl".into(), self.image.as_str().into()),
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
        let note_text = plain(
            value
                .get("textNote")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        );
        // A board's entries name these the way the saved page does.
        let first = |keys: [&str; 2], limit| {
            keys.iter()
                .map(|key| text_of(value, key, limit))
                .find(|text| !text.is_empty())
                .unwrap_or_default()
        };
        let title = first(["title", "siteTitle"], MAX_TITLE);
        let title = if title.is_empty() && !note_text.is_empty() {
            tidy(&note_text, 60)
        } else {
            title
        };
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
            description: first(["description", "siteDescription"], MAX_TEXT),
            summary,
            note: [text_of(value, "note", MAX_TEXT), tidy(&note_text, MAX_TEXT)]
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
            image: Some(web_address(value, "image"))
                .filter(|image| !image.is_empty())
                .unwrap_or_else(|| web_address(value, "OGImage")),
        })
    }

    fn to_json(&self) -> Value {
        Value::Object(vec![
            ("id".into(), self.id.as_str().into()),
            ("title".into(), self.title.as_str().into()),
            ("image".into(), self.image.as_str().into()),
            ("url".into(), self.url.as_str().into()),
            ("author".into(), self.author.as_str().into()),
            ("description".into(), self.description.as_str().into()),
            ("summary".into(), self.summary.as_str().into()),
            ("note".into(), self.note.as_str().into()),
            ("createdAt".into(), self.created.as_str().into()),
        ])
    }
}

/// The words of a piece of markup: tags gone, the common entities back.
fn plain(markup: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in markup.chars() {
        match c {
            '<' => {
                inside = true;
                out.push(' ');
            }
            '>' if inside => inside = false,
            c if !inside => out.push(c),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

impl Board {
    pub(crate) fn from_json(value: &Value) -> Option<Self> {
        let id = value.get("id")?.as_str().filter(|id| valid_id(id))?;
        // Folders group boards and hold no bookmarks of their own.
        if value.get("kind").and_then(Value::as_str) == Some("folder") {
            return None;
        }
        let name = text_of(value, "name", MAX_TITLE);
        Some(Self {
            id: id.to_owned(),
            name: if name.is_empty() {
                "Untitled board".into()
            } else {
                name
            },
            count: count_of(value, "bookmarkCount"),
        })
    }

    fn to_json(&self) -> Value {
        Value::Object(vec![
            ("id".into(), self.id.as_str().into()),
            ("name".into(), self.name.as_str().into()),
            ("bookmarkCount".into(), self.count.into()),
        ])
    }
}

impl Detail {
    /// A saved bookmark, as `/v1/api/bookmarks/<id>` sends it.
    pub(crate) fn from_bookmark_json(value: &Value) -> Option<Self> {
        let id = value.get("id")?.as_str().filter(|id| valid_id(id))?;
        let long = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .filter(|text| text.len() <= MAX_BODY)
                .unwrap_or_default()
                .to_owned()
        };
        let bookmark = Bookmark::from_json(value)?;
        Some(Self {
            id: id.to_owned(),
            title: bookmark.title,
            author: bookmark.author,
            published: bookmark.created,
            // A note's own words are its body; an ordinary bookmark has none.
            rss_html: long("textNote"),
            extracted_url: value
                .get("extractedFileUrl")
                .and_then(Value::as_str)
                .filter(|url| {
                    url.len() <= 2048
                        && url.starts_with("https://")
                        && !url.chars().any(|c| c.is_control() || c == ' ')
                })
                .map(str::to_owned),
            extracted_text: long("extractedText"),
            summary: value.get("summary").and_then(summary_of),
            link: web_address(value, "url"),
            bookmark: true,
            screenshot: web_address(value, "screenshot"),
            description: text_of(value, "description", MAX_TEXT),
            note: text_of(value, "note", MAX_TEXT),
            ..Self::default()
        })
    }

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
            link: web_address(item, "link"),
            image: web_address(item, "imageUrl"),
            ..Self::default()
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
                                ("iconUrl".into(), sub.icon.as_str().into()),
                                ("extractionEnabled".into(), sub.extraction.into()),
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
            (
                "boards".into(),
                Value::Array(self.boards.iter().map(Board::to_json).collect()),
            ),
            (
                "offline".into(),
                Value::Array(self.offline.iter().map(|id| id.as_str().into()).collect()),
            ),
            (
                "boardLists".into(),
                Value::Array(
                    self.board_lists
                        .iter()
                        .map(|(id, items)| {
                            Value::Object(vec![
                                ("id".into(), id.as_str().into()),
                                (
                                    "items".into(),
                                    Value::Array(items.iter().map(Bookmark::to_json).collect()),
                                ),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "offlineFeeds".into(),
                Value::Array(
                    self.offline_feeds
                        .iter()
                        .map(|id| id.as_str().into())
                        .collect(),
                ),
            ),
            (
                "feedLists".into(),
                Value::Array(
                    self.feed_lists
                        .iter()
                        .map(|(id, items)| {
                            Value::Object(vec![
                                ("id".into(), id.as_str().into()),
                                ("items".into(), items_json(items)),
                            ])
                        })
                        .collect(),
                ),
            ),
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
            boards: list("boards")
                .iter()
                .filter_map(Board::from_json)
                .take(MAX_BOARDS)
                .collect(),
            offline: list("offline")
                .iter()
                .filter_map(Value::as_str)
                .filter(|id| valid_id(id))
                .map(str::to_owned)
                .take(MAX_BOARDS)
                .collect(),
            board_lists: list("boardLists")
                .iter()
                .filter_map(|entry| {
                    let id = entry.get("id")?.as_str().filter(|id| valid_id(id))?;
                    let items = entry
                        .get("items")
                        .and_then(Value::as_array)
                        .unwrap_or_default()
                        .iter()
                        .filter_map(Bookmark::from_json)
                        .take(MAX_BOARD_ITEMS)
                        .collect();
                    Some((id.to_owned(), items))
                })
                .take(MAX_BOARDS)
                .collect(),
            offline_feeds: list("offlineFeeds")
                .iter()
                .filter_map(Value::as_str)
                .filter(|id| valid_id(id))
                .map(str::to_owned)
                .take(MAX_SUBSCRIPTIONS)
                .collect(),
            feed_lists: list("feedLists")
                .iter()
                .filter_map(|entry| {
                    let id = entry.get("id")?.as_str().filter(|id| valid_id(id))?;
                    let items = entry
                        .get("items")
                        .and_then(Value::as_array)
                        .unwrap_or_default()
                        .iter()
                        .filter_map(Item::from_json)
                        .take(MAX_FEED_ITEMS)
                        .collect();
                    Some((id.to_owned(), items))
                })
                .take(MAX_SUBSCRIPTIONS)
                .collect(),
        })
    }
}

fn items_json(items: &[Item]) -> Value {
    Value::Array(items.iter().map(Item::to_json).collect())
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

/// The value of one attribute inside a tag, quotes taken off.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].find(name) {
        let at = from + found;
        from = at + name.len();
        let before = lower[..at].chars().next_back();
        if !before.is_some_and(char::is_whitespace) {
            continue;
        }
        let rest = tag[from..].trim_start().strip_prefix('=')?.trim_start();
        let (quote, body) = match rest.chars().next()? {
            q @ ('"' | '\'') => (Some(q), &rest[1..]),
            _ => (None, rest),
        };
        let end = match quote {
            Some(q) => body.find(q)?,
            None => body
                .find(|c: char| c.is_whitespace() || c == '>')
                .unwrap_or(body.len()),
        };
        return Some(&body[..end]);
    }
    None
}

/// An address as an attribute value: entities that were escaped go back, and
/// then only the characters that could end the attribute are escaped.
fn attribute_safe(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace('&', "&amp;")
        .replace('"', "%22")
        .replace(['<', '>'], "")
}

/// The picture an `<img>` tag names, `data-src` first because pages that load
/// lazily keep a placeholder in `src`.
fn tag_source(tag: &str) -> Option<&str> {
    ["data-src", "data-lazy-src", "src"]
        .into_iter()
        .filter_map(|name| attribute(tag, name))
        .map(str::trim)
        .find(|src| !src.is_empty() && !src.starts_with("data:"))
}

fn figure_tag(src: &str, alt: &str) -> String {
    format!(
        "<img src=\"{}\" alt=\"{}\">",
        attribute_safe(src),
        attribute_safe(alt).replace("%22", "'")
    )
}

/// What a publisher's `[Image: caption url]` marker names: the caption, and
/// the address that ends it.
fn image_marker(inside: &str) -> Option<(&str, &str)> {
    let inside = inside.trim();
    let start = inside.rfind("http")?;
    let (caption, url) = inside.split_at(start);
    let url = url.trim();
    (url.starts_with("https://") || url.starts_with("http://"))
        .then(|| (caption.trim(), url.split_whitespace().next().unwrap_or(url)))
}

/// What a `[Product: name | links]` marker is worth on a page of text: the
/// name, which is all a reader can use, and none of the tracking links.
fn product_name(inside: &str) -> &str {
    let name = inside.split(" | ").next().unwrap_or(inside);
    name.split(", http").next().unwrap_or(name).trim()
}

/// Tidies markup before it is read.
///
/// Publishers write their own markers into the text a feed carries, and left
/// alone they read as noise: `[Image: caption url]` becomes the picture, or
/// nothing when pictures are off, and `[Product: name | link, link]` becomes
/// the name without the links. `<img>` tags are kept, in a plain form, when
/// pictures are on and dropped when they are off.
#[must_use]
pub fn prepare(markup: &str, images: bool) -> String {
    let mut out = String::with_capacity(markup.len());
    let mut rest = markup;
    loop {
        let lower = rest.to_ascii_lowercase();
        let image = lower.find("[image:");
        let product = lower.find("[product:");
        let tag = lower
            .as_bytes()
            .windows(4)
            .position(|w| w[0] == b'<' && w[1..4].eq_ignore_ascii_case(b"img"))
            .filter(|at| {
                lower
                    .as_bytes()
                    .get(at + 4)
                    .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/')
            });
        let Some(at) = [image, product, tag].into_iter().flatten().min() else {
            break;
        };
        out.push_str(&rest[..at]);
        let closer = if Some(at) == tag { '>' } else { ']' };
        let Some(end) = rest[at..].find(closer) else {
            rest = "";
            break;
        };
        let whole = &rest[at..=at + end];
        if Some(at) == image {
            if let Some((caption, url)) = image_marker(&whole["[image:".len()..whole.len() - 1]) {
                if images {
                    out.push_str(&figure_tag(url, caption));
                }
            }
        } else if Some(at) == product {
            out.push_str(product_name(&whole["[product:".len()..whole.len() - 1]));
        } else if images {
            if let Some(src) = tag_source(whole) {
                out.push_str(&figure_tag(
                    src,
                    attribute(whole, "alt").unwrap_or_default(),
                ));
            }
        }
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    // A marker taken out of the end of a paragraph leaves its space behind.
    out.replace(" </p>", "</p>").replace("<p> ", "<p>")
}

/// The pictures a piece of markup names, as written and without repeats, so a
/// page that shows one picture twice fetches it once.
#[must_use]
pub fn figure_sources(markup: &str) -> Vec<String> {
    const MOST: usize = 24;
    let lower = markup.to_ascii_lowercase();
    let mut found: Vec<String> = Vec::new();
    let mut from = 0;
    while let Some(at) = lower[from..].find("<img") {
        let start = from + at;
        let Some(end) = markup[start..].find('>') else {
            break;
        };
        from = start + end + 1;
        if let Some(src) = tag_source(&markup[start..from]) {
            let src = src.replace("&amp;", "&");
            if !found.contains(&src) {
                found.push(src);
            }
            if found.len() == MOST {
                break;
            }
        }
    }
    found
}

/// Where to fetch a picture a page named: an absolute address, one that
/// leaves out the scheme, or one on the page's own host. Always `https`, and
/// nothing that is not an ordinary address.
#[must_use]
pub fn picture_address(page: &str, src: &str) -> Option<String> {
    if src.len() > 1024 || src.chars().any(|c| c.is_control() || c == ' ') {
        return None;
    }
    let authority = |url: &str| {
        url.strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .and_then(|rest| rest.split(['/', '?', '#']).next())
            .filter(|host| !host.is_empty() && !host.contains('@'))
            .map(str::to_owned)
    };
    if let Some(rest) = src.strip_prefix("https://") {
        return authority(src).map(|_| format!("https://{rest}"));
    }
    if let Some(rest) = src.strip_prefix("http://") {
        return authority(src).map(|_| format!("https://{rest}"));
    }
    if let Some(rest) = src.strip_prefix("//") {
        return authority(&format!("https://{rest}")).map(|_| format!("https://{rest}"));
    }
    if src.starts_with('/') && !src.contains("..") {
        return authority(page).map(|host| format!("https://{host}{src}"));
    }
    None
}

/// The title, as the first thing a reader sees.
/// The spacing every article is read with. The reader runs paragraphs
/// together unless told otherwise, which made an interview's questions and
/// answers look like one block; this gives each paragraph air below it and
/// each heading room above, in the reading face's own em.
const SPACING: &str = "<style>p{margin-bottom:0.9em}h2{margin-top:1.3em;margin-bottom:0.5em}\
    h3{margin-top:1em;margin-bottom:0.4em}li{margin-bottom:0.5em}</style>";

/// A summary point's title as a bold lead-in that ends in a full stop, so it
/// reads as a sentence with what follows it.
fn point_title(title: &str) -> String {
    let title = title.trim();
    match title.chars().last() {
        None => String::new(),
        Some('.' | '!' | '?' | ':') => title.to_owned(),
        Some(_) => format!("{title}."),
    }
}

fn heading(title: &str) -> String {
    if title.trim().is_empty() {
        String::new()
    } else {
        format!("<h1>{}</h1>", escape(title.trim()))
    }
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
    pub fn markup(&self, file: Option<&str>, images: bool) -> String {
        let mut out = byline(&[&self.feed, &self.author, &day(&self.published)]);
        if self.bookmark {
            // The saved page as it looked, then where it lives, then what the
            // owner and the AI said about it.
            if images && !self.screenshot.is_empty() {
                out.push_str(&figure_tag(&self.screenshot, "Screenshot"));
            }
            if !self.link.is_empty() {
                let _ = write!(out, "<p>{}</p>", escape(&self.link));
            }
            for (heading, text) in [("Description", &self.description), ("Notes", &self.note)] {
                if !text.is_empty() {
                    let _ = write!(out, "<h2>{heading}</h2><p>{}</p>", escape(text));
                }
            }
        }
        if let Some(summary) = &self.summary {
            out.push_str("<h2>Summary</h2>");
            if !summary.tldr.is_empty() {
                let _ = write!(out, "<p>{}</p>", escape(&summary.tldr));
            }
            // Each point is a paragraph of its own, the title in bold.
            for (title, line) in &summary.points {
                let title = point_title(title);
                let lead = if title.is_empty() {
                    String::new()
                } else {
                    format!("<strong>{}</strong> ", escape(&title))
                };
                let _ = write!(out, "<p>{lead}{}</p>", escape(line));
            }
            if !self.bookmark {
                out.push_str("<h2>Article</h2>");
            }
        }
        let body = match file.map(str::trim).filter(|file| !file.is_empty()) {
            Some(file) => prepare(file, images),
            None if !self.extracted_text.trim().is_empty() => {
                prepare(&paragraphs(&self.extracted_text), images)
            }
            None if !self.rss_html.trim().is_empty() => prepare(&self.rss_html, images),
            None => prepare(&paragraphs(&self.rss_text), images),
        };
        // The lead picture, when the body has not already brought its own.
        if images && !self.bookmark && !self.image.is_empty() && !body.contains("<img") {
            out.push_str(&figure_tag(&self.image, ""));
        }
        if self.bookmark && !body.is_empty() && file_or_text(self, file) {
            out.push_str("<h2>Saved page</h2>");
        }
        out.push_str(&body);
        // The title leads, unless the saved page already opens on its own.
        if body.trim_start().starts_with("<h1") {
            SPACING.to_owned() + &out
        } else {
            SPACING.to_owned() + &heading(&self.title) + &out
        }
    }
}

/// Whether the body of a bookmark is the saved page rather than its note.
fn file_or_text(detail: &Detail, file: Option<&str>) -> bool {
    file.is_some_and(|file| !file.trim().is_empty()) || !detail.extracted_text.trim().is_empty()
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
        SPACING.to_owned() + &heading(&self.title) + &out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reader_opens_on_the_title() {
        let detail = Detail {
            title: "A <big> headline".into(),
            feed: "Daily Planet".into(),
            ..Detail::default()
        };
        assert!(detail
            .markup(None, true)
            .strip_prefix(SPACING)
            .expect("spacing first")
            .starts_with("<h1>A &lt;big&gt; headline</h1><p><em>Daily Planet"));
        let bookmark = Bookmark {
            title: "A saved page".into(),
            ..Bookmark::default()
        };
        assert!(bookmark
            .markup()
            .strip_prefix(SPACING)
            .expect("spacing first")
            .starts_with("<h1>A saved page</h1>"));
    }

    #[test]
    fn paragraphs_are_spaced_and_summary_points_lead_in_bold_with_a_full_stop() {
        let detail = Detail {
            title: "An interview".into(),
            summary: Some(Summary {
                tldr: "The gist.".into(),
                points: vec![
                    ("Usage Spike".into(), "Up at big events.".into()),
                    ("Why?".into(), "Congestion.".into()),
                ],
            }),
            rss_html: "<p><strong>A question?</strong></p><p>An answer.</p>".into(),
            ..Detail::default()
        };
        let markup = detail.markup(None, true);
        assert!(markup.contains("<p><strong>Usage Spike.</strong> Up at big events.</p>"));
        assert!(markup.contains("<p><strong>Why?</strong> Congestion.</p>"));
        let document = kobo_doc::html::parse(&markup);
        // Every paragraph, the question and the answer included, has room
        // below it, and a heading has room above.
        let spaced: Vec<_> = document
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| matches!(block, kobo_doc::Block::Paragraph(_)))
            .map(|(at, _)| {
                document
                    .rich
                    .get(&at)
                    .map(|rich| rich.style.margin_after_em)
            })
            .collect();
        assert!(spaced.len() >= 5, "{spaced:?}");
        assert!(spaced.iter().all(|gap| *gap == Some(90)), "{spaced:?}");
        let heading = document
            .blocks
            .iter()
            .position(|block| matches!(block, kobo_doc::Block::Heading { level: 2, .. }))
            .expect("the summary heading");
        assert_eq!(
            document
                .rich
                .get(&heading)
                .map(|rich| rich.style.margin_before_em),
            Some(130)
        );
        // The bold lead-in survives as its own span.
        let point = document
            .blocks
            .iter()
            .position(|block| block.text() == Some("Usage Spike. Up at big events."))
            .expect("a point");
        let spans = &document.rich[&point].spans;
        assert!(spans[0].style.strong && !spans[1].style.strong, "{spans:?}");
    }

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
    fn pictures_off_removes_markers_and_tags() {
        assert_eq!(
            prepare(
                "<p>One [Image: a cat https://x.example/c.jpg] two</p><img src=\"a\"><IMG alt=x>end",
                false
            ),
            "<p>One  two</p>end"
        );
        assert_eq!(prepare("broken [Image: never closed", false), "broken ");
        assert_eq!(prepare("plain", false), "plain");
    }

    #[test]
    fn pictures_on_turns_markers_into_pictures() {
        assert_eq!(
            prepare(
                "<p>[Image: A \"cat\" https://x.example/c.jpg?a=1&b=2]</p>",
                true
            ),
            "<p><img src=\"https://x.example/c.jpg?a=1&amp;b=2\" alt=\"A 'cat'\"></p>"
        );
        // Lazy pages keep a placeholder in src and the picture in data-src.
        assert_eq!(
            prepare("<img src=\"data:image/gif;base64,AAAA\" data-src='https://x.example/l.jpg' alt=\"Lazy\">", true),
            "<img src=\"https://x.example/l.jpg\" alt=\"Lazy\">"
        );
        // A tag with nothing to fetch is not a picture.
        assert_eq!(prepare("a<img alt=\"x\">b", true), "ab");
        // Already-escaped text keeps one level of escaping.
        assert_eq!(
            prepare("[Image: c https://x.example/p?a=1&amp;b=2]", true),
            "<img src=\"https://x.example/p?a=1&amp;b=2\" alt=\"c\">"
        );
    }

    #[test]
    fn a_product_marker_is_its_name() {
        assert_eq!(
            prepare(
                "[Product: Alienware AW3426DW | https://a.example/?u=1, https://b.example/x] and [Product: HBO Max | https://hbomax.com/]",
                true
            ),
            "Alienware AW3426DW and HBO Max"
        );
        assert_eq!(prepare("[Product: Bare name]", false), "Bare name");
        assert_eq!(
            prepare(
                "[Product: Eufy Omni C28, https://amazon.example/dp/B0]",
                false
            ),
            "Eufy Omni C28"
        );
    }

    #[test]
    fn figures_are_listed_once_and_addressed_over_https() {
        let markup = "<img src=\"https://a.example/1.jpg\"><img src=\"https://a.example/1.jpg\"><p><img src=\"//b.example/2.png?x=1&amp;y=2\"></p>";
        assert_eq!(
            figure_sources(markup),
            vec!["https://a.example/1.jpg", "//b.example/2.png?x=1&y=2"]
        );
        let page = "https://news.example/story/1";
        assert_eq!(
            picture_address(page, "http://a.example/1.jpg").as_deref(),
            Some("https://a.example/1.jpg")
        );
        assert_eq!(
            picture_address(page, "//b.example/2.png").as_deref(),
            Some("https://b.example/2.png")
        );
        assert_eq!(
            picture_address(page, "/img/3.png").as_deref(),
            Some("https://news.example/img/3.png")
        );
        assert_eq!(picture_address(page, "data:image/png;base64,AA"), None);
        assert_eq!(picture_address(page, "javascript:alert(1)"), None);
        assert_eq!(picture_address(page, "https://user@evil.example/x"), None);
        assert_eq!(picture_address(page, "/a/../b.png"), None);
    }

    #[test]
    fn the_cache_survives_a_round_trip_and_junk_is_nothing() {
        let cache = Cache {
            subs: vec![Subscription {
                id: "AbCdEfGh12".into(),
                title: "A \"feed\"".into(),
                unread: 3,
                icon: "https://example.com/icon.png".into(),
                extraction: true,
            }],
            total_unread: 3,
            unread: vec![Item {
                id: "ItemItem01".into(),
                feed_id: "AbCdEfGh12".into(),
                feed: "A \"feed\"".into(),
                title: "Title".into(),
                published: "2026-11-29T08:13:20.000Z".into(),
                excerpt: "Words".into(),
                image: "https://img.example/lead.jpg".into(),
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
                icon: String::new(),
                extraction: false,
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
        let with_file = detail.markup(Some("<p>from the file</p>"), true);
        let summary_at = with_file.find("Short &amp; sweet").unwrap();
        assert!(summary_at < with_file.find("from the file").unwrap());
        assert!(!with_file.contains("from text"));
        let without_file = detail.markup(None, true);
        assert!(without_file.contains("<p>from text</p><p>second</p>"));
        let feed_only = Detail {
            extracted_text: String::new(),
            summary: None,
            ..detail
        };
        assert!(feed_only.markup(None, true).contains("from the feed"));
        assert!(!feed_only.markup(None, true).contains("Summary"));
    }

    #[test]
    fn the_lead_picture_is_added_only_when_the_body_has_none() {
        let detail = Detail {
            image: "https://img.example/lead.jpg".into(),
            extracted_text: "words".into(),
            ..Detail::default()
        };
        assert!(detail
            .markup(None, true)
            .contains("<img src=\"https://img.example/lead.jpg\""));
        assert!(!detail.markup(None, false).contains("<img"));
        let with_own = detail.markup(
            Some("<p>a</p><img src=\"https://img.example/own.jpg\">"),
            true,
        );
        assert!(with_own.contains("own.jpg") && !with_own.contains("lead.jpg"));
    }
}
