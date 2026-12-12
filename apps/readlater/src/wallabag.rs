//! The Wallabag boundary. The application names a credential; the runtime owns it.

use crate::entry::{self, Entry, Tab};
use kobo_json::Value;
#[cfg(test)]
use kobo_sdk::{Credential, Task};

/// The reading list for one tab: unread, starred, or archived articles.
pub fn queue_url(server: &str, depth: u16, tab: Tab) -> String {
    let (starred, archived) = match tab {
        Tab::Starred => (true, false),
        Tab::Archive => (false, true),
        _ => (false, false),
    };
    format!(
        "{}/api/entries.json?detail=metadata&perPage={depth}&page=1&archive={}&starred={}",
        server.trim_end_matches('/'),
        u8::from(archived),
        u8::from(starred),
    )
}

/// The outbox writes Wallabag understands on an entry document.
pub fn archive_body(archived: bool) -> String {
    format!("{{\"archive\":{}}}", u8::from(archived))
}

pub fn star_body(starred: bool) -> String {
    format!("{{\"starred\":{}}}", u8::from(starred))
}

pub fn entry_url(server: &str, id: &str) -> String {
    format!("{}/api/entries/{id}.json", server.trim_end_matches('/'))
}

#[cfg(test)]
pub fn archive(server: &str, credential: &str, id: &str) -> Task {
    Task::Update {
        method: kobo_sdk::UpdateMethod::Patch,
        url: entry_url(server, id),
        body: archive_body(true),
        content_type: "application/json".to_owned(),
        credential: Some(Credential::bearer(credential)),
        headers: Vec::new(),
        max_bytes: 16 * 1024,
    }
}

pub fn parse_entries(bytes: &[u8], tab: Tab) -> Option<Vec<Entry>> {
    let value = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let entries = value
        .get("_embedded")
        .and_then(|v| v.get("items"))
        .or_else(|| value.get("items"))
        .and_then(Value::as_array)?;
    let mut seen = std::collections::BTreeSet::new();
    entries
        .iter()
        .map(|value| {
            let entry = parse_entry(value, tab)?;
            seen.insert(entry.id.clone()).then_some(entry)
        })
        .collect()
}

pub fn parse_entry_document(bytes: &[u8]) -> Option<Entry> {
    let value = kobo_json::parse(&String::from_utf8_lossy(bytes)).ok()?;
    parse_entry(&value, Tab::Unread)
}

pub fn parse_entry(value: &Value, tab: Tab) -> Option<Entry> {
    let id = u64::try_from(value.get("id")?.as_i64()?).ok()?.to_string();
    Some(Entry {
        id,
        title: entry::text(value, "title", "Untitled"),
        site: entry::text(value, "domain_name", "Wallabag"),
        reading_time: entry::minutes(value, "reading_time"),
        position: 0,
        starred: entry::flag(value, "is_starred"),
        archived: entry::flag(value, "is_archived"),
        content: kobo_html::to_text_within(
            value
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            // Whole articles, not excerpts: the reader is the offline copy.
            256 * 1024,
        ),
        list: tab,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_is_bounded_and_credential_never_enters_a_body() {
        assert_eq!(
            queue_url("https://bag.example/", 50, Tab::Unread),
            "https://bag.example/api/entries.json?detail=metadata&perPage=50&page=1&archive=0&starred=0"
        );
        assert!(queue_url("https://bag.example/", 20, Tab::Starred).contains("starred=1"));
        assert!(queue_url("https://bag.example/", 100, Tab::Archive).contains("archive=1"));
        let Task::Update {
            method,
            body,
            credential,
            ..
        } = archive("https://bag.example", "wallabag", "9")
        else {
            panic!()
        };
        assert_eq!(method, kobo_sdk::UpdateMethod::Patch);
        assert_eq!(body, "{\"archive\":1}");
        assert_eq!(credential, Some(Credential::bearer("wallabag")));
    }

    #[test]
    fn invalid_lists_are_distinct_from_a_valid_empty_queue() {
        assert_eq!(parse_entries(br#"{"items":[]}"#, Tab::Unread), Some(vec![]));
        for invalid in [
            b"not JSON".as_slice(),
            b"{}",
            br#"{"items":[{}]}"#,
            br#"{"items":[{"id":1},{"id":1}]}"#,
            &[255],
        ] {
            assert!(parse_entries(invalid, Tab::Unread).is_none());
        }
    }

    #[test]
    fn parses_wallabag_embedded_items() {
        let entries = parse_entries(br#"{"_embedded":{"items":[{"id":7,"title":"A piece","domain_name":"example.org","reading_time":4}]}}"#, Tab::Unread).unwrap();
        assert_eq!(entries[0].id, "7");
        assert_eq!(entries[0].title, "A piece");
        assert_eq!(entries[0].reading_time, 4);
        assert_eq!(entries[0].list, Tab::Unread);
    }

    #[test]
    fn metadata_queue_omits_article_bodies() {
        let entries = parse_entries(
            include_bytes!("../tests/fixtures/entries-metadata.json"),
            Tab::Unread,
        )
        .unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].title, "Why the Borrow Checker Exists");
        assert_eq!(entries[0].site, "example.com");
        assert_eq!(entries[1].title, "Paper Notes on Local-First Software");
        assert!(entries.iter().all(|entry| entry.content.is_empty()));
        assert_eq!(
            entry_url("https://bag.example/", "7"),
            "https://bag.example/api/entries/7.json"
        );
    }

    #[test]
    fn flags_and_outbox_bodies_match_the_api() {
        let entry = parse_entry(
            &kobo_json::parse(r#"{"id":9,"title":"t","is_starred":1,"is_archived":0}"#).unwrap(),
            Tab::Starred,
        )
        .unwrap();
        assert!(entry.starred);
        assert!(!entry.archived);
        assert_eq!(entry.list, Tab::Starred);
        assert_eq!(archive_body(true), r#"{"archive":1}"#);
        assert_eq!(star_body(false), r#"{"starred":0}"#);
    }

    #[test]
    fn entry_document_carries_extracted_html() {
        let entry = parse_entry_document(include_bytes!("../tests/fixtures/entry-7.json"))
            .expect("one Wallabag entry");
        assert_eq!(entry.id, "7");
        assert_eq!(entry.title, "Why the Borrow Checker Exists");
        assert!(entry.content.contains("ownership is not optional"));
    }
}
