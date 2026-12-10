//! The Readeck boundary: an owner-hosted server and an API token.
//!
//! Readeck keeps three states the queue cares about, and they are the ones
//! the reviewed Readeck app already writes: archived, and marked or not.

use crate::entry::{self, Entry, Tab};
use kobo_json::Value;

/// The most bookmarks one reply may hold.
pub const LIMIT: usize = 50;

/// The reading list for one tab. Each is one exact address: the runtime
/// authorizes these three and no other.
pub fn list_url(server: &str, tab: Tab) -> String {
    let filter = match tab {
        Tab::Starred => "is_archived=false&is_marked=true",
        Tab::Archive => "is_archived=true",
        _ => "is_archived=false&read_status=unread&read_status=reading",
    };
    format!(
        "{}/api/bookmarks?limit={LIMIT}&offset=0&{filter}&type=article&type=photo&sort=-created",
        server.trim_end_matches('/'),
    )
}

/// Where one bookmark's readable copy is.
pub fn article_url(server: &str, id: &str) -> String {
    format!(
        "{}/api/bookmarks/{id}/article",
        server.trim_end_matches('/')
    )
}

/// Where one bookmark's own document is, which is what the outbox patches.
pub fn bookmark_url(server: &str, id: &str) -> String {
    format!("{}/api/bookmarks/{id}", server.trim_end_matches('/'))
}

pub fn mark_body(marked: bool) -> String {
    format!("{{\"is_marked\":{marked}}}")
}

pub fn archive_body() -> String {
    "{\"is_archived\":true}".to_owned()
}

pub fn parse_bookmarks(bytes: &[u8], tab: Tab) -> Option<Vec<Entry>> {
    let value = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let list = value.as_array().filter(|list| list.len() <= LIMIT)?;
    // One unusable bookmark must not cost the owner the rest of the queue.
    let mut seen = std::collections::BTreeSet::new();
    let kept: Vec<Entry> = list
        .iter()
        .filter_map(|bookmark| parse_bookmark(bookmark, tab))
        .filter(|entry| seen.insert(entry.id.clone()))
        .collect();
    // A reply whose items are all unreadable is a shape this app no longer
    // understands, not an empty queue; keeping the cache is the safer read.
    if kept.is_empty() && !list.is_empty() {
        return None;
    }
    Some(kept)
}

fn parse_bookmark(value: &Value, tab: Tab) -> Option<Entry> {
    let id = value.get("id")?.as_str()?;
    if !(18..=22).contains(&id.len()) || !id.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return None;
    }
    let title = entry::clean(value.get("title")?.as_str()?);
    // A bookmark without a readable copy has nothing to read on the panel.
    if title.is_empty()
        || !value
            .get("has_article")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        return None;
    }
    let site = value
        .get("site_name")
        .and_then(Value::as_str)
        .filter(|site| !site.is_empty())
        .or_else(|| value.get("site").and_then(Value::as_str))
        .map_or_else(|| "Readeck".to_owned(), entry::clean);
    Some(Entry {
        id: id.to_owned(),
        title,
        site,
        reading_time: entry::minutes(value, "reading_time"),
        content: String::new(),
        position: 0,
        starred: entry::boolean(value, "is_marked"),
        archived: entry::boolean(value, "is_archived"),
        list: tab,
    })
}

/// The readable copy's text, from the HTML Readeck extracted for it.
pub fn parse_article(bytes: &[u8]) -> Option<String> {
    let html = std::str::from_utf8(bytes).ok()?;
    let text = kobo_html::to_text_within(html, 256 * 1024);
    (!text.trim().is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPLY: &[u8] = br#"[
        {"id":"0123456789ABCDEFGH","title":"A kept article","site_name":"example.org","reading_time":6,"has_article":true,"is_marked":true,"is_archived":false},
        {"id":"0123456789ABCDEFGJ","title":"No copy","has_article":false},
        {"id":"short","title":"Bad id","has_article":true}
    ]"#;

    #[test]
    fn the_queue_keeps_bookmarks_with_a_readable_copy() {
        let entries = parse_bookmarks(REPLY, Tab::Unread).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, "0123456789ABCDEFGH");
        assert_eq!(entries[0].title, "A kept article");
        assert_eq!(entries[0].site, "example.org");
        assert_eq!(entries[0].reading_time, 6);
        assert!(entries[0].starred);
        assert!(!entries[0].archived);
        assert_eq!(entries[0].list, Tab::Unread);
    }

    #[test]
    fn a_reply_that_is_not_a_list_is_refused_rather_than_read_as_empty() {
        assert_eq!(parse_bookmarks(b"[]", Tab::Unread), Some(vec![]));
        for invalid in [
            b"{}".as_slice(),
            b"nope",
            br#"[{"id":"0123456789ABCDEFGH"}]"#,
        ] {
            assert!(parse_bookmarks(invalid, Tab::Unread).is_none());
        }
    }

    #[test]
    fn each_tab_is_one_exact_reviewed_address() {
        assert_eq!(
            list_url("https://read.example/", Tab::Unread),
            "https://read.example/api/bookmarks?limit=50&offset=0&is_archived=false&read_status=unread&read_status=reading&type=article&type=photo&sort=-created"
        );
        assert_eq!(
            list_url("https://read.example/", Tab::Starred),
            "https://read.example/api/bookmarks?limit=50&offset=0&is_archived=false&is_marked=true&type=article&type=photo&sort=-created"
        );
        assert_eq!(
            list_url("https://read.example/", Tab::Archive),
            "https://read.example/api/bookmarks?limit=50&offset=0&is_archived=true&type=article&type=photo&sort=-created"
        );
        assert_eq!(
            article_url("https://read.example/", "0123456789ABCDEFGH"),
            "https://read.example/api/bookmarks/0123456789ABCDEFGH/article"
        );
        assert_eq!(
            bookmark_url("https://read.example/", "0123456789ABCDEFGH"),
            "https://read.example/api/bookmarks/0123456789ABCDEFGH"
        );
    }

    #[test]
    fn the_outbox_says_exactly_what_the_reviewed_routes_allow() {
        assert_eq!(mark_body(true), r#"{"is_marked":true}"#);
        assert_eq!(mark_body(false), r#"{"is_marked":false}"#);
        assert_eq!(archive_body(), r#"{"is_archived":true}"#);
    }

    #[test]
    fn the_readable_copy_is_extracted_from_its_html() {
        let text = parse_article(b"<article><p>Kept text</p></article>").unwrap();
        assert!(text.contains("Kept text"));
        assert!(parse_article(b"   ").is_none());
    }
}
