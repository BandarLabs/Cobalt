//! The Readwise Reader boundary.
//!
//! Readwise is one public origin rather than an owner-hosted server, and its
//! token is made on its own site. Reader keeps an inbox and a Later place
//! apart, which is why the queue offers a Later tab for this service alone,
//! and it is the one service here that also reports the highlights an owner
//! made in their books and articles.

use crate::entry::{self, Entry, Highlight, Tab};
use kobo_json::Value;

/// The one origin a Readwise token may be sent to.
pub const HOST: &str = "https://readwise.io";
/// The most documents one reply may hold; the service caps this at 100.
pub const LIMIT: usize = 50;
/// The most highlights one reply may hold.
pub const HIGHLIGHT_LIMIT: usize = 30;

/// The documents in one place.
///
/// The text is left out on purpose: fifty documents with the HTML Reader
/// extracted for each do not fit in the one reply the runtime will carry, and
/// the owner reads one article at a time. [`document_url`] brings the text of
/// the one that is opened.
pub fn list_url(tab: Tab) -> String {
    let location = match tab {
        Tab::Later => "later",
        Tab::Starred => "shortlist",
        Tab::Archive => "archive",
        Tab::Unread => "new",
    };
    format!("{HOST}/api/v3/list/?location={location}&limit={LIMIT}")
}

/// One document, with the text Reader extracted for it.
pub fn document_url(id: &str) -> String {
    format!("{HOST}/api/v3/list/?id={id}&withHtmlContent=true")
}

/// Where one document is moved to another place.
pub fn update_url(id: &str) -> String {
    format!("{HOST}/api/v3/update/{id}/")
}

/// Reader moves a document between places by patching its location.
pub fn location_body(location: &str) -> String {
    format!("{{\"location\":\"{location}\"}}")
}

/// The newest highlights, from every source the owner reads in.
pub fn highlights_url() -> String {
    format!("{HOST}/api/v2/highlights/?page_size={HIGHLIGHT_LIMIT}")
}

fn document_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

pub fn parse_documents(bytes: &[u8], tab: Tab) -> Option<Vec<Entry>> {
    let value = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let results = value
        .get("results")?
        .as_array()
        .filter(|list| list.len() <= LIMIT)?;
    // One unusable document must not cost the owner the rest of the queue.
    let mut seen = std::collections::BTreeSet::new();
    let kept: Vec<Entry> = results
        .iter()
        .filter_map(|document| parse_document(document, tab))
        .filter(|entry| seen.insert(entry.id.clone()))
        .collect();
    // A reply whose items are all unreadable is a shape this app no longer
    // understands, not an empty queue; keeping the cache is the safer read.
    if kept.is_empty() && !results.is_empty() {
        return None;
    }
    Some(kept)
}

fn parse_document(value: &Value, tab: Tab) -> Option<Entry> {
    let id = value.get("id")?.as_str()?;
    if !document_id(id) {
        return None;
    }
    let title = entry::clean(value.get("title").and_then(Value::as_str).unwrap_or(""));
    if title.is_empty() {
        return None;
    }
    let site = value
        .get("site_name")
        .and_then(Value::as_str)
        .map(entry::clean)
        .filter(|site| !site.is_empty())
        .or_else(|| {
            value
                .get("author")
                .and_then(Value::as_str)
                .map(entry::clean)
                .filter(|author| !author.is_empty())
        })
        .unwrap_or_else(|| "Readwise".to_owned());
    // The list carries the extracted text, so an article opens without a
    // second request and reads offline afterwards.
    let content = value
        .get("html_content")
        .and_then(Value::as_str)
        .map(|html| kobo_html::to_text_within(html, 256 * 1024))
        .unwrap_or_default();
    Some(Entry {
        id: id.to_owned(),
        title,
        site,
        reading_time: reading_minutes(value),
        content,
        position: 0,
        starred: tab == Tab::Starred,
        archived: tab == Tab::Archive,
        list: tab,
    })
}

/// The text of one document, from the reply to [`document_url`].
pub fn parse_article(bytes: &[u8]) -> Option<String> {
    let value = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let document = value.get("results")?.as_array()?.first()?;
    let html = document.get("html_content").and_then(Value::as_str)?;
    let text = kobo_html::to_text_within(html, 256 * 1024);
    (!text.trim().is_empty()).then_some(text)
}

/// Reader reports reading time as a sentence ("4 mins"), so the leading
/// number is the minutes and anything else reads as unknown.
fn reading_minutes(value: &Value) -> u64 {
    match value.get("reading_time") {
        Some(Value::Number(_)) => entry::minutes(value, "reading_time"),
        Some(Value::String(text)) => text
            .split_whitespace()
            .next()
            .and_then(|first| first.parse::<u64>().ok())
            .unwrap_or(0),
        _ => 0,
    }
}

pub fn parse_highlights(bytes: &[u8]) -> Option<Vec<Highlight>> {
    let value = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let results = value
        .get("results")?
        .as_array()
        .filter(|list| list.len() <= HIGHLIGHT_LIMIT)?;
    Some(
        results
            .iter()
            .filter_map(|highlight| {
                let text = entry::clean(highlight.get("text")?.as_str()?);
                if text.is_empty() {
                    return None;
                }
                let source = highlight
                    .get("title")
                    .and_then(Value::as_str)
                    .map(entry::clean)
                    .filter(|title| !title.is_empty())
                    .or_else(|| {
                        highlight
                            .get("url")
                            .and_then(Value::as_str)
                            .map(entry::host_of)
                            .filter(|host| !host.is_empty())
                    })
                    .unwrap_or_else(|| "Readwise".to_owned());
                Some(Highlight {
                    text,
                    note: highlight
                        .get("note")
                        .and_then(Value::as_str)
                        .map(entry::clean)
                        .unwrap_or_default(),
                    source,
                    when: day_of(
                        highlight
                            .get("highlighted_at")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                    ),
                })
            })
            .collect(),
    )
}

/// The day a highlight was made, from the timestamp it was reported with.
fn day_of(timestamp: &str) -> String {
    let day = timestamp.split('T').next().unwrap_or_default();
    if day.len() == 10
        && day
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'-')
    {
        day.to_owned()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPLY: &[u8] = br#"{"count":2,"nextPageCursor":null,"results":[
        {"id":"01a1b2c3-d4e5-6f70-8192-a3b4c5d6e7f8","title":"A saved essay","author":"A Writer","site_name":"example.org","category":"article","location":"later","reading_time":"4 mins","html_content":"<p>Kept text</p>"},
        {"id":"01a1b2c3-d4e5-6f70-8192-a3b4c5d6e7f9","title":"","location":"later"}
    ]}"#;

    #[test]
    fn the_queue_keeps_documents_that_have_a_title() {
        let entries = parse_documents(REPLY, Tab::Later).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, "01a1b2c3-d4e5-6f70-8192-a3b4c5d6e7f8");
        assert_eq!(entries[0].title, "A saved essay");
        assert_eq!(entries[0].site, "example.org");
        assert_eq!(entries[0].reading_time, 4);
        assert!(entries[0].content.contains("Kept text"));
        assert_eq!(entries[0].list, Tab::Later);
        assert!(!entries[0].starred);
    }

    #[test]
    fn each_tab_is_one_place_and_carries_its_own_flags() {
        assert_eq!(
            list_url(Tab::Unread),
            "https://readwise.io/api/v3/list/?location=new&limit=50"
        );
        assert_eq!(
            list_url(Tab::Later),
            "https://readwise.io/api/v3/list/?location=later&limit=50"
        );
        assert_eq!(
            list_url(Tab::Starred),
            "https://readwise.io/api/v3/list/?location=shortlist&limit=50"
        );
        assert_eq!(
            list_url(Tab::Archive),
            "https://readwise.io/api/v3/list/?location=archive&limit=50"
        );
        // The list carries no text, so nothing here can outgrow one reply.
        assert!(!list_url(Tab::Later).contains("withHtmlContent"));
        let shortlisted = parse_documents(REPLY, Tab::Starred).unwrap();
        assert!(shortlisted[0].starred);
        assert!(!shortlisted[0].archived);
    }

    #[test]
    fn a_reply_that_is_not_a_list_of_results_is_refused() {
        assert_eq!(
            parse_documents(br#"{"results":[]}"#, Tab::Unread),
            Some(vec![])
        );
        for invalid in [b"nope".as_slice(), b"{}", br#"{"results":{}}"#] {
            assert!(parse_documents(invalid, Tab::Unread).is_none());
        }
    }

    #[test]
    fn one_document_is_read_with_the_text_reader_extracted() {
        let reply = br#"{"count":1,"results":[
            {"id":"01a1b2c3-d4e5-6f70-8192-a3b4c5d6e7f8","title":"An essay","html_content":"<p>Kept text</p><p>More</p>"}
        ]}"#;
        let text = parse_article(reply).unwrap();
        assert!(text.contains("Kept text"));
        assert!(text.contains("More"));
        assert_eq!(
            document_url("01a1b2c3-d4e5-6f70-8192-a3b4c5d6e7f8"),
            "https://readwise.io/api/v3/list/?id=01a1b2c3-d4e5-6f70-8192-a3b4c5d6e7f8&withHtmlContent=true"
        );
        for invalid in [
            b"nope".as_slice(),
            b"{}",
            br#"{"results":[]}"#,
            br#"{"results":[{"id":"a","html_content":"   "}]}"#,
            br#"{"results":[{"id":"a"}]}"#,
        ] {
            assert!(parse_article(invalid).is_none());
        }
    }

    #[test]
    fn a_document_is_moved_by_patching_its_location() {
        assert_eq!(
            update_url("01a1b2c3-d4e5-6f70-8192-a3b4c5d6e7f8"),
            "https://readwise.io/api/v3/update/01a1b2c3-d4e5-6f70-8192-a3b4c5d6e7f8/"
        );
        assert_eq!(location_body("archive"), r#"{"location":"archive"}"#);
        assert_eq!(location_body("shortlist"), r#"{"location":"shortlist"}"#);
        assert_eq!(location_body("later"), r#"{"location":"later"}"#);
        assert!(document_id("01a1b2c3-d4e5-6f70-8192-a3b4c5d6e7f8"));
        assert!(!document_id("../api/v3/update"));
        assert!(!document_id(""));
    }

    #[test]
    fn highlights_are_read_with_the_book_they_came_from() {
        let reply = br#"{"count":2,"results":[
            {"id":1,"text":"Attention is the rarest form of generosity.","note":"keep","highlighted_at":"2026-12-09T18:22:11.000Z","title":"Four Thousand Weeks","url":"https://example.org/book"},
            {"id":2,"text":"  ","highlighted_at":"2026-12-08"}
        ]}"#;
        let highlights = parse_highlights(reply).unwrap();
        assert_eq!(highlights.len(), 1);
        assert_eq!(highlights[0].source, "Four Thousand Weeks");
        assert_eq!(highlights[0].note, "keep");
        assert_eq!(highlights[0].when, "2026-12-09");
        assert!(parse_highlights(b"{}").is_none());
        assert_eq!(
            highlights_url(),
            "https://readwise.io/api/v2/highlights/?page_size=30"
        );
    }

    #[test]
    fn a_highlight_without_a_title_names_its_host_instead() {
        let reply = br#"{"results":[{"id":3,"text":"A line","highlighted_at":"2026-12-01T00:00:00Z","url":"https://www.example.org/essay"}]}"#;
        let highlights = parse_highlights(reply).unwrap();
        assert_eq!(highlights[0].source, "example.org");
    }
}
