//! The Linkwarden boundary: an owner-hosted server and an API token.
//!
//! Read-only. A Linkwarden library is a record of what was saved, and the
//! queue shows it; starring and archiving are Wallabag's, Readeck's and
//! Readwise's own flags, and Linkwarden is left as its owner keeps it.

use crate::entry::{self, Entry, Tab};
use kobo_json::Value;

/// Newest links first, the reviewed search the Linkwarden app also reads.
pub const LIST_PATH: &str = "/api/v1/search?sort=0";
/// The most links one reply may hold.
const MAX_BATCH: usize = 100;

pub fn list_url(server: &str) -> String {
    format!("{}{LIST_PATH}", server.trim_end_matches('/'))
}

/// Where a link's readable copy is.
pub fn article_url(server: &str, id: &str) -> String {
    format!(
        "{}/api/v1/archives/{id}?format=3",
        server.trim_end_matches('/')
    )
}

/// The links in a search reply.
pub fn parse_links(bytes: &[u8], tab: Tab) -> Option<Vec<Entry>> {
    let value = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let data = value.get("data")?;
    // Linkwarden answers an empty search with a bare list.
    if data.as_array().is_some_and(<[Value]>::is_empty) {
        return Some(Vec::new());
    }
    let list = data
        .get("links")?
        .as_array()
        .filter(|list| list.len() <= MAX_BATCH)?;
    Some(
        list.iter()
            .filter_map(|link| parse_link(link, tab))
            .collect(),
    )
}

fn parse_link(value: &Value, tab: Tab) -> Option<Entry> {
    let id = value.get("id")?.as_i64()?.to_string();
    if id.len() > 10 || id.starts_with('-') || id == "0" {
        return None;
    }
    // Only links Linkwarden has made a readable copy of can be read here.
    let readable = value.get("readable").and_then(Value::as_str).unwrap_or("");
    if readable.is_empty() || readable == "unavailable" {
        return None;
    }
    let url = value.get("url").and_then(Value::as_str).unwrap_or("");
    let host = entry::host_of(url);
    let title = entry::clean(value.get("name").and_then(Value::as_str).unwrap_or(""));
    let title = if title.is_empty() {
        host.clone()
    } else {
        title
    };
    if title.is_empty() {
        return None;
    }
    Some(Entry {
        id,
        title,
        site: host,
        reading_time: 0,
        content: String::new(),
        position: 0,
        // A link pinned by anyone it is shared with is this library's starred.
        starred: value
            .get("pinnedBy")
            .and_then(Value::as_array)
            .is_some_and(|pinned| !pinned.is_empty()),
        archived: false,
        list: tab,
    })
}

/// The readable copy's text, from the HTML Linkwarden keeps for it.
pub fn parse_article(bytes: &[u8]) -> Option<String> {
    let value = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let html = value.get("content")?.as_str()?;
    (!html.trim().is_empty()).then(|| kobo_html::to_text_within(html, 256 * 1024))
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPLY: &[u8] = br#"{"data":{"links":[
        {"id":41,"name":"Local-first software","url":"https://www.inkandswitch.com/local-first","readable":"available","pinnedBy":[{"id":1}]},
        {"id":42,"name":"A saved page","url":"https://example.org/page","readable":"unavailable"},
        {"id":43,"name":"","url":"https://example.org/untitled","readable":"available"}
    ]}}"#;

    #[test]
    fn the_queue_keeps_links_with_a_readable_copy_only() {
        let links = parse_links(REPLY, Tab::Unread).unwrap();
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].id, "41");
        assert_eq!(links[0].title, "Local-first software");
        assert_eq!(links[0].site, "inkandswitch.com");
        assert!(links[0].starred);
        assert_eq!(links[1].title, "example.org");
        assert!(!links[1].starred);
        assert_eq!(links[1].list, Tab::Unread);
    }

    #[test]
    fn an_empty_search_is_a_valid_empty_queue() {
        assert_eq!(parse_links(br#"{"data":[]}"#, Tab::Unread), Some(vec![]));
        assert_eq!(
            parse_links(br#"{"data":{"links":[]}}"#, Tab::Unread),
            Some(vec![])
        );
        for invalid in [b"nope".as_slice(), b"{}", br#"{"data":{}}"#] {
            assert!(parse_links(invalid, Tab::Unread).is_none());
        }
    }

    #[test]
    fn the_readable_copy_is_extracted_from_its_html() {
        let text = parse_article(br#"{"content":"<p>Kept text</p><p>Second</p>"}"#).unwrap();
        assert!(text.contains("Kept text"));
        assert!(text.contains("Second"));
        assert!(parse_article(br#"{"content":"  "}"#).is_none());
        assert!(parse_article(b"not JSON").is_none());
    }

    #[test]
    fn addresses_are_the_reviewed_search_and_one_readable_copy() {
        assert_eq!(
            list_url("https://links.example/"),
            "https://links.example/api/v1/search?sort=0"
        );
        assert_eq!(
            article_url("https://links.example/", "41"),
            "https://links.example/api/v1/archives/41?format=3"
        );
    }
}
