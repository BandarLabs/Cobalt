//! One article in the reading queue, whichever service it came from, and the
//! tabs the queue shows.
//!
//! The queue, the offline copy, the outbox and the reader are the same for
//! every service this application can read. Only the addresses and the reply
//! shapes differ, and those live beside this module: one module per service.

use kobo_json::Value;

/// A tab of the queue.
///
/// Which tabs a service offers is the service's own answer, asked of
/// [`crate::provider::Provider::tabs`]: Linkwarden has no archive to show,
/// and Readwise Reader keeps its inbox and its Later apart.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Tab {
    #[default]
    Unread,
    /// Readwise Reader's Later. Every other service files a saved article in
    /// one place and this tab is not offered.
    Later,
    Starred,
    Archive,
}

impl Tab {
    /// The action name the tab's chip answers to.
    pub const fn action(self) -> &'static str {
        match self {
            Self::Unread => "unread",
            Self::Later => "later",
            Self::Starred => "starred",
            Self::Archive => "archive-tab",
        }
    }

    /// The letter this tab is saved as in the offline copy.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Unread => "u",
            Self::Later => "l",
            Self::Starred => "s",
            Self::Archive => "a",
        }
    }

    pub fn decode(code: &str) -> Option<Self> {
        match code {
            "u" => Some(Self::Unread),
            "l" => Some(Self::Later),
            "s" => Some(Self::Starred),
            "a" => Some(Self::Archive),
            _ => None,
        }
    }
}

/// One saved article, as the queue holds it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    /// The service's own identity for the article, kept as text: Wallabag
    /// and Linkwarden count in numbers, Readeck and Readwise do not.
    pub id: String,
    pub title: String,
    /// Where it came from, said in one line under the title.
    pub site: String,
    /// Minutes, where the service says; zero where it does not.
    pub reading_time: u64,
    /// Extracted text kept for reading offline, empty until it is fetched.
    pub content: String,
    /// Words already read, so a reopened article resumes where it was left.
    pub position: usize,
    pub starred: bool,
    pub archived: bool,
    /// The tab this article was fetched for. Archiving or starring from the
    /// reader moves it between tabs, so the queue and the service agree
    /// without waiting for the next sync.
    pub list: Tab,
}

impl Entry {
    /// The summary line under a row: where it is from and how long it is.
    pub fn summary(&self) -> String {
        if self.reading_time == 0 {
            self.site.clone()
        } else {
            format!("{} · {} min", self.site, self.reading_time)
        }
    }
}

/// One highlight, as Readwise reports it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Highlight {
    pub text: String,
    /// What the owner wrote under it, when they did.
    pub note: String,
    /// The book or article it was made in.
    pub source: String,
    /// The day it was made, as the service reported it.
    pub when: String,
}

/// One line of text: runs of whitespace collapse, so a title cannot take two
/// rows it was not measured for.
pub fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A field that is text, or the fallback when it is missing or blank.
pub fn text(value: &Value, key: &str, fallback: &str) -> String {
    let found = value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if found.is_empty() {
        fallback.to_owned()
    } else {
        found.to_owned()
    }
}

/// Wallabag's flags are numbers, and either way of saying one is accepted.
pub fn flag(value: &Value, key: &str) -> bool {
    match value.get(key) {
        Some(Value::Bool(flag)) => *flag,
        Some(value) => value.as_i64() == Some(1),
        None => false,
    }
}

/// A boolean field, as the newer services write one.
pub fn boolean(value: &Value, key: &str) -> bool {
    value
        .get(key)
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// A count of minutes, or zero when the service does not say.
pub fn minutes(value: &Value, key: &str) -> u64 {
    value
        .get(key)
        .and_then(Value::as_i64)
        .and_then(|count| u64::try_from(count).ok())
        .unwrap_or(0)
}

/// The host of a link, for a row that has no site name of its own.
pub fn host_of(url: &str) -> String {
    url.strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .trim_start_matches("www.")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_round_trip_through_the_letters_they_are_saved_as() {
        for tab in [Tab::Unread, Tab::Later, Tab::Starred, Tab::Archive] {
            assert_eq!(Tab::decode(tab.code()), Some(tab));
        }
        assert_eq!(Tab::decode("x"), None);
        assert_eq!(Tab::Unread.action(), "unread");
        assert_eq!(Tab::Archive.action(), "archive-tab");
    }

    #[test]
    fn a_row_summary_carries_the_minutes_only_when_the_service_says() {
        let mut entry = Entry {
            id: "7".into(),
            title: "A piece".into(),
            site: "example.org".into(),
            reading_time: 0,
            content: String::new(),
            position: 0,
            starred: false,
            archived: false,
            list: Tab::Unread,
        };
        assert_eq!(entry.summary(), "example.org");
        entry.reading_time = 4;
        assert_eq!(entry.summary(), "example.org · 4 min");
    }

    #[test]
    fn whitespace_collapses_and_missing_text_falls_back() {
        assert_eq!(clean(" two\n lines\t here "), "two lines here");
        let value = kobo_json::parse(r#"{"title":"  ","site":"example.org"}"#).unwrap();
        assert_eq!(text(&value, "title", "Untitled"), "Untitled");
        assert_eq!(text(&value, "site", "Untitled"), "example.org");
    }

    #[test]
    fn flags_are_read_from_either_shape_a_service_uses() {
        let value =
            kobo_json::parse(r#"{"a":1,"b":0,"c":true,"d":false}"#).unwrap();
        assert!(flag(&value, "a"));
        assert!(!flag(&value, "b"));
        assert!(flag(&value, "c"));
        assert!(!flag(&value, "d"));
        assert!(!flag(&value, "missing"));
        assert!(boolean(&value, "c"));
        assert!(!boolean(&value, "a"));
        assert_eq!(minutes(&value, "a"), 1);
        assert_eq!(minutes(&value, "missing"), 0);
    }

    #[test]
    fn a_host_is_taken_from_a_link_for_a_row_with_no_site_name() {
        assert_eq!(host_of("https://www.example.org/a/b?c=1"), "example.org");
        assert_eq!(host_of("http://example.org"), "example.org");
        assert_eq!(host_of("example.org/x"), "example.org");
    }
}
