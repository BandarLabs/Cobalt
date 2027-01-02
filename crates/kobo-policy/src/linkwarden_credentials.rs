//! Linkwarden requests bound to an owner-entered HTTPS server and access token.
//! Read-only: no unbound token, no write of any kind, no account or admin routes.
use kobo_protocol::{Credential, CredentialUse, SecretHeader};

pub(super) fn allowed(
    credential: &Credential,
    server: &str,
    url: &str,
    usage: CredentialUse,
    body: Option<&str>,
    content_type: Option<&str>,
) -> bool {
    if credential.secret != "linkwarden"
        || credential.header != SecretHeader::Bearer
        || url.contains('#')
        || url.chars().any(char::is_control)
        || !super::servers::contains(server, url)
    {
        return false;
    }
    let (Ok(base), Ok(target)) = (kobo_net::parse_server(server), kobo_net::parse_server(url))
    else {
        return false;
    };
    let Some(route) = target.path.strip_prefix(base.path.trim_end_matches('/')) else {
        return false;
    };
    match usage {
        CredentialUse::Fetch => body.is_none() && content_type.is_none() && read_route(route),
        _ => false,
    }
}

fn link_id(id: &str) -> bool {
    (1..=10).contains(&id.len())
        && !id.starts_with('0')
        && id.bytes().all(|byte| byte.is_ascii_digit())
}

fn read_route(route: &str) -> bool {
    // A link's readable copy, as the app asks for it.
    if route
        .strip_prefix("/api/v1/archives/")
        .and_then(|rest| rest.strip_suffix("?format=3"))
        .is_some_and(link_id)
    {
        return true;
    }
    search_route(route)
}

// Only the app's bounded search format: `?sort=0`, an optional numeric cursor,
// then an optional single encoded query. Escaped characters belong to one query
// value, never to a route or parameter name.
fn search_route(route: &str) -> bool {
    let Some(rest) = route.strip_prefix("/api/v1/search?sort=0") else {
        return false;
    };
    let (cursor, query) = match rest.strip_prefix("&cursor=") {
        Some(after) => match after.split_once("&searchQueryString=") {
            Some((cursor, query)) => (Some(cursor), Some(query)),
            None => (Some(after), None),
        },
        None => (None, rest.strip_prefix("&searchQueryString=")),
    };
    if cursor.is_some_and(|cursor| !link_id(cursor)) {
        return false;
    }
    match query {
        Some(query) => query_value(query),
        None => cursor.is_some() || rest.is_empty(),
    }
}

fn query_value(query: &str) -> bool {
    if query.is_empty() || query.len() > 768 {
        return false;
    }
    let unreserved =
        |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
    let hex = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    };
    let mut decoded = Vec::new();
    let mut bytes = query.bytes();
    while let Some(byte) = bytes.next() {
        if unreserved(byte) {
            decoded.push(byte);
        } else if byte == b'%' {
            let Some(high) = bytes.next().and_then(hex) else {
                return false;
            };
            let Some(low) = bytes.next().and_then(hex) else {
                return false;
            };
            let value = high * 16 + low;
            if unreserved(value) {
                return false;
            }
            decoded.push(value);
        } else {
            return false;
        }
    }
    std::str::from_utf8(&decoded).is_ok_and(|query| {
        query.len() <= 256
            && !query.is_empty()
            && query.trim() == query
            && !query.chars().any(char::is_control)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credentials::{allowed_request_with_server, servers};
    const SERVER: &str = "https://read.example:8443/library";
    const ARTICLE: &str = "/api/v1/archives/4242?format=3";
    const BOOKMARK: &str = "/api/v1/links/4242";
    fn request(route: &str, usage: CredentialUse, body: Option<&str>, mime: Option<&str>) -> bool {
        allowed_request_with_server(
            "linkwarden",
            &Credential::bearer("linkwarden"),
            &format!("{SERVER}{route}"),
            usage,
            body,
            mime,
            Some(SERVER),
        )
    }
    #[test]
    fn linkwarden_account_is_explicit_and_server_bound() {
        assert!(servers::may_set("linkwarden", "linkwarden"));
        assert!(!servers::may_set("other", "linkwarden"));
        assert!(!servers::may_set("linkwarden", "other"));
        assert!(request(ARTICLE, CredentialUse::Fetch, None, None));
        for (app, credential, server, url) in [
            (
                "other",
                Credential::bearer("linkwarden"),
                Some(SERVER),
                format!("{SERVER}{ARTICLE}"),
            ),
            (
                "linkwarden",
                Credential::bearer("other"),
                Some(SERVER),
                format!("{SERVER}{ARTICLE}"),
            ),
            (
                "linkwarden",
                Credential::basic("linkwarden"),
                Some(SERVER),
                format!("{SERVER}{ARTICLE}"),
            ),
            (
                "linkwarden",
                Credential::bearer("linkwarden"),
                None,
                format!("{SERVER}{ARTICLE}"),
            ),
            (
                "linkwarden",
                Credential::bearer("linkwarden"),
                Some(SERVER),
                format!("https://other.example:8443/library{ARTICLE}"),
            ),
            (
                "linkwarden",
                Credential::bearer("linkwarden"),
                Some(SERVER),
                format!("https://read.example/library{ARTICLE}"),
            ),
            (
                "linkwarden",
                Credential::bearer("linkwarden"),
                Some(SERVER),
                format!("https://read.example:8443/library-other{ARTICLE}"),
            ),
            (
                "linkwarden",
                Credential::bearer("linkwarden"),
                Some(SERVER),
                format!("{SERVER}/../library{ARTICLE}"),
            ),
            (
                "linkwarden",
                Credential::bearer("linkwarden"),
                Some(SERVER),
                format!("{SERVER}/%2e%2e/library{ARTICLE}"),
            ),
            (
                "linkwarden",
                Credential::bearer("linkwarden"),
                Some(SERVER),
                format!("{SERVER}{ARTICLE}#fragment"),
            ),
        ] {
            assert!(
                !allowed_request_with_server(
                    app,
                    &credential,
                    &url,
                    CredentialUse::Fetch,
                    None,
                    None,
                    server
                ),
                "{url}"
            );
        }
    }
    #[test]
    fn only_reviewed_reads_are_permitted() {
        for usage in [
            CredentialUse::Patch,
            CredentialUse::Post,
            CredentialUse::Put,
        ] {
            for route in [ARTICLE, BOOKMARK, "/api/v1/search?sort=0"] {
                assert!(!request(route, usage, Some("{}"), Some("application/json")));
                assert!(!request(route, usage, None, None));
            }
        }
        for route in [
            "/api/v1/search?sort=0",
            "/api/v1/search?sort=0&cursor=51",
            "/api/v1/archives/12?format=3",
            "/api/v1/archives/1234567890?format=3",
        ] {
            assert!(request(route, CredentialUse::Fetch, None, None), "{route}");
        }
        for route in [
            "/api/v1/users",
            "/api/v1/tokens",
            "/api/v1/links",
            "/api/v1/links/12",
            "/api/v1/search",
            "/api/v1/search?sort=1",
            "/api/v1/search?sort=0&collectionId=3",
            "/api/v1/search?sort=0&cursor=",
            "/api/v1/search?sort=0&cursor=01",
            "/api/v1/search?sort=0&cursor=-1",
            "/api/v1/search?sort=0&cursor=12345678901",
            "/api/v1/search?sort=0&cursor=5&extra=1",
            "/api/v1/archives/12",
            "/api/v1/archives/12?format=2",
            "/api/v1/archives/12?format=3&extra=1",
            "/api/v1/archives/012?format=3",
            "/api/v1/archives/abc?format=3",
            "/api/v1/archives/12345678901?format=3",
            "/api/v1/archives/12/?format=3",
        ] {
            assert!(!request(route, CredentialUse::Fetch, None, None), "{route}");
        }
        assert!(!request(ARTICLE, CredentialUse::Fetch, Some("body"), None));
    }
    #[test]
    fn account_record_lives_under_preserved_secrets_and_replacement_is_atomic() {
        let root = std::env::temp_dir().join(format!(
            "linkwarden-account-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let secrets = root.join("secrets");
        servers::install(
            &secrets,
            "linkwarden",
            "linkwarden",
            SERVER,
            "fixture-token",
        )
        .unwrap();
        let path = secrets.join("apps/linkwarden/servers/linkwarden");
        let initial = std::fs::read(&path).unwrap();
        assert!(servers::install(
            &secrets,
            "linkwarden",
            "linkwarden",
            "http://bad.example",
            "replacement"
        )
        .is_err());
        assert_eq!(std::fs::read(&path).unwrap(), initial);
        // The update transaction moves the secrets directory, not individual records.
        let next = root.join("next");
        std::fs::create_dir(&next).unwrap();
        std::fs::rename(&secrets, next.join("secrets")).unwrap();
        let preserved =
            std::fs::read_to_string(next.join("secrets/apps/linkwarden/servers/linkwarden"))
                .unwrap();
        let record = servers::decode(&preserved).unwrap();
        assert_eq!(record.server, SERVER);
        assert_eq!(record.value, "fixture-token");
        let replacement = "https://second.example";
        servers::install(
            &next.join("secrets"),
            "linkwarden",
            "linkwarden",
            replacement,
            "second-token",
        )
        .unwrap();
        let current =
            std::fs::read_to_string(next.join("secrets/apps/linkwarden/servers/linkwarden"))
                .unwrap();
        let record = servers::decode(&current).unwrap();
        assert!(!allowed(
            &Credential::bearer("linkwarden"),
            &record.server,
            &format!("{SERVER}{ARTICLE}"),
            CredentialUse::Fetch,
            None,
            None
        ));
        assert!(allowed(
            &Credential::bearer("linkwarden"),
            &record.server,
            &format!("{replacement}{ARTICLE}"),
            CredentialUse::Fetch,
            None,
            None
        ));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn search_accepts_one_bounded_encoded_value_not_extra_parameters() {
        for prefix in [
            "/api/v1/search?sort=0&searchQueryString=",
            "/api/v1/search?sort=0&cursor=50&searchQueryString=",
        ] {
            for query in ["rust", "caf%C3%A9", "foo%20bar", "foo%26limit%3D100", "%2F"] {
                assert!(request(
                    &format!("{prefix}{query}"),
                    CredentialUse::Fetch,
                    None,
                    None
                ));
            }
            for query in [
                "",
                "%",
                "%FF",
                "%00",
                "%0A",
                "%41",
                "a&limit=100",
                "a#fragment",
                "%20a",
                "a%20",
            ] {
                assert!(
                    !request(
                        &format!("{prefix}{query}"),
                        CredentialUse::Fetch,
                        None,
                        None
                    ),
                    "{prefix}{query}"
                );
            }
            assert!(!request(
                &format!("{prefix}{}", "a".repeat(257)),
                CredentialUse::Fetch,
                None,
                None
            ));
        }
    }
}
