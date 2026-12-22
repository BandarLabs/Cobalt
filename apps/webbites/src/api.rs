//! The requests the app makes of `WebBites`, and how it reads the answers.
//!
//! The account key never passes through here: every authenticated request
//! names the credential `webbites`, and the runtime attaches the key (see
//! `crates/kobo-policy/src/webbites_credentials.rs` for exactly where it may
//! go). The only secret this module sees is the one the QR sign-in returns,
//! and it is wrapped so it cannot be printed.

use crate::model::{
    count_of, cursor, instant_of, Board, Bookmark, Detail, Item, Page, Subscription, MAX_BOARDS,
    MAX_BOOKMARKS, MAX_ITEMS, MAX_SUBSCRIPTIONS,
};
use kobo_json::Value;
use kobo_sdk::{Credential, Task};
use std::fmt;

/// The one place the service's address is written down.
pub const API: &str = "https://api.webbites.io";
/// The runtime's name for the account key.
pub const SECRET: &str = "webbites";
/// What the website shows beside the key it mints.
pub const CLIENT_NAME: &str = "WebBites for Kobo";
/// What the phone is told, so the sign-in page can say it is a Kobo.
const CLIENT_QUERY: &str = "client=kobo";

/// Articles per page of a list, and bookmarks per page.
pub const PAGE: u32 = 50;
pub const BOOKMARK_PAGE: u32 = 25;
/// A list reply never needs more than this; the policy allows up to 100.
const LIST_BYTES: u32 = 256 * 1024;
const FILE_BYTES: u32 = 512 * 1024;
/// An article reply can carry the feed's body, the extracted text and a summary.
const DETAIL_BYTES: u32 = 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParseError {
    TooLarge,
    Malformed,
}

impl ParseError {
    pub const fn message(self) -> &'static str {
        match self {
            Self::TooLarge => "WebBites sent more than this Kobo can hold.",
            Self::Malformed => "WebBites sent something this app does not understand.",
        }
    }
}

fn account() -> Credential {
    Credential::bearer(SECRET)
}

fn json_post(url: String, body: String, credential: Option<Credential>) -> Task {
    Task::Post {
        url,
        body,
        content_type: "application/json".into(),
        credential,
        headers: Vec::new(),
        max_bytes: 64 * 1024,
    }
}

fn get(path_and_query: &str, max_bytes: u32) -> Task {
    Task::Fetch {
        url: format!("{API}{path_and_query}"),
        offset: 0,
        max_bytes,
        credential: Some(account()),
        headers: Vec::new(),
    }
}

/// Everything outside letters, digits and `-_.~` is written as `%XX`.
fn encoded(text: &str) -> String {
    use std::fmt::Write as _;
    text.bytes().fold(String::new(), |mut out, byte| {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
        out
    })
}

// --- Signing in -------------------------------------------------------------

/// Asks for a code to show. Carries no credential: it grants nothing until a
/// signed-in person approves it on the website.
pub fn device_start() -> Task {
    let mut body = String::from("{\"clientName\":");
    kobo_json::escape_into(CLIENT_NAME, &mut body);
    body.push('}');
    json_post(format!("{API}/v1/auth/device/start"), body, None)
}

/// Asks whether the phone has answered. The device code is the secret here,
/// and it is useless once the key has been handed over.
pub fn device_poll(device_code: &str) -> Task {
    let mut body = String::from("{\"deviceCode\":");
    kobo_json::escape_into(device_code, &mut body);
    body.push('}');
    json_post(format!("{API}/v1/auth/device/poll"), body, None)
}

/// What the QR code and the screen under it say.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Pairing {
    pub device_code: String,
    pub user_code: String,
    /// The address the QR code carries, with the Kobo marker added.
    pub url: String,
    pub interval: u32,
    pub expires_in: u32,
}

pub fn parse_device_start(bytes: &[u8]) -> Result<Pairing, ParseError> {
    let value = parse(bytes)?;
    let text = |key: &str| value.get(key).and_then(Value::as_str);
    let device_code = text("deviceCode")
        .filter(|code| {
            (8..=256).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_graphic())
        })
        .ok_or(ParseError::Malformed)?;
    let user_code = text("userCode")
        .filter(|code| (4..=16).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_graphic()))
        .ok_or(ParseError::Malformed)?;
    let verification = text("verificationUrl")
        // Only the website itself may say where the QR code points.
        .filter(|url| url.starts_with("https://webbites.io/") && url.len() <= 180)
        .filter(|url| !url.bytes().any(|b| !b.is_ascii_graphic()) && !url.contains('#'))
        .ok_or(ParseError::Malformed)?;
    let url = format!(
        "{verification}{}{CLIENT_QUERY}",
        if verification.contains('?') { '&' } else { '?' }
    );
    // The QR code takes at most this many bytes; see `ScreenBuilder::code`.
    if url.len() > kobo_sdk::MAX_CODE_BYTES {
        return Err(ParseError::TooLarge);
    }
    let seconds = |key: &str, fallback: u32, low: u32, high: u32| {
        u32::try_from(value.get(key).and_then(Value::as_i64).unwrap_or(0))
            .ok()
            .filter(|n| (low..=high).contains(n))
            .unwrap_or(fallback)
    };
    Ok(Pairing {
        device_code: device_code.to_owned(),
        user_code: user_code.to_owned(),
        url,
        interval: seconds("interval", 3, 1, 30),
        expires_in: seconds("expiresIn", 600, 30, 1800),
    })
}

/// The account key, held only from the moment the server hands it over to the
/// moment it is given to the runtime. It cannot be cloned or printed.
pub struct ApiKey(String);

impl ApiKey {
    pub fn into_string(mut self) -> String {
        std::mem::take(&mut self.0)
    }
}

impl Drop for ApiKey {
    /// A key that was not handed over is overwritten, not just freed.
    fn drop(&mut self) {
        let mut bytes = std::mem::take(&mut self.0).into_bytes();
        bytes.fill(0);
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ApiKey(..)")
    }
}

#[derive(Debug)]
pub enum Poll {
    Pending,
    Approved(ApiKey),
    Denied,
    Expired,
}

pub fn parse_poll(bytes: &[u8]) -> Result<Poll, ParseError> {
    let value = parse(bytes)?;
    match value.get("status").and_then(Value::as_str) {
        Some("pending") => Ok(Poll::Pending),
        Some("denied") => Ok(Poll::Denied),
        Some("expired") => Ok(Poll::Expired),
        Some("approved") => value
            .get("apiKey")
            .and_then(Value::as_str)
            .filter(|key| {
                (8..=512).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_graphic())
            })
            .map(|key| Poll::Approved(ApiKey(key.to_owned())))
            .ok_or(ParseError::Malformed),
        _ => Err(ParseError::Malformed),
    }
}

// --- RSS --------------------------------------------------------------------

pub fn subscriptions() -> Task {
    get("/v1/rss/subscriptions", LIST_BYTES)
}

/// Which list of articles a request is for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Source {
    /// Unread articles of every feed.
    Unread,
    /// The Read later shelf.
    Later,
    /// One feed, read and unread.
    Feed(String),
}

pub fn items(source: &Source, cursor: Option<&str>) -> Task {
    let mut query = match source {
        Source::Unread => "unreadOnly=true".to_owned(),
        Source::Later => "readLater=true".to_owned(),
        Source::Feed(id) => format!("subscriptionId={}", encoded(id)),
    };
    query.push_str(&format!("&limit={PAGE}"));
    if let Some(cursor) = cursor {
        query.push_str(&format!("&cursor={}", encoded(cursor)));
    }
    get(&format!("/v1/rss/items?{query}"), LIST_BYTES)
}

pub fn item(id: &str) -> Task {
    get(&format!("/v1/rss/items/{}", encoded(id)), DETAIL_BYTES)
}

/// The full text file an article was extracted to. A plain public file: no
/// credential, and never the account key.
pub fn file(url: &str) -> Task {
    Task::Fetch {
        url: url.to_owned(),
        offset: 0,
        max_bytes: FILE_BYTES,
        credential: None,
        headers: Vec::new(),
    }
}

/// A change to one article, sent as the state it should end in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mark {
    Read,
    Unread,
    Later,
    NotLater,
}

pub fn mark(id: &str, mark: Mark) -> Task {
    let (action, body) = match mark {
        Mark::Read => ("read", ""),
        Mark::Unread => ("unread", ""),
        Mark::Later => ("readLater", "{\"saved\":true}"),
        Mark::NotLater => ("readLater", "{\"saved\":false}"),
    };
    json_post(
        format!("{API}/v1/rss/items/{}/{action}", encoded(id)),
        body.to_owned(),
        Some(account()),
    )
}

/// Asks the service to fetch an article's full text now, for a feed that has
/// extraction on and has not got to this article yet. The answer says whether
/// it worked; the text itself is read back with [`item`].
pub fn extract(id: &str) -> Task {
    json_post(
        format!("{API}/v1/rss/items/{}/extract", encoded(id)),
        "{}".to_owned(),
        Some(account()),
    )
}

pub fn mark_all_read(feed: Option<&str>) -> Task {
    let mut body = String::from("{");
    if let Some(feed) = feed {
        body.push_str("\"subscriptionId\":");
        kobo_json::escape_into(feed, &mut body);
    }
    body.push('}');
    json_post(format!("{API}/v1/rss/markAllRead"), body, Some(account()))
}

// --- Bookmarks --------------------------------------------------------------

pub fn bookmarks(before: Option<&str>) -> Task {
    let mut query = format!("limit={BOOKMARK_PAGE}");
    if let Some(before) = before {
        query.push_str(&format!("&before={}", encoded(before)));
    }
    get(&format!("/v1/api/bookmarks?{query}"), LIST_BYTES)
}

/// The boards, and how many bookmarks each holds.
pub fn boards() -> Task {
    get("/v1/boards", LIST_BYTES)
}

/// One page of a board's bookmarks, `skip` of them in.
pub fn board_bookmarks(board: &str, limit: u32, skip: u32) -> Task {
    get(
        &format!("/v1/boards/{}?limit={limit}&skip={skip}", encoded(board)),
        LIST_BYTES,
    )
}

/// One bookmark whole: its screenshot, notes and where its saved text is.
pub fn bookmark(id: &str) -> Task {
    get(&format!("/v1/api/bookmarks/{}", encoded(id)), DETAIL_BYTES)
}

/// The most of a note's words that are sent; the rest is left off.
const NOTE_CHARS: usize = 6000;

/// A note's words as the paragraphs the service keeps notes in.
fn note_html(text: &str) -> String {
    let mut html = String::new();
    for line in text.chars().take(NOTE_CHARS).collect::<String>().lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        html.push_str("<p>");
        for c in line.chars() {
            match c {
                '&' => html.push_str("&amp;"),
                '<' => html.push_str("&lt;"),
                '>' => html.push_str("&gt;"),
                c => html.push(c),
            }
        }
        html.push_str("</p>");
    }
    html
}

/// A new text note, saved the way the website saves one.
pub fn note(text: &str) -> Task {
    let mut body = String::from("{\"textNote\":");
    kobo_json::escape_into(&note_html(text), &mut body);
    body.push('}');
    json_post(format!("{API}/v1/content/saveNote"), body, Some(account()))
}

// --- Parsing ----------------------------------------------------------------

fn parse(bytes: &[u8]) -> Result<Value, ParseError> {
    if bytes.len() > DETAIL_BYTES as usize {
        return Err(ParseError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ParseError::Malformed)?;
    kobo_json::parse(text).map_err(|_| ParseError::Malformed)
}

/// A page of rows from an array field. Rows without a usable id are skipped:
/// one odd row is not a reason to lose the rest.
fn rows<'a>(value: &'a Value, key: &str, limit: usize) -> Result<&'a [Value], ParseError> {
    let rows = value
        .get(key)
        .and_then(Value::as_array)
        .ok_or(ParseError::Malformed)?;
    if rows.len() > limit * 2 {
        return Err(ParseError::TooLarge);
    }
    Ok(rows)
}

/// The feeds, and the unread total.
pub fn parse_subscriptions(bytes: &[u8]) -> Result<(Vec<Subscription>, u32), ParseError> {
    let value = parse(bytes)?;
    let subs: Vec<Subscription> = rows(&value, "subscriptions", MAX_SUBSCRIPTIONS)?
        .iter()
        .filter_map(Subscription::from_json)
        .take(MAX_SUBSCRIPTIONS)
        .collect();
    let total = if value.get("totalUnread").is_some() {
        count_of(&value, "totalUnread")
    } else {
        subs.iter().map(|sub| sub.unread).sum()
    };
    Ok((subs, total))
}

/// One page of articles. `next` is `None` at the end of the list; a page may
/// be short, or empty, while more remains, so the cursor is what counts.
pub fn parse_items(bytes: &[u8]) -> Result<Page<Item>, ParseError> {
    let value = parse(bytes)?;
    Ok(Page {
        items: rows(&value, "items", MAX_ITEMS)?
            .iter()
            .filter_map(Item::from_json)
            .take(MAX_ITEMS)
            .collect(),
        next: cursor(&value, "nextCursor"),
    })
}

pub fn parse_detail(bytes: &[u8]) -> Result<Detail, ParseError> {
    Detail::from_json(&parse(bytes)?).ok_or(ParseError::Malformed)
}

pub fn parse_boards(bytes: &[u8]) -> Result<Vec<Board>, ParseError> {
    let value = parse(bytes)?;
    Ok(rows(&value, "boards", MAX_BOARDS)?
        .iter()
        .filter_map(Board::from_json)
        .take(MAX_BOARDS)
        .collect())
}

/// One page of a board's bookmarks, and how many it holds in all.
pub fn parse_board_page(bytes: &[u8]) -> Result<(Vec<Bookmark>, u32), ParseError> {
    let value = parse(bytes)?;
    // Each entry holds the bookmark itself under `website`.
    let items = rows(&value, "items", MAX_BOOKMARKS)?
        .iter()
        .filter_map(|entry| entry.get("website").and_then(Bookmark::from_json))
        .take(MAX_BOOKMARKS)
        .collect();
    Ok((items, count_of(&value, "totalBookmarks")))
}

pub fn parse_bookmark_detail(bytes: &[u8]) -> Result<Detail, ParseError> {
    Detail::from_bookmark_json(&parse(bytes)?).ok_or(ParseError::Malformed)
}

pub fn parse_bookmarks(bytes: &[u8]) -> Result<Page<Bookmark>, ParseError> {
    let value = parse(bytes)?;
    Ok(Page {
        items: rows(&value, "bookmarks", MAX_BOOKMARKS)?
            .iter()
            .filter_map(Bookmark::from_json)
            .take(MAX_BOOKMARKS)
            .collect(),
        next: instant_of(&value, "nextBefore"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url_of(task: &Task) -> &str {
        match task {
            Task::Fetch { url, .. } | Task::Post { url, .. } => url,
            _ => panic!("not a request"),
        }
    }

    #[test]
    fn requests_name_the_credential_and_never_hold_it() {
        for task in [
            subscriptions(),
            items(&Source::Unread, None),
            item("AbCdEfGh12"),
            mark("AbCdEfGh12", Mark::Read),
            mark_all_read(None),
            bookmarks(None),
            boards(),
            board_bookmarks("AbCdEfGh12", 25, 0),
            bookmark("AbCdEfGh12"),
            note("a \"quoted\"\nnote"),
        ] {
            let (Task::Fetch { credential, .. } | Task::Post { credential, .. }) = &task else {
                unreachable!()
            };
            assert_eq!(credential, &Some(Credential::bearer("webbites")));
            assert!(url_of(&task).starts_with("https://api.webbites.io/v1/"));
        }
        // The sign-in carries none, and neither does the public file fetch.
        for task in [device_start(), device_poll("code-code")] {
            assert!(matches!(
                task,
                Task::Post {
                    credential: None,
                    ..
                }
            ));
        }
        assert!(matches!(
            file("https://files.example/a.html"),
            Task::Fetch {
                credential: None,
                ..
            }
        ));
    }

    #[test]
    fn urls_are_exactly_what_the_policy_allows() {
        assert_eq!(
            url_of(&items(&Source::Unread, None)),
            "https://api.webbites.io/v1/rss/items?unreadOnly=true&limit=50"
        );
        assert_eq!(
            url_of(&items(&Source::Later, Some("abc_-9"))),
            "https://api.webbites.io/v1/rss/items?readLater=true&limit=50&cursor=abc_-9"
        );
        assert_eq!(
            url_of(&items(&Source::Feed("AbCdEfGh12".into()), None)),
            "https://api.webbites.io/v1/rss/items?subscriptionId=AbCdEfGh12&limit=50"
        );
        assert_eq!(
            url_of(&bookmarks(Some("2026-11-29T08:13:20.123Z"))),
            "https://api.webbites.io/v1/api/bookmarks?limit=25&before=2026-11-29T08%3A13%3A20.123Z"
        );
        let Task::Post { body, .. } = mark("AbCdEfGh12", Mark::NotLater) else {
            unreachable!()
        };
        assert_eq!(body, "{\"saved\":false}");
        let Task::Post { body, .. } = mark_all_read(Some("AbCdEfGh12")) else {
            unreachable!()
        };
        assert_eq!(body, "{\"subscriptionId\":\"AbCdEfGh12\"}");
    }

    /// Every authenticated request the app can make is one the platform's
    /// credential policy lets the key go with, and the policy is the one
    /// shipped beside this app.
    #[test]
    fn every_request_the_app_makes_is_allowed_by_the_credential_policy() {
        let id = "AbCdEfGh12";
        let mut tasks = vec![
            subscriptions(),
            item(id),
            bookmarks(None),
            bookmarks(Some("2026-11-29T08:13:20.123Z")),
            mark_all_read(None),
            mark_all_read(Some(id)),
            boards(),
            board_bookmarks(id, 25, 0),
            board_bookmarks(id, 50, 50),
            bookmark(id),
            note("hello\nworld \"q\" \u{e9} \u{1f600} \\"),
        ];
        for source in [Source::Unread, Source::Later, Source::Feed(id.to_owned())] {
            tasks.push(items(&source, None));
            tasks.push(items(&source, Some("MTc2NDQ0OjEyMw")));
        }
        for change in [Mark::Read, Mark::Unread, Mark::Later, Mark::NotLater] {
            tasks.push(mark(id, change));
        }
        for task in &tasks {
            let (url, usage, body, kind) = match task {
                Task::Fetch { url, .. } => (url, kobo_protocol::CredentialUse::Fetch, None, None),
                Task::Post {
                    url,
                    body,
                    content_type,
                    ..
                } => (
                    url,
                    kobo_protocol::CredentialUse::Post,
                    Some(body.as_str()),
                    Some(content_type.as_str()),
                ),
                other => panic!("{other:?}"),
            };
            assert!(
                kobo_policy::credentials::allowed_request_with_server(
                    "webbites",
                    &Credential::bearer(SECRET),
                    url,
                    usage,
                    body,
                    kind,
                    Some(API),
                ),
                "{url} {body:?}"
            );
        }
    }

    #[test]
    fn a_pairing_carries_the_kobo_marker_and_fits_the_code() {
        let pairing = parse_device_start(
            br#"{"deviceCode":"x3k9Qm2vT8nLp0aZ","userCode":"BCDF-GHJK","verificationUrl":"https://webbites.io/cli?code=BCDF-GHJK","expiresIn":600,"interval":3}"#,
        )
        .unwrap();
        assert_eq!(
            pairing.url,
            "https://webbites.io/cli?code=BCDF-GHJK&client=kobo"
        );
        assert_eq!((pairing.interval, pairing.expires_in), (3, 600));
        assert!(pairing.url.len() <= kobo_sdk::MAX_CODE_BYTES);
        let bare = parse_device_start(
            br#"{"deviceCode":"x3k9Qm2vT8nLp0aZ","userCode":"BCDF-GHJK","verificationUrl":"https://webbites.io/cli"}"#,
        )
        .unwrap();
        assert_eq!(bare.url, "https://webbites.io/cli?client=kobo");
        assert_eq!(bare.interval, 3, "a missing interval is the usual one");
        for bad in [
            &br#"{"deviceCode":"x3k9Qm2vT8nLp0aZ","userCode":"BCDF-GHJK","verificationUrl":"http://webbites.io/cli"}"#[..],
            br#"{"deviceCode":"x","userCode":"BCDF-GHJK","verificationUrl":"https://webbites.io/cli"}"#,
            br#"{"userCode":"BCDF-GHJK","verificationUrl":"https://webbites.io/cli"}"#,
            br#"{"deviceCode":"x3k9Qm2vT8nLp0aZ","userCode":"BCDF-GHJK","verificationUrl":"https://example.com/cli"}"#,
            br#"{"deviceCode":"x3k9Qm2vT8nLp0aZ","userCode":"BCDF-GHJK","verificationUrl":"https://webbites.io.example.com/cli"}"#,
            br#"{"deviceCode":"x3k9Qm2vT8nLp0aZ","userCode":"BCDF-GHJK","verificationUrl":"https://webbites.io@example.com/cli"}"#,
            br#"{"deviceCode":"x3k9Qm2vT8nLp0aZ","userCode":"BCDF-GHJK","verificationUrl":"https://webbites.io"}"#,
            br"[]",
            b"nonsense",
        ] {
            assert!(parse_device_start(bad).is_err());
        }
        let long = format!(
            r#"{{"deviceCode":"x3k9Qm2vT8nLp0aZ","userCode":"BCDF-GHJK","verificationUrl":"https://webbites.io/cli?code={}"}}"#,
            "A".repeat(170)
        );
        assert!(
            parse_device_start(long.as_bytes()).is_err(),
            "too long for a code"
        );
    }

    #[test]
    fn a_poll_is_one_of_four_answers_and_the_key_cannot_be_printed() {
        assert!(matches!(
            parse_poll(br#"{"status":"pending"}"#),
            Ok(Poll::Pending)
        ));
        assert!(matches!(
            parse_poll(br#"{"status":"denied"}"#),
            Ok(Poll::Denied)
        ));
        assert!(matches!(
            parse_poll(br#"{"status":"expired"}"#),
            Ok(Poll::Expired)
        ));
        let approved =
            parse_poll(br#"{"status":"approved","apiKey":"wb_live_secretsecret"}"#).unwrap();
        assert!(!format!("{approved:?}").contains("secret"));
        let Poll::Approved(key) = approved else {
            panic!("approved")
        };
        assert_eq!(key.into_string(), "wb_live_secretsecret");
        for bad in [
            &br#"{"status":"approved"}"#[..],
            br#"{"status":"approved","apiKey":""}"#,
            br#"{"status":"approved","apiKey":"has space in it"}"#,
            br#"{"status":"maybe"}"#,
            br"{}",
        ] {
            assert!(parse_poll(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn items_parse_with_nulls_short_pages_and_odd_rows() {
        let page = parse_items(
            br#"{"success":true,"items":[
                {"id":"ItemItem01","feedId":"AbCdEfGh12","feedTitle":"Feed","title":"One","publishedAt":null,
                 "excerpt":null,"isRead":false,"isReadLater":true,"hasExtracted":true,"hasSummary":false},
                {"id":"short","title":"Bad id"},
                {"title":"No id"},
                {"id":"ItemItem02","title":null,"isRead":true}
            ],"nextCursor":"MTc2NDQ0OjEyMw"}"#,
        )
        .unwrap();
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.items[0].title, "One");
        assert!(page.items[0].later && !page.items[0].read);
        assert_eq!(page.items[1].title, "Untitled");
        assert_eq!(page.next.as_deref(), Some("MTc2NDQ0OjEyMw"));
        // An unread page may be empty with more to come, or the end of the list.
        let empty = parse_items(br#"{"items":[],"nextCursor":"abc"}"#).unwrap();
        assert!(empty.items.is_empty() && empty.next.is_some());
        let end = parse_items(br#"{"items":[],"nextCursor":null}"#).unwrap();
        assert_eq!(end, Page::default());
        // A cursor that is not what the backend writes is no cursor.
        let odd = parse_items(br#"{"items":[],"nextCursor":"a b/c"}"#).unwrap();
        assert_eq!(odd.next, None);
        assert!(parse_items(br#"{"items":"nope"}"#).is_err());
        assert!(parse_items(b"<html>").is_err());
    }

    #[test]
    fn subscriptions_carry_counts_and_a_total() {
        let (subs, total) = parse_subscriptions(
            br#"{"subscriptions":[
                {"id":"AbCdEfGh12","title":"A","unreadCount":4,"feed":{"title":"ignored"}},
                {"id":"AbCdEfGh13","title":"","feed":{"title":"From feed"},"unreadCount":null}
            ],"totalUnread":9}"#,
        )
        .unwrap();
        assert_eq!(subs[0].unread, 4);
        assert_eq!(subs[1].title, "From feed");
        assert_eq!(subs[1].unread, 0);
        assert_eq!(total, 9);
        let (_, summed) = parse_subscriptions(
            br#"{"subscriptions":[{"id":"AbCdEfGh12","title":"A","unreadCount":4}]}"#,
        )
        .unwrap();
        assert_eq!(summed, 4);
    }

    #[test]
    fn a_detail_reads_from_the_item_envelope_or_the_root() {
        let nested = br#"{"success":true,"item":{"id":"ItemItem01","title":"T","feedTitle":"F",
            "rssContentHtml":"<p>x</p>","extractedFileUrl":"https://files.example/a.html",
            "extractedText":null,"aiSummary":{"tldr":"Short","pointsThatBestDescribeThePage":
            [{"title":"P","oneLineDescription":"line","emojiThatBestRepresentsThePoint":"fire"}]}}}"#;
        let detail = parse_detail(nested).unwrap();
        assert_eq!(
            detail.extracted_url.as_deref(),
            Some("https://files.example/a.html")
        );
        let summary = detail.summary.unwrap();
        assert_eq!(summary.tldr, "Short");
        assert_eq!(summary.points, vec![("P".to_owned(), "line".to_owned())]);
        let flat =
            parse_detail(br#"{"id":"ItemItem01","extractedFileUrl":"http://insecure.example/a"}"#)
                .unwrap();
        assert_eq!(flat.extracted_url, None, "only https files are fetched");
        assert!(parse_detail(br#"{"item":{"title":"no id"}}"#).is_err());
    }

    #[test]
    fn bookmarks_parse_with_summaries_notes_and_a_before_cursor() {
        let page = parse_bookmarks(
            br#"{"bookmarks":[
                {"id":"MarkMark01","title":"Saved page","url":"https://example.com/a","author":null,
                 "description":"About it","summary":{"tldr":"Gist"},"note":"mine","textNote":null,
                 "createdAt":"2026-11-29T08:13:20.000Z"},
                {"id":"MarkMark02","title":null,"summary":"plain summary"}
            ],"nextBefore":"2026-11-28T10:00:00.000Z"}"#,
        )
        .unwrap();
        assert_eq!(page.items[0].summary, "Gist");
        assert_eq!(page.items[0].note, "mine");
        assert_eq!(page.items[1].summary, "plain summary");
        assert_eq!(page.items[1].title, "Untitled");
        assert_eq!(page.next.as_deref(), Some("2026-11-28T10:00:00.000Z"));
        let end = parse_bookmarks(br#"{"bookmarks":[],"nextBefore":null}"#).unwrap();
        assert_eq!(end.next, None);
        assert!(page.items[0].markup().contains("Description"));
    }
}
