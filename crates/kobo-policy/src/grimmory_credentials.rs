//! Grimmory requests bound to an owner-entered HTTPS server and the 90-day
//! device token its QR sign-in minted. Deliberately no unbound token, no
//! refresh, no administration, and no route or body beyond what the library
//! client uses: browsing, reading an EPUB's bytes, and reporting reading state.
//!
//! The QR sign-in (`/api/v1/auth/device/code` and `/token`) carries no
//! credential, so it is not decided here. The password sign-in sends the
//! account the runtime holds as a Basic credential to `/auth/device/login`
//! and nowhere else.
use kobo_protocol::{Credential, CredentialUse, SecretHeader};

pub(super) fn allowed(
    credential: &Credential,
    server: &str,
    url: &str,
    usage: CredentialUse,
    body: Option<&str>,
    content_type: Option<&str>,
) -> bool {
    // The token reads and reports. The password a sign-in form saved (`user:password`,
    // held by the runtime) opens exactly one route and cannot read anything.
    let login = credential.secret == "grimmory-login" && credential.header == SecretHeader::Basic;
    if !(login || (credential.secret == "grimmory" && credential.header == SecretHeader::Bearer))
        || url.contains('#')
        || url.chars().any(char::is_control)
        || !super::servers::contains(server, url)
    {
        return false;
    }
    let (Ok(base), Ok(target)) = (kobo_net::parse(server), kobo_net::parse(url)) else {
        return false;
    };
    let Some(route) = target.path.strip_prefix(base.path.trim_end_matches('/')) else {
        return false;
    };
    match usage {
        CredentialUse::Fetch => {
            !login && body.is_none() && content_type.is_none() && read_route(route)
        }
        CredentialUse::Post if login => {
            content_type == Some("application/json")
                && route == "/api/v1/auth/device/login"
                && body == Some("{\"clientName\":\"Kobo\"}")
        }
        CredentialUse::Post => {
            content_type == Some("application/json")
                && body.is_some_and(|body| write_route(route, body))
        }
        _ => false,
    }
}

/// A Grimmory id: digits, no sign, no leading zero, at most 12 of them.
fn id(text: &str) -> bool {
    (1..=12).contains(&text.len())
        && text.bytes().all(|b| b.is_ascii_digit())
        && !text.starts_with('0')
}

/// A number written the way the app writes it: no sign, no leading zero, and
/// no larger than `high`.
fn number(text: &str, high: u32) -> bool {
    text.parse::<u32>()
        .is_ok_and(|n| n <= high && n.to_string() == text)
}

fn read_route(route: &str) -> bool {
    if matches!(
        route,
        "/api/v1/users/me"
            | "/api/v1/libraries"
            | "/api/v1/shelves"
            | "/api/v1/app/books/continue-reading?limit=12"
            | "/api/v1/app/books/recently-added?limit=12"
    ) {
        return true;
    }
    if let Some(query) = route.strip_prefix("/api/v1/books/page?") {
        return page_query(query);
    }
    if let Some(rest) = route.strip_prefix("/api/v1/books/") {
        return match rest.split_once('/') {
            Some((book, "content?bookType=EPUB")) => id(book),
            Some(_) => false,
            None => rest
                .strip_suffix("?withDescription=true")
                .map_or_else(|| id(rest), id),
        };
    }
    if let Some(rest) = route.strip_prefix("/api/v1/cbx/") {
        return comic_route(rest);
    }
    if let Some(book) = route
        .strip_prefix("/api/v1/media/book/")
        .and_then(|rest| rest.strip_suffix("/thumbnail"))
    {
        return id(book);
    }
    route
        .strip_prefix("/api/v1/shelves/")
        .and_then(|rest| rest.strip_suffix("/books"))
        .is_some_and(id)
}

/// A comic read in pieces: `ID/comic?quality=Q` for how it is cut, and
/// `ID/comic/parts/N?quality=Q` for one piece. The quality is one of the four
/// the server offers, and a piece is a whole number under a thousand.
fn comic_route(rest: &str) -> bool {
    let Some((book, rest)) = rest.split_once('/') else {
        return false;
    };
    let quality = |text: &str| {
        text.strip_prefix("quality=")
            .is_some_and(|q| matches!(q, "high" | "balanced" | "small" | "tiny"))
    };
    if !id(book) {
        return false;
    }
    if let Some(query) = rest.strip_prefix("comic?") {
        return quality(query);
    }
    rest.strip_prefix("comic/parts/")
        .and_then(|part| part.split_once('?'))
        .is_some_and(|(index, query)| number(index, 999) && quality(query))
}

/// `page=N&size=S&sort=-addedOn`, then optionally `&facet=library:ID`, then
/// optionally `&query=TEXT`, always in that order.
fn page_query(query: &str) -> bool {
    let mut parts = query.split('&');
    let (Some(page), Some(size), Some(sort)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let Some(page) = page.strip_prefix("page=") else {
        return false;
    };
    let Some(size) = size.strip_prefix("size=") else {
        return false;
    };
    if !number(page, 100_000) || !(1..=100).contains(&size.parse::<u32>().unwrap_or(0)) {
        return false;
    }
    if !number(size, 100) || sort != "sort=-addedOn" {
        return false;
    }
    let mut rest = parts.next();
    if let Some(library) = rest.and_then(|part| part.strip_prefix("facet=library:")) {
        if !id(library) {
            return false;
        }
        rest = parts.next();
    }
    if let Some(text) = rest.and_then(|part| part.strip_prefix("query=")) {
        if !search_text(text) {
            return false;
        }
        rest = parts.next();
    }
    rest.is_none()
}

// Only the app's bounded, canonical UTF-8 search format: everything outside
// the unreserved set is written `%XX` in capitals, and what it decodes to is
// one query value, never a route or a parameter name.
fn search_text(text: &str) -> bool {
    if text.is_empty() || text.len() > 768 {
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
    let mut bytes = text.bytes();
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
        query.len() <= 256 && query.trim() == query && !query.chars().any(char::is_control)
    })
}

fn write_route(route: &str, body: &str) -> bool {
    match route {
        "/api/v1/books/progress" => progress_body(body),
        "/api/v1/books/status" => status_body(body),
        "/api/v1/books/reset-progress?type=BOOKLORE" => reset_body(body),
        _ => false,
    }
}

/// `{"bookId":12,"fileProgress":{"bookFileId":34,"progressPercent":56.7}}`
fn progress_body(body: &str) -> bool {
    let Some(rest) = body.strip_prefix("{\"bookId\":") else {
        return false;
    };
    let Some((book, rest)) = rest.split_once(",\"fileProgress\":{\"bookFileId\":") else {
        return false;
    };
    let Some((file, rest)) = rest.split_once(",\"progressPercent\":") else {
        return false;
    };
    let Some(percent) = rest.strip_suffix("}}") else {
        return false;
    };
    let (whole, tenth) = percent
        .split_once('.')
        .map_or((percent, None), |(whole, tenth)| (whole, Some(tenth)));
    id(book)
        && id(file)
        && (number(whole, 100))
        && tenth.is_none_or(|t| t.len() == 1 && t.bytes().all(|b| b.is_ascii_digit()))
        && (whole != "100" || tenth.is_none_or(|t| t == "0"))
}

/// `{"bookIds":[12],"status":"READ"}`
fn status_body(body: &str) -> bool {
    let Some(rest) = body.strip_prefix("{\"bookIds\":[") else {
        return false;
    };
    let Some((book, status)) = rest.split_once("],\"status\":\"") else {
        return false;
    };
    id(book)
        && status
            .strip_suffix("\"}")
            .is_some_and(|status| matches!(status, "UNREAD" | "READING" | "READ"))
}

/// `[12]`
fn reset_body(body: &str) -> bool {
    body.strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .is_some_and(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVER: &str = "https://books.example.com";

    fn token() -> Credential {
        Credential::bearer("grimmory")
    }

    fn get(server: &str, path: &str) -> bool {
        allowed(
            &token(),
            server,
            &format!("{server}{path}"),
            CredentialUse::Fetch,
            None,
            None,
        )
    }

    fn post(path: &str, body: &str) -> bool {
        allowed(
            &token(),
            SERVER,
            &format!("{SERVER}{path}"),
            CredentialUse::Post,
            Some(body),
            Some("application/json"),
        )
    }

    #[test]
    fn the_routes_the_library_client_reads_are_allowed() {
        for path in [
            "/api/v1/users/me",
            "/api/v1/libraries",
            "/api/v1/shelves",
            "/api/v1/shelves/7/books",
            "/api/v1/app/books/continue-reading?limit=12",
            "/api/v1/app/books/recently-added?limit=12",
            "/api/v1/books/42",
            "/api/v1/books/42?withDescription=true",
            "/api/v1/books/42/content?bookType=EPUB",
            "/api/v1/media/book/42/thumbnail",
            "/api/v1/cbx/42/comic?quality=tiny",
            "/api/v1/cbx/42/comic/parts/0?quality=balanced",
            "/api/v1/cbx/42/comic/parts/317?quality=high",
            "/api/v1/books/page?page=0&size=20&sort=-addedOn",
            "/api/v1/books/page?page=3&size=20&sort=-addedOn&facet=library:2",
            "/api/v1/books/page?page=0&size=20&sort=-addedOn&query=dune%20messiah",
            "/api/v1/books/page?page=0&size=20&sort=-addedOn&facet=library:2&query=dune",
        ] {
            assert!(get(SERVER, path), "{path}");
        }
    }

    #[test]
    fn only_the_two_home_lists_at_their_one_size_are_allowed() {
        for path in [
            "/api/v1/app/books/continue-reading?limit=500",
            "/api/v1/app/books/continue-reading",
            "/api/v1/app/books/recently-added?limit=12&x=1",
            "/api/v1/app/books/search?q=a",
            "/api/v1/app/books/42/progress",
        ] {
            assert!(!get(SERVER, path), "{path}");
        }
    }

    #[test]
    fn a_base_path_is_kept_and_other_servers_are_refused() {
        let server = "https://example.com/grimmory";
        assert!(get(server, "/api/v1/libraries"));
        assert!(!get(server, "/../api/v1/libraries"));
        assert!(!allowed(
            &token(),
            SERVER,
            "https://evil.example.com/api/v1/libraries",
            CredentialUse::Fetch,
            None,
            None
        ));
        assert!(!allowed(
            &token(),
            "http://books.example.com",
            "http://books.example.com/api/v1/libraries",
            CredentialUse::Fetch,
            None,
            None
        ));
    }

    #[test]
    fn nothing_else_is_readable() {
        for path in [
            "/api/v1/auth/refresh",
            "/api/v1/books/42/content",
            "/api/v1/books/42/content?bookType=PDF",
            "/api/v1/books/42/download",
            "/api/v1/books/42/download-all",
            "/api/v1/books/042",
            "/api/v1/books/abc",
            "/api/v1/books/42?withDescription=false",
            "/api/v1/books/page?page=0&size=500&sort=-addedOn",
            "/api/v1/books/page?page=-1&size=20&sort=-addedOn",
            "/api/v1/books/page?page=00&size=20&sort=-addedOn",
            "/api/v1/books/page?page=0&size=20&sort=title",
            "/api/v1/books/page?page=0&size=20&sort=-addedOn&query=a b",
            "/api/v1/books/page?page=0&size=20&sort=-addedOn&query=%2e%2e",
            "/api/v1/books/page?page=0&size=20&sort=-addedOn&query=a&facet=library:2",
            "/api/v1/books/page?page=0&size=20&sort=-addedOn&extra=1",
            "/api/v1/books/page?page=0&size=20&sort=-addedOn&facet=library:x",
            "/api/v1/media/book/42/cover",
            "/api/v1/cbx/42/pages",
            "/api/v1/cbx/42/comic",
            "/api/v1/cbx/42/comic?quality=best",
            "/api/v1/cbx/42/comic?quality=tiny&x=1",
            "/api/v1/cbx/042/comic?quality=tiny",
            "/api/v1/cbx/42/comic/parts/1000?quality=tiny",
            "/api/v1/cbx/42/comic/parts/01?quality=tiny",
            "/api/v1/cbx/42/comic/parts/-1?quality=tiny",
            "/api/v1/cbx/42/comic/parts/1",
            "/api/v1/shelves/7",
            "/api/v1/shelves/x/books",
            "/api/v1/libraries/3",
            "/api/v1/users",
        ] {
            assert!(!get(SERVER, path), "{path}");
        }
    }

    #[test]
    fn the_token_must_be_the_grimmory_bearer_key() {
        let url = format!("{SERVER}/api/v1/libraries");
        for credential in [Credential::bearer("other"), Credential::basic("grimmory")] {
            assert!(!allowed(
                &credential,
                SERVER,
                &url,
                CredentialUse::Fetch,
                None,
                None
            ));
        }
        assert!(!allowed(
            &token(),
            SERVER,
            &url,
            CredentialUse::Put,
            None,
            None
        ));
    }

    fn login(url: &str, usage: CredentialUse, body: &str, kind: &str) -> bool {
        allowed(
            &Credential::basic("grimmory-login"),
            SERVER,
            &format!("{SERVER}{url}"),
            usage,
            Some(body),
            Some(kind),
        )
    }

    #[test]
    fn the_saved_password_signs_in_and_does_nothing_else() {
        let (route, body) = ("/api/v1/auth/device/login", r#"{"clientName":"Kobo"}"#);
        assert!(login(route, CredentialUse::Post, body, "application/json"));
        for (route, usage, body, kind) in [
            (
                route,
                CredentialUse::Post,
                r#"{"clientName":"Kobo","x":1}"#,
                "application/json",
            ),
            (route, CredentialUse::Post, body, "text/plain"),
            (route, CredentialUse::Put, body, "application/json"),
            (
                "/api/v1/auth/device/code",
                CredentialUse::Post,
                body,
                "application/json",
            ),
            (
                "/api/v1/books/status",
                CredentialUse::Post,
                r#"{"bookIds":[12],"status":"READ"}"#,
                "application/json",
            ),
        ] {
            assert!(!login(route, usage, body, kind), "{route}");
        }
        // Neither a read nor the token can sign in, and the wrong header never opens it.
        assert!(!allowed(
            &Credential::basic("grimmory-login"),
            SERVER,
            &format!("{SERVER}/api/v1/libraries"),
            CredentialUse::Fetch,
            None,
            None
        ));
        assert!(!post(route, body));
        assert!(!allowed(
            &Credential::bearer("grimmory-login"),
            SERVER,
            &format!("{SERVER}{route}"),
            CredentialUse::Post,
            Some(body),
            Some("application/json")
        ));
    }

    #[test]
    fn a_read_cannot_carry_a_body() {
        assert!(!allowed(
            &token(),
            SERVER,
            &format!("{SERVER}/api/v1/libraries"),
            CredentialUse::Fetch,
            Some("{}"),
            Some("application/json")
        ));
    }

    #[test]
    fn reading_state_may_be_reported_and_nothing_else_written() {
        assert!(post(
            "/api/v1/books/progress",
            r#"{"bookId":12,"fileProgress":{"bookFileId":34,"progressPercent":56.7}}"#
        ));
        assert!(post(
            "/api/v1/books/progress",
            r#"{"bookId":12,"fileProgress":{"bookFileId":34,"progressPercent":100}}"#
        ));
        assert!(post(
            "/api/v1/books/status",
            r#"{"bookIds":[12],"status":"READ"}"#
        ));
        assert!(post("/api/v1/books/reset-progress?type=BOOKLORE", "[12]"));
        for (path, body) in [
            ("/api/v1/books/progress", r#"{"bookId":12}"#),
            (
                "/api/v1/books/progress",
                r#"{"bookId":12,"fileProgress":{"bookFileId":34,"progressPercent":100.5}}"#,
            ),
            (
                "/api/v1/books/progress",
                r#"{"bookId":12,"fileProgress":{"bookFileId":34,"progressPercent":101}}"#,
            ),
            (
                "/api/v1/books/progress",
                r#"{"bookId":12,"fileProgress":{"bookFileId":34,"progressPercent":5.55}}"#,
            ),
            (
                "/api/v1/books/progress",
                r#"{"bookId":12,"fileProgress":{"bookFileId":34,"progressPercent":-1}}"#,
            ),
            (
                "/api/v1/books/status",
                r#"{"bookIds":[12],"status":"ABANDONED"}"#,
            ),
            (
                "/api/v1/books/status",
                r#"{"bookIds":[12,13],"status":"READ"}"#,
            ),
            ("/api/v1/books/reset-progress?type=KOBO", "[12]"),
            ("/api/v1/books/reset-progress?type=BOOKLORE", "[12,13]"),
            ("/api/v1/books/reset-progress", "[12]"),
            ("/api/v1/books/shelves", "{}"),
            ("/api/v1/books/42", "{}"),
            ("/api/v1/auth/refresh", r#"{"refreshToken":"x"}"#),
        ] {
            assert!(!post(path, body), "{path} {body}");
        }
        assert!(!allowed(
            &token(),
            SERVER,
            &format!("{SERVER}/api/v1/books/status"),
            CredentialUse::Post,
            Some(r#"{"bookIds":[12],"status":"READ"}"#),
            Some("text/plain")
        ));
    }
}
