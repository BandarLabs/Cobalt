//! The requests the app makes of a Grimmory server, and how it reads the answers.
//!
//! The access token never passes through here after sign-in: every
//! authenticated request names the credential `grimmory`, and the runtime
//! attaches the token to requests for the server the owner typed and nowhere
//! else (see `crates/kobo-policy/src/grimmory_credentials.rs` for exactly which
//! routes and bodies it will carry one on). The one secret this module sees is
//! the token the QR sign-in returns, and it is wrapped so it cannot be printed.

use crate::model::{Entry, LibraryInfo, ShelfInfo, Status, MAX_ENTRIES, MAX_SHELVES, PAGE_SIZE};
use kobo_json::Value;
use kobo_sdk::{Credential, Task};
use std::fmt;

/// The runtime's name for the access token.
pub const SECRET: &str = "grimmory";
/// The runtime's name for the account a password sign-in typed on the reader
/// saved: `username:password`, held by the runtime and never by this app.
pub const LOGIN_SECRET: &str = "grimmory-login";
/// What the approval page shows beside the sign-in request.
const CLIENT_NAME: &str = "Kobo";
/// One chunk of a book. The runtime turns the offset into a `Range` header.
pub const CHUNK: u32 = 256 * 1024;
const MAX_MANIFEST: u32 = 4 * 1024;
const LIST_BYTES: u32 = 1024 * 1024;
const SMALL_BYTES: u32 = 256 * 1024;
/// A cover is a thumbnail; anything bigger is not worth the wait.
pub const THUMBNAIL_BYTES: u32 = 768 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParseError {
    TooLarge,
    Malformed,
}

impl ParseError {
    pub const fn message(self) -> &'static str {
        match self {
            Self::TooLarge => "The server sent more than this Kobo can hold.",
            Self::Malformed => "The server sent something this app does not understand.",
        }
    }
}

/// The address the owner typed, made into the one form every request is built
/// from: `https://host[:port][/path]` with no trailing slash, no account in it
/// and nothing after the path. `None` for anything that is not that.
#[must_use]
pub fn normalize(input: &str) -> Option<String> {
    let text = input.trim();
    let rest = match text.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => rest,
        Some(_) => return None,
        None => text,
    };
    let rest = rest.trim_end_matches('/');
    let (authority, path) = rest.split_once('/').map_or((rest, ""), |(a, p)| (a, p));
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    let host_ok = !host.is_empty()
        && host.len() <= 100
        && !host.starts_with(['.', '-'])
        && !host.ends_with(['.', '-'])
        && !host.contains("..")
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
    let port_ok = port.is_none_or(|port| {
        !port.is_empty() && port.len() <= 5 && port.bytes().all(|b| b.is_ascii_digit())
    });
    let path_ok = path.len() <= 80
        && path
            .split('/')
            .all(|part| path.is_empty() || (!part.is_empty() && part != "." && part != ".."))
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/'));
    if !(host_ok && port_ok && path_ok) {
        return None;
    }
    let host = host.to_ascii_lowercase();
    let mut out = format!("https://{host}");
    if let Some(port) = port {
        out.push(':');
        out.push_str(port);
    }
    if !path.is_empty() {
        out.push('/');
        out.push_str(path);
    }
    Some(out)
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

fn get(server: &str, path_and_query: &str, max_bytes: u32) -> Task {
    Task::Fetch {
        url: format!("{server}{path_and_query}"),
        offset: 0,
        max_bytes,
        credential: Some(account()),
        headers: Vec::new(),
    }
}

// --- Signing in -------------------------------------------------------------

/// Asks for a code to show. Carries no credential: it grants nothing until a
/// signed-in person approves it on the server's own page.
pub fn device_code(server: &str) -> Task {
    let mut body = String::from("{\"clientName\":");
    kobo_json::escape_into(CLIENT_NAME, &mut body);
    body.push('}');
    json_post(format!("{server}/api/v1/auth/device/code"), body, None)
}

/// Asks whether the phone has answered. The device code is the secret here,
/// and it is useless once the token has been handed over.
pub fn device_token(server: &str, device_code: &str) -> Task {
    let mut body = String::from("{\"deviceCode\":");
    kobo_json::escape_into(device_code, &mut body);
    body.push('}');
    json_post(format!("{server}/api/v1/auth/device/token"), body, None)
}

/// Signs in with the username and password the runtime holds. The request
/// names them as a Basic credential, so this app never sees the password, and
/// the reply is the same token the QR approval ends in.
pub fn device_login(server: &str) -> Task {
    let mut body = String::from("{\"clientName\":");
    kobo_json::escape_into(CLIENT_NAME, &mut body);
    body.push('}');
    json_post(
        format!("{server}/api/v1/auth/device/login"),
        body,
        Some(Credential::basic(LOGIN_SECRET)),
    )
}

/// Whether a normalized address names a host by number. The runtime's TLS
/// check does not accept a certificate for a bare address.
pub fn is_ip_literal(server: &str) -> bool {
    let host = server
        .strip_prefix("https://")
        .and_then(|rest| rest.split('/').next())
        .unwrap_or_default();
    host.starts_with('[')
        || host
            .rsplit_once(':')
            .map_or(host, |(name, _)| name)
            .parse::<std::net::Ipv4Addr>()
            .is_ok()
}

/// What the QR code and the screen under it say.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Pairing {
    pub device_code: String,
    pub user_code: String,
    /// What the QR code carries: the server's own approval page.
    pub url: String,
    pub interval: u32,
    pub expires_in: u32,
}

pub fn parse_device_code(bytes: &[u8], server: &str) -> Result<Pairing, ParseError> {
    let value = parse(bytes, SMALL_BYTES)?;
    let text = |key: &str| value.get(key).and_then(Value::as_str);
    let device_code = text("deviceCode")
        .filter(|code| {
            (8..=256).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_graphic())
        })
        .ok_or(ParseError::Malformed)?;
    let user_code = text("userCode")
        .filter(|code| {
            (4..=16).contains(&code.len())
                && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        .ok_or(ParseError::Malformed)?;
    let url = format!("{server}/device?code={user_code}");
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

/// The access token, held only from the moment the server hands it over to the
/// moment it is given to the runtime. It cannot be cloned or printed.
pub struct Token(String);

impl Token {
    pub fn into_string(mut self) -> String {
        std::mem::take(&mut self.0)
    }
}

impl Drop for Token {
    /// A token that was not handed over is overwritten, not just freed.
    fn drop(&mut self) {
        let mut bytes = std::mem::take(&mut self.0).into_bytes();
        bytes.fill(0);
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Token(..)")
    }
}

#[derive(Debug)]
pub enum Poll {
    Pending,
    Approved(Token),
    Denied,
    Expired,
}

pub fn parse_poll(bytes: &[u8]) -> Result<Poll, ParseError> {
    let value = parse(bytes, SMALL_BYTES)?;
    match value.get("status").and_then(Value::as_str) {
        Some("pending") => Ok(Poll::Pending),
        Some("denied") => Ok(Poll::Denied),
        Some("expired") => Ok(Poll::Expired),
        Some("approved") => value
            .get("accessToken")
            .and_then(Value::as_str)
            .filter(|token| {
                (8..=4096).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_graphic())
            })
            .map(|token| Poll::Approved(Token(token.to_owned())))
            .ok_or(ParseError::Malformed),
        _ => Err(ParseError::Malformed),
    }
}

// --- Reading ------------------------------------------------------------------

pub fn me(server: &str) -> Task {
    get(server, "/api/v1/users/me", SMALL_BYTES)
}

pub fn libraries(server: &str) -> Task {
    get(server, "/api/v1/libraries", SMALL_BYTES)
}

pub fn shelves(server: &str) -> Task {
    get(server, "/api/v1/shelves", SMALL_BYTES)
}

/// The books in progress, most recently read first.
pub fn continue_reading(server: &str) -> Task {
    get(
        server,
        "/api/v1/app/books/continue-reading?limit=12",
        LIST_BYTES,
    )
}

/// The books most recently added to the library.
pub fn recently_added(server: &str) -> Task {
    get(
        server,
        "/api/v1/app/books/recently-added?limit=12",
        LIST_BYTES,
    )
}

pub fn shelf_books(server: &str, shelf: u64) -> Task {
    get(
        server,
        &format!("/api/v1/shelves/{shelf}/books"),
        LIST_BYTES,
    )
}

/// One page of the library, newest first, optionally in one library and
/// optionally matching a search.
pub fn page(server: &str, page: u32, library: Option<u64>, query: Option<&str>) -> Task {
    let mut path = format!("/api/v1/books/page?page={page}&size={PAGE_SIZE}&sort=-addedOn");
    if let Some(library) = library {
        path.push_str(&format!("&facet=library:{library}"));
    }
    if let Some(query) = query {
        path.push_str(&format!("&query={}", encoded(query)));
    }
    get(server, &path, LIST_BYTES)
}

/// One book with its description, which a list leaves out.
pub fn detail(server: &str, book: u64) -> Task {
    get(
        server,
        &format!("/api/v1/books/{book}?withDescription=true"),
        SMALL_BYTES,
    )
}

pub fn thumbnail(server: &str, book: u64) -> Task {
    Task::Fetch {
        url: format!("{server}/api/v1/media/book/{book}/thumbnail"),
        offset: 0,
        max_bytes: THUMBNAIL_BYTES,
        credential: Some(account()),
        headers: Vec::new(),
    }
}

/// The next piece of the book's EPUB from `offset`.
pub fn content(server: &str, book: u64, offset: u32) -> Task {
    Task::Fetch {
        url: format!("{server}/api/v1/books/{book}/content?bookType=EPUB"),
        offset,
        max_bytes: CHUNK,
        credential: Some(account()),
        headers: Vec::new(),
    }
}

/// How the server would cut a comic into pieces at this quality.
pub fn comic_manifest(server: &str, book: u64, quality: crate::settings::Quality) -> Task {
    get(
        server,
        &format!("/api/v1/cbx/{book}/comic?quality={}", quality.param()),
        MAX_MANIFEST,
    )
}

/// The next piece of one part of a comic, from `offset`. A part is a small
/// CBZ the server squeezes and caches, so the same offset always means the
/// same bytes.
pub fn comic_part(
    server: &str,
    book: u64,
    quality: crate::settings::Quality,
    part: u32,
    offset: u32,
) -> Task {
    Task::Fetch {
        url: format!(
            "{server}/api/v1/cbx/{book}/comic/parts/{part}?quality={}",
            quality.param()
        ),
        offset,
        max_bytes: CHUNK,
        credential: Some(account()),
        headers: Vec::new(),
    }
}

// --- Changes ------------------------------------------------------------------

/// A change to one book, sent as the state it should end in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Change {
    /// How far in the owner is, in tenths of a percent, in one file of the book.
    Progress {
        file: u64,
        tenths: u16,
    },
    Status(Status),
    /// Forget the place and the status altogether.
    Reset,
}

pub fn change(server: &str, book: u64, change: Change) -> Task {
    match change {
        Change::Progress { file, tenths } => json_post(
            format!("{server}/api/v1/books/progress"),
            format!(
                "{{\"bookId\":{book},\"fileProgress\":{{\"bookFileId\":{file},\"progressPercent\":{}.{}}}}}",
                tenths / 10,
                tenths % 10
            ),
            Some(account()),
        ),
        Change::Status(status) => json_post(
            format!("{server}/api/v1/books/status"),
            format!(
                "{{\"bookIds\":[{book}],\"status\":\"{}\"}}",
                status.wire()
            ),
            Some(account()),
        ),
        Change::Reset => json_post(
            format!("{server}/api/v1/books/reset-progress?type=BOOKLORE"),
            format!("[{book}]"),
            Some(account()),
        ),
    }
}

// --- Parsing ------------------------------------------------------------------

fn parse(bytes: &[u8], limit: u32) -> Result<Value, ParseError> {
    if bytes.len() > limit as usize {
        return Err(ParseError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ParseError::Malformed)?;
    kobo_json::parse(text).map_err(|_| ParseError::Malformed)
}

/// The name to greet the owner by.
pub fn parse_me(bytes: &[u8]) -> Result<String, ParseError> {
    let value = parse(bytes, SMALL_BYTES)?;
    ["name", "username"]
        .into_iter()
        .filter_map(|key| value.get(key).and_then(Value::as_str))
        .map(|name| crate::model::tidy(name, 60))
        .find(|name| !name.is_empty())
        .ok_or(ParseError::Malformed)
}

pub fn parse_libraries(bytes: &[u8]) -> Result<Vec<LibraryInfo>, ParseError> {
    let value = parse(bytes, SMALL_BYTES)?;
    let rows = value.as_array().ok_or(ParseError::Malformed)?;
    Ok(rows
        .iter()
        .filter_map(LibraryInfo::from_json)
        .take(MAX_SHELVES)
        .collect())
}

pub fn parse_shelves(bytes: &[u8]) -> Result<Vec<ShelfInfo>, ParseError> {
    let value = parse(bytes, SMALL_BYTES)?;
    let rows = value.as_array().ok_or(ParseError::Malformed)?;
    Ok(rows
        .iter()
        .filter_map(ShelfInfo::from_json)
        .take(MAX_SHELVES)
        .collect())
}

/// The home lists, which the server sends as plain book summaries.
pub fn parse_summaries(bytes: &[u8]) -> Result<Vec<Entry>, ParseError> {
    let value = parse(bytes, LIST_BYTES)?;
    let rows = value.as_array().ok_or(ParseError::Malformed)?;
    Ok(rows
        .iter()
        .filter_map(Entry::from_summary)
        .take(12)
        .collect())
}

/// The books of a shelf: a plain array.
pub fn parse_books(bytes: &[u8]) -> Result<Vec<Entry>, ParseError> {
    let value = parse(bytes, LIST_BYTES)?;
    let rows = value.as_array().ok_or(ParseError::Malformed)?;
    Ok(rows
        .iter()
        .filter_map(Entry::from_json)
        .take(MAX_ENTRIES)
        .collect())
}

/// A page of the library, and whether more follows it.
#[derive(Debug, Default, PartialEq)]
pub struct Page {
    pub entries: Vec<Entry>,
    pub more: bool,
    pub total: u64,
}

pub fn parse_page(bytes: &[u8]) -> Result<Page, ParseError> {
    let value = parse(bytes, LIST_BYTES)?;
    let rows = value
        .get("content")
        .and_then(Value::as_array)
        .ok_or(ParseError::Malformed)?;
    let info = value.get("page");
    let number = info
        .and_then(|page| page.get("number"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let pages = info
        .and_then(|page| page.get("totalPages"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let total = info
        .and_then(|page| page.get("totalElements"))
        .and_then(Value::as_i64)
        .and_then(|n| u64::try_from(n).ok())
        .unwrap_or(0);
    Ok(Page {
        // A row that cannot be shown is skipped: one odd book is not a reason
        // to lose the rest of the page.
        entries: rows
            .iter()
            .filter_map(Entry::from_json)
            .take(PAGE_SIZE as usize * 2)
            .collect(),
        more: number + 1 < pages,
        total,
    })
}

/// One book, from the detail request.
pub fn parse_detail(bytes: &[u8]) -> Result<Entry, ParseError> {
    let value = parse(bytes, SMALL_BYTES)?;
    Entry::from_json(&value).ok_or(ParseError::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_made_into_one_safe_form_or_refused() {
        for (typed, wanted) in [
            ("https://books.example.com", "https://books.example.com"),
            ("books.example.com/", "https://books.example.com"),
            (
                "  HTTPS://Books.Example.com:8443/  ",
                "https://books.example.com:8443",
            ),
            (
                "https://example.com/grimmory/",
                "https://example.com/grimmory",
            ),
            ("https://192.168.1.20:6060", "https://192.168.1.20:6060"),
        ] {
            assert_eq!(normalize(typed).as_deref(), Some(wanted), "{typed}");
        }
        for typed in [
            "",
            "http://books.example.com",
            "ftp://books.example.com",
            "https://user:pass@books.example.com",
            "https://books.example.com?x=1",
            "https://books.example.com/#top",
            "https://books example.com",
            "https://books.example.com/../x",
            "https://books.example.com/a//b",
            "https://books.example.com:abc",
            "https://.example.com",
            "https://",
        ] {
            assert_eq!(normalize(typed), None, "{typed}");
        }
    }

    #[test]
    fn requests_name_the_credential_and_never_carry_a_token() {
        let server = "https://books.example.com";
        let task = page(server, 2, Some(7), Some("dune messiah"));
        let Task::Fetch {
            url, credential, ..
        } = task
        else {
            panic!("a fetch");
        };
        assert_eq!(
            url,
            "https://books.example.com/api/v1/books/page?page=2&size=20&sort=-addedOn&facet=library:7&query=dune%20messiah"
        );
        assert_eq!(credential, Some(Credential::bearer("grimmory")));
        for task in [
            device_code(server),
            device_token(server, "abcdefgh12345678"),
        ] {
            let Task::Post { credential, .. } = task else {
                panic!("a post");
            };
            assert_eq!(credential, None);
        }
    }

    #[test]
    fn changes_are_sent_as_the_state_they_should_end_in() {
        let body = |change| match super::change("https://s.test", 9, change) {
            Task::Post { url, body, .. } => (url, body),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            body(Change::Progress {
                file: 4,
                tenths: 125
            }),
            (
                "https://s.test/api/v1/books/progress".to_owned(),
                r#"{"bookId":9,"fileProgress":{"bookFileId":4,"progressPercent":12.5}}"#.to_owned()
            )
        );
        assert!(body(Change::Progress {
            file: 4,
            tenths: 1000
        })
        .1
        .contains("\"progressPercent\":100.0"));
        assert_eq!(
            body(Change::Status(Status::Read)).1,
            r#"{"bookIds":[9],"status":"READ"}"#
        );
        assert_eq!(body(Change::Reset).1, "[9]");
    }

    #[test]
    fn the_password_sign_in_names_a_basic_account_and_carries_no_password() {
        let task = device_login("https://books.example.com");
        let Task::Post {
            url,
            body,
            credential,
            ..
        } = &task
        else {
            panic!("{task:?}")
        };
        assert_eq!(url, "https://books.example.com/api/v1/auth/device/login");
        assert_eq!(body, r#"{"clientName":"Kobo"}"#);
        let credential = credential.as_ref().unwrap();
        assert!(kobo_policy::credentials::allowed_request_with_server(
            "grimmory",
            credential,
            url,
            kobo_protocol::CredentialUse::Post,
            Some(body),
            Some("application/json"),
            Some("https://books.example.com"),
        ));
    }

    #[test]
    fn an_address_given_by_number_is_noticed() {
        for ip in [
            "https://192.168.86.100:8443",
            "https://10.0.0.2",
            "https://[::1]:8443/x",
        ] {
            assert!(is_ip_literal(ip), "{ip}");
        }
        for name in [
            "https://books.example.com",
            "https://192.example.com:8443",
            "https://example.com/10.0.0.1",
        ] {
            assert!(!is_ip_literal(name), "{name}");
        }
    }

    /// The policy is the one shipped beside this app: what the app asks for is
    /// exactly what the runtime will let the token go with.
    #[test]
    fn every_request_the_app_makes_is_allowed_by_the_credential_policy() {
        for server in [
            "https://books.example.com",
            "https://example.com:8443/grimmory",
        ] {
            let mut tasks = vec![
                me(server),
                libraries(server),
                shelves(server),
                shelf_books(server, 7),
                detail(server, 42),
                thumbnail(server, 42),
                content(server, 42, 0),
                content(server, 42, 3 * CHUNK),
                page(server, 0, None, None),
                page(server, 12, Some(3), None),
                page(server, 0, None, Some("dune")),
                page(server, 1, Some(3), Some("Ça va? 100% & more/less #1")),
            ];
            for change in [
                Change::Progress { file: 7, tenths: 0 },
                Change::Progress { file: 7, tenths: 1 },
                Change::Progress {
                    file: 7,
                    tenths: 125,
                },
                Change::Progress {
                    file: 7,
                    tenths: 999,
                },
                Change::Progress {
                    file: 7,
                    tenths: 1000,
                },
                Change::Status(Status::Unread),
                Change::Status(Status::Reading),
                Change::Status(Status::Read),
                Change::Reset,
            ] {
                tasks.push(super::change(server, 42, change));
            }
            for task in &tasks {
                let (url, usage, body, kind) = match task {
                    Task::Fetch { url, .. } => {
                        (url, kobo_protocol::CredentialUse::Fetch, None, None)
                    }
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
                        "grimmory",
                        &Credential::bearer(SECRET),
                        url,
                        usage,
                        body,
                        kind,
                        Some(server),
                    ),
                    "{url} {body:?}"
                );
            }
        }
    }

    #[test]
    fn a_page_says_whether_more_follows() {
        let page = parse_page(
            br#"{"content":[{"id":1,"title":"A"},{"id":2,"title":"B"},{"nope":true}],
            "page":{"number":0,"size":20,"totalElements":45,"totalPages":3},"links":[]}"#,
        )
        .unwrap();
        assert_eq!(page.entries.len(), 2);
        assert!(page.more);
        assert_eq!(page.total, 45);
        let last = parse_page(
            br#"{"content":[],"page":{"number":2,"size":20,"totalElements":45,"totalPages":3}}"#,
        )
        .unwrap();
        assert!(!last.more);
        assert!(parse_page(b"[]").is_err());
    }

    #[test]
    fn a_pairing_and_a_token_are_read_strictly() {
        let pairing = parse_device_code(
            br#"{"deviceCode":"x3k9Qm2vT8nLp0aZ","userCode":"ABCD-EFGH","expiresIn":600,"interval":3}"#,
            "https://books.example.com",
        )
        .unwrap();
        assert_eq!(
            pairing.url,
            "https://books.example.com/device?code=ABCD-EFGH"
        );
        assert_eq!((pairing.interval, pairing.expires_in), (3, 600));
        assert!(parse_device_code(
            br#"{"deviceCode":"short","userCode":"X"}"#,
            "https://a.test"
        )
        .is_err());
        assert!(matches!(
            parse_poll(br#"{"status":"approved","accessToken":"eyJhbGciOi.payload.sig"}"#),
            Ok(Poll::Approved(_))
        ));
        assert!(parse_poll(br#"{"status":"approved"}"#).is_err());
        assert!(matches!(
            parse_poll(br#"{"status":"pending"}"#),
            Ok(Poll::Pending)
        ));
        let shown = format!(
            "{:?}",
            parse_poll(br#"{"status":"approved","accessToken":"eyJhbGciOi.payload.sig"}"#)
        );
        assert!(!shown.contains("eyJ"), "{shown}");
    }
}
