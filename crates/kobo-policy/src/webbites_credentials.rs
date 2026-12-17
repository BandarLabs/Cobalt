//! `WebBites` requests bound to `https://api.webbites.io` and the API key its QR
//! sign-in minted. Deliberately no other host, no unbound key, and no route
//! or method beyond the RSS reader and the bookmark list the app uses.
//!
//! The sign-in itself (`/v1/auth/device/*`) carries no credential, so it is
//! not decided here.
use kobo_protocol::{Credential, CredentialUse, SecretHeader};

/// The only origin the key may be sent to.
pub(super) const ORIGIN: &str = "https://api.webbites.io";

pub(super) fn allowed(
    credential: &Credential,
    server: &str,
    url: &str,
    usage: CredentialUse,
    body: Option<&str>,
    content_type: Option<&str>,
) -> bool {
    if credential.secret != "webbites"
        || credential.header != SecretHeader::Bearer
        || server.trim_end_matches('/') != ORIGIN
        || url.contains('#')
        || url.chars().any(char::is_control)
        || !super::servers::contains(server, url)
    {
        return false;
    }
    let Ok(target) = kobo_net::parse(url) else {
        return false;
    };
    match usage {
        CredentialUse::Fetch => {
            body.is_none() && content_type.is_none() && read_route(&target.path)
        }
        CredentialUse::Post => {
            content_type == Some("application/json")
                && body.is_some_and(|body| write_route(&target.path, body))
        }
        _ => false,
    }
}

/// A Parse object id: short, alphanumeric, nothing that could be a path.
fn id(text: &str) -> bool {
    (8..=32).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// A page size, written the way the app writes it: no sign, no leading zero.
fn limit(text: &str) -> bool {
    text.parse::<u8>()
        .is_ok_and(|number| (1..=100).contains(&number) && number.to_string() == text)
}

/// An opaque paging cursor: base64url, as the backend writes it.
fn cursor(text: &str) -> bool {
    (1..=128).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// `2026-11-29T08:13:20.123Z`, with the colons written raw or as `%3A`.
fn instant(text: &str) -> bool {
    let plain = text.replace("%3A", ":");
    let shape = b"dddd-dd-ddTdd:dd:dd";
    let fits = plain.len() >= shape.len()
        && shape
            .iter()
            .zip(plain.as_bytes())
            .all(|(want, got)| match want {
                b'd' => got.is_ascii_digit(),
                other => other == got,
            });
    if !fits {
        return false;
    }
    // Checked, never sliced: `get` and `strip_suffix` refuse instead of panicking.
    let Some(rest) = plain
        .get(shape.len()..)
        .and_then(|rest| rest.strip_suffix('Z'))
    else {
        return false;
    };
    rest.is_empty()
        || rest
            .strip_prefix('.')
            .is_some_and(|ms| (1..=3).contains(&ms.len()) && ms.bytes().all(|b| b.is_ascii_digit()))
}

/// Each parameter once, from this list, with a value its check accepts.
fn parameters(query: &str, check: fn(&str, &str) -> bool) -> Option<Vec<&str>> {
    let mut seen = Vec::new();
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=')?;
        if seen.contains(&key) || !check(key, value) {
            return None;
        }
        seen.push(key);
    }
    Some(seen)
}

fn items_parameter(key: &str, value: &str) -> bool {
    match key {
        "subscriptionId" => id(value),
        "unreadOnly" | "readLater" => value == "true",
        "limit" => limit(value),
        "cursor" => cursor(value),
        _ => false,
    }
}

fn bookmarks_parameter(key: &str, value: &str) -> bool {
    match key {
        "limit" => limit(value),
        "before" => instant(value),
        _ => false,
    }
}

/// A whole count written the way the app writes it: digits, no leading zero.
fn skip(text: &str) -> bool {
    text.len() <= 5
        && text.bytes().all(|byte| byte.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'))
}

fn board_parameter(key: &str, value: &str) -> bool {
    match key {
        "limit" => limit(value),
        "skip" => skip(value),
        _ => false,
    }
}

fn read_route(route: &str) -> bool {
    if route == "/v1/rss/subscriptions" || route == "/v1/boards" {
        return true;
    }
    // One board's bookmarks: `/v1/boards/<id>?limit=25&skip=0`.
    if let Some((board, query)) = route
        .strip_prefix("/v1/boards/")
        .and_then(|rest| rest.split_once('?'))
    {
        return id(board) && parameters(query, board_parameter).is_some();
    }
    if let Some(bookmark) = route.strip_prefix("/v1/api/bookmarks/") {
        return id(bookmark);
    }
    if let Some(query) = route.strip_prefix("/v1/rss/items?") {
        // The Read later shelf takes no feed and no unread filter.
        return parameters(query, items_parameter).is_some_and(|keys| {
            !keys.contains(&"readLater")
                || keys
                    .iter()
                    .all(|key| matches!(*key, "readLater" | "limit" | "cursor"))
        });
    }
    if let Some(query) = route.strip_prefix("/v1/api/bookmarks?") {
        return parameters(query, bookmarks_parameter).is_some();
    }
    route.strip_prefix("/v1/rss/items/").is_some_and(id)
}

/// `{"textNote":"..."}` with the text a well-formed JSON string of at most
/// [`NOTE_BYTES`] bytes: no raw quote, no control character, and every escape
/// one JSON allows. The server checks the same again; this is what keeps the
/// key from carrying anything else.
fn note_body(body: &str) -> bool {
    let Some(text) = body
        .strip_prefix(r#"{"textNote":""#)
        .and_then(|rest| rest.strip_suffix(r#""}"#))
    else {
        return false;
    };
    if text.is_empty() || text.len() > NOTE_BYTES {
        return false;
    }
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return false,
            c if c.is_control() => return false,
            '\\' => match chars.next() {
                Some('"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't') => {}
                Some('u') => {
                    for _ in 0..4 {
                        if !chars.next().is_some_and(|hex| hex.is_ascii_hexdigit()) {
                            return false;
                        }
                    }
                }
                _ => return false,
            },
            _ => {}
        }
    }
    true
}

/// The most a note body may weigh, escapes included.
const NOTE_BYTES: usize = 32 * 1024;

fn write_route(route: &str, body: &str) -> bool {
    if route == "/v1/content/saveNote" {
        return note_body(body);
    }
    if route == "/v1/rss/markAllRead" {
        return body == "{}"
            || body
                .strip_prefix(r#"{"subscriptionId":""#)
                .and_then(|rest| rest.strip_suffix(r#""}"#))
                .is_some_and(id);
    }
    let Some((item, action)) = route
        .strip_prefix("/v1/rss/items/")
        .and_then(|rest| rest.split_once('/'))
    else {
        return false;
    };
    id(item)
        && match action {
            "read" | "unread" => body.is_empty() || body == "{}",
            "readLater" => matches!(body, r#"{"saved":true}"# | r#"{"saved":false}"#),
            // Fetch this article's full text now, for a feed with extraction on.
            "extract" => body == "{}",
            _ => false,
        }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credentials::{allowed_request, allowed_request_with_server, servers};

    const SERVER: &str = "https://api.webbites.io";
    const ITEM: &str = "AbCdEfGh12";
    const JSON: Option<&str> = Some("application/json");

    fn request(route: &str, usage: CredentialUse, body: Option<&str>, mime: Option<&str>) -> bool {
        allowed_request_with_server(
            "webbites",
            &Credential::bearer("webbites"),
            &format!("{SERVER}{route}"),
            usage,
            body,
            mime,
            Some(SERVER),
        )
    }

    fn get(route: &str) -> bool {
        request(route, CredentialUse::Fetch, None, None)
    }

    fn post(route: &str, body: &str) -> bool {
        request(route, CredentialUse::Post, Some(body), JSON)
    }

    #[test]
    fn only_the_webbites_app_may_store_the_account() {
        assert!(servers::may_set("webbites", "webbites"));
        assert!(!servers::may_set("webbites", "other"));
        assert!(!servers::may_set("readeck", "webbites"));
        assert!(servers::valid_server(SERVER));
    }

    #[test]
    fn the_reviewed_reads_are_allowed() {
        for route in [
            "/v1/rss/subscriptions".to_owned(),
            "/v1/rss/items?limit=50".to_owned(),
            "/v1/rss/items?unreadOnly=true&limit=50".to_owned(),
            format!("/v1/rss/items?subscriptionId={ITEM}&limit=30&cursor=MTc2NDQ0OjEyMw"),
            format!("/v1/rss/items?subscriptionId={ITEM}&unreadOnly=true&limit=100"),
            "/v1/rss/items?readLater=true&limit=50&cursor=abc-_9".to_owned(),
            format!("/v1/rss/items/{ITEM}"),
            "/v1/api/bookmarks?limit=25".to_owned(),
            "/v1/api/bookmarks?limit=25&before=2026-11-29T08:13:20.123Z".to_owned(),
            "/v1/api/bookmarks?limit=25&before=2026-11-29T08%3A13%3A20.123Z".to_owned(),
            "/v1/boards".to_owned(),
            format!("/v1/boards/{ITEM}?limit=25&skip=0"),
            format!("/v1/boards/{ITEM}?skip=50&limit=50"),
            format!("/v1/api/bookmarks/{ITEM}"),
        ] {
            assert!(get(&route), "{route}");
        }
    }

    #[test]
    fn the_reviewed_writes_are_allowed_as_posts_only() {
        for (route, body) in [
            (format!("/v1/rss/items/{ITEM}/read"), ""),
            (format!("/v1/rss/items/{ITEM}/read"), "{}"),
            (format!("/v1/rss/items/{ITEM}/unread"), ""),
            (
                format!("/v1/rss/items/{ITEM}/readLater"),
                r#"{"saved":true}"#,
            ),
            (
                format!("/v1/rss/items/{ITEM}/readLater"),
                r#"{"saved":false}"#,
            ),
            ("/v1/rss/markAllRead".to_owned(), "{}"),
            (
                "/v1/rss/markAllRead".to_owned(),
                r#"{"subscriptionId":"AbCdEfGh12"}"#,
            ),
            (format!("/v1/rss/items/{ITEM}/extract"), "{}"),
        ] {
            assert!(post(&route, body), "{route} {body}");
            for usage in [
                CredentialUse::Fetch,
                CredentialUse::Put,
                CredentialUse::Patch,
            ] {
                assert!(
                    !request(&route, usage, Some(body), JSON),
                    "{route} as {usage:?}"
                );
            }
            // A write needs its JSON content type, and a read carries no body.
            assert!(!request(
                &route,
                CredentialUse::Post,
                Some(body),
                Some("text/plain")
            ));
            assert!(!request(&route, CredentialUse::Post, Some(body), None));
        }
        assert!(!request(
            &format!("/v1/rss/items/{ITEM}"),
            CredentialUse::Fetch,
            Some("body"),
            None
        ));
        assert!(!request(
            &format!("/v1/rss/items/{ITEM}"),
            CredentialUse::Fetch,
            None,
            JSON
        ));
    }

    #[test]
    fn other_routes_and_methods_are_denied() {
        for route in [
            "/",
            "/v1/rss",
            "/v1/rss/subscriptions/",
            "/v1/rss/subscriptions?limit=1",
            "/v1/rss/subscriptions/AbCdEfGh12",
            "/v1/rss/feed",
            "/v1/rss/discover?url=https://example.com",
            "/v1/rss/opml/export",
            "/v1/rss/items/",
            "/v1/rss/items/short",
            "/v1/rss/items/AbCdEfGh12/",
            "/v1/rss/items/AbCdEfGh12/audio",
            "/v1/rss/items/../subscriptions",
            "/v1/rss/items/%2e%2e/subscriptions",
            "/v1/rss/items?",
            "/v1/rss/items?limit=0",
            "/v1/rss/items?limit=101",
            "/v1/rss/items?limit=050",
            "/v1/rss/items?limit=-1",
            "/v1/rss/items?limit=5&limit=6",
            "/v1/rss/items?limit=5&extra=1",
            "/v1/rss/items?limit=5&",
            "/v1/rss/items?unreadOnly=false",
            "/v1/rss/items?subscriptionId=a/b",
            "/v1/rss/items?subscriptionId=AbCdEfGh12%2F..",
            "/v1/rss/items?cursor=a%20b",
            "/v1/rss/items?cursor=",
            "/v1/rss/items?readLater=true&unreadOnly=true",
            "/v1/rss/items?readLater=true&subscriptionId=AbCdEfGh12",
            "/v1/api/bookmarks",
            "/v1/api/bookmarks?limit=25&tag=x",
            "/v1/api/bookmarks?limit=25&q=secret",
            "/v1/api/bookmarks?before=yesterday",
            "/v1/api/bookmarks?before=2026-11-29",
            "/v1/api/bookmarks?before=2026-11-29T08:13:20.1234Z",
            "/v1/api/bookmarks?before=2026-11-29T08:13:2Z",
            "/v1/api/bookmarks?before=2026-11-29T08:13:20éZ",
            "/v1/api/bookmarks/short",
            "/v1/api/bookmarks/AbCdEfGh12/",
            "/v1/api/bookmarks/AbCdEfGh12/transcribe",
            "/v1/boards/",
            "/v1/boards?limit=5",
            "/v1/boards/AbCdEfGh12",
            "/v1/boards/AbCdEfGh12/bookmarks",
            "/v1/boards/AbCdEfGh12?limit=25&skip=007",
            "/v1/boards/AbCdEfGh12?limit=25&skip=-1",
            "/v1/boards/AbCdEfGh12?limit=25&q=x",
            "/v1/boards/AbCdEfGh12/sharing",
            "/v1/boards/a%2Fb?limit=25",
            "/v1/api/notes",
            "/v1/content/saveNote",
            "/v1/boards/AbCdEfGh12/members",
            "/v1/api/usage",
            "/v1/api/webhooks",
            "/v1/keys/list",
            "/v1/keys/revoke",
            "/v1/me/email",
            "/v1/auth/logout",
            "/v1/auth/generate-api-key",
            "/v1/auth/device/confirm",
            "/v1/search",
            "/v1/admin/users",
            "/v1/rss/subscriptions#fragment",
        ] {
            assert!(!get(route), "{route}");
            assert!(!post(route, "{}"), "{route}");
        }
        // A write route is not a read route, and the other way round.
        assert!(!get(&format!("/v1/rss/items/{ITEM}/read")));
        // Fetching the full text is a write that takes an empty body only.
        let extract = format!("/v1/rss/items/{ITEM}/extract");
        assert!(!get(&extract));
        for body in ["", "x", r#"{"force":true}"#] {
            assert!(!post(&extract, body), "{body}");
        }
        assert!(!post("/v1/rss/subscriptions", "{}"));
        assert!(!post(&format!("/v1/rss/items/{ITEM}"), "{}"));
        assert!(!post("/v1/rss/items?limit=1", "{}"));
    }

    #[test]
    fn a_note_is_posted_only_as_one_well_formed_string() {
        for body in [
            r#"{"textNote":"Buy milk"}"#,
            r#"{"textNote":"line one\nline \"two\" \u00e9 \\ \/"}"#,
            "{\"textNote\":\"na\u{ef}ve caf\u{e9}\"}",
        ] {
            assert!(post("/v1/content/saveNote", body), "{body}");
            assert!(!get("/v1/content/saveNote"));
        }
        for body in [
            "",
            "{}",
            r#"{"textNote":""}"#,
            r#"{"textNote":"a"} "#,
            r#"{"textNote":"a","tags":["x"]}"#,
            r#"{"tags":[],"text":"a"}"#,
            r#"{"textNote":"a"b"}"#,
            r#"{"textNote":"bad \x escape"}"#,
            r#"{"textNote":"short \u12 hex"}"#,
            r#"{"textNote":"ends in slash\"}"#,
            "{\"textNote\":\"raw\nnewline\"}",
            "{\"textNote\":\"raw\ttab\"}",
        ] {
            assert!(!post("/v1/content/saveNote", body), "{body:?}");
        }
        let big = format!(r#"{{"textNote":"{}"}}"#, "a".repeat(NOTE_BYTES + 1));
        assert!(!post("/v1/content/saveNote", &big));
        let edge = format!(r#"{{"textNote":"{}"}}"#, "a".repeat(NOTE_BYTES));
        assert!(post("/v1/content/saveNote", &edge));
        assert!(!request(
            "/v1/content/saveNote",
            CredentialUse::Put,
            Some(r#"{"textNote":"a"}"#),
            JSON
        ));
    }

    #[test]
    fn write_bodies_are_exact() {
        let read_later = format!("/v1/rss/items/{ITEM}/readLater");
        for body in [
            "",
            "{}",
            r#"{"saved":"true"}"#,
            r#"{"saved":true,"extra":1}"#,
            r#"{ "saved": true }"#,
            r#"{"saved":1}"#,
        ] {
            assert!(!post(&read_later, body), "{body}");
        }
        for body in [
            "[]",
            r#"{"subscriptionId":""}"#,
            r#"{"subscriptionId":"a/b"}"#,
            r#"{"subscriptionId":"AbCdEfGh12","x":1}"#,
            r#"{"subscriptionId":"AbCdEfGh12\"}"#,
            r#"{"subscriptionId":null}"#,
        ] {
            assert!(!post("/v1/rss/markAllRead", body), "{body}");
        }
        for body in ["x", r#"{"a":1}"#, "null"] {
            assert!(!post(&format!("/v1/rss/items/{ITEM}/read"), body), "{body}");
        }
    }

    #[test]
    fn the_key_goes_to_the_one_origin_and_nowhere_else() {
        let route = "/v1/rss/subscriptions";
        let credential = Credential::bearer("webbites");
        let other = |app: &str, credential: &Credential, url: &str, server: Option<&str>| {
            allowed_request_with_server(
                app,
                credential,
                url,
                CredentialUse::Fetch,
                None,
                None,
                server,
            )
        };
        assert!(other(
            "webbites",
            &credential,
            &format!("{SERVER}{route}"),
            Some(SERVER)
        ));
        assert!(other(
            "webbites",
            &credential,
            &format!("{SERVER}:443{route}"),
            Some(SERVER)
        ));
        for url in [
            "https://api.webbites.io.evil.example/v1/rss/subscriptions",
            "https://evil.example/v1/rss/subscriptions",
            "https://webbites.io/v1/rss/subscriptions",
            "https://www.webbites.io/v1/rss/subscriptions",
            "https://api.webbites.io:8443/v1/rss/subscriptions",
            "https://api.webbites.io@evil.example/v1/rss/subscriptions",
            "https://evil.example@api.webbites.io/v1/rss/subscriptions",
            "http://api.webbites.io/v1/rss/subscriptions",
            "https://api.webbites.io/../v1/rss/subscriptions",
            "https://api.webbites.io/v1/%2e%2e/v1/rss/subscriptions",
            "https://api.webbites.io\\@evil.example/v1/rss/subscriptions",
            "https://api.webbites.io/v1/rss/subscriptions\n",
        ] {
            assert!(!other("webbites", &credential, url, Some(SERVER)), "{url}");
        }
        let url = format!("{SERVER}{route}");
        // Another app, another name or another header convention never matches.
        assert!(!other("readeck", &credential, &url, Some(SERVER)));
        assert!(!other("rss-miniflux", &credential, &url, Some(SERVER)));
        assert!(!other(
            "webbites",
            &Credential::bearer("readeck"),
            &url,
            Some(SERVER)
        ));
        assert!(!other(
            "webbites",
            &Credential::basic("webbites"),
            &url,
            Some(SERVER)
        ));
        assert!(!other(
            "webbites",
            &Credential::in_header("webbites", "X-Auth-Token"),
            &url,
            Some(SERVER)
        ));
        // A key bound to a different server is not a WebBites key.
        for server in [
            "https://evil.example",
            "https://api.webbites.io/base",
            "https://api.webbites.io:8443",
            "https://webbites.io",
        ] {
            assert!(
                !other("webbites", &credential, &url, Some(server)),
                "{server}"
            );
        }
        assert!(other(
            "webbites",
            &credential,
            &url,
            Some("https://api.webbites.io/")
        ));
        // With no server binding the key resolves nowhere.
        assert!(!other("webbites", &credential, &url, None));
        assert!(!allowed_request(
            "webbites",
            &credential,
            &url,
            CredentialUse::Fetch,
            None,
            None
        ));
        assert!(!crate::credentials::allowed(
            "webbites",
            &credential,
            &url,
            CredentialUse::Fetch
        ));
    }

    #[test]
    fn the_account_is_stored_and_found_as_one_server_bound_record() {
        use kobo_protocol::{DeviceRequest, DeviceResult, SecretValue};
        let root = std::env::temp_dir().join(format!(
            "webbites-account-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let save = |app: &str, server: &str| {
            crate::credentials::handle_install(
                &root,
                app,
                &DeviceRequest::SetServerSecret {
                    name: "webbites".into(),
                    server: server.into(),
                    value: SecretValue::new("wb_live_fixture".to_owned()),
                },
            )
        };
        let check = |app: &str| {
            crate::credentials::handle_check(
                &root,
                app,
                &DeviceRequest::CheckSecrets {
                    names: vec!["webbites".into()],
                },
            )
        };
        assert_eq!(
            check("webbites"),
            Some(DeviceResult::Secrets { present: vec![] })
        );
        assert_eq!(save("webbites", SERVER), Some(DeviceResult::Done));
        assert_eq!(
            check("webbites"),
            Some(DeviceResult::Secrets {
                present: vec!["webbites".into()]
            })
        );
        // Another app can neither store nor ask after this account.
        assert!(matches!(
            save("readeck", SERVER),
            Some(DeviceResult::Denied(_))
        ));
        assert!(matches!(check("readeck"), Some(DeviceResult::Denied(_))));
        // Only an https server is a server.
        assert!(matches!(
            save("webbites", "http://api.webbites.io"),
            Some(DeviceResult::Failed(_))
        ));
        let record = servers::decode(
            &std::fs::read_to_string(root.join("apps/webbites/servers/webbites")).unwrap(),
        )
        .unwrap();
        assert_eq!(record.server, SERVER);
        std::fs::remove_dir_all(root).unwrap();
    }
}
