//! Audiobookshelf requests bound to an owner-entered HTTPS server and API key.
//! Read-only: no unbound key, no write of any kind, no account or admin routes.
//!
//! The five routes here are the ones an audiobook client needs and no more:
//! the libraries the account can see, the books in one of them, one book's
//! detail (its files and their sizes), one book's cover, and one audio file.
//! Nothing that changes the server is reachable, so a key installed for a
//! reader cannot rename, delete or rescan anything on the owner's shelf.
use kobo_protocol::{Credential, CredentialUse, SecretHeader};

pub(super) fn allowed(
    credential: &Credential,
    server: &str,
    url: &str,
    usage: CredentialUsage,
    body: Option<&str>,
    content_type: Option<&str>,
) -> bool {
    if credential.secret != "audiobookshelf"
        || credential.header != SecretHeader::Bearer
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
        CredentialUsage::Fetch => body.is_none() && content_type.is_none() && read_route(route),
        _ => false,
    }
}

/// The read-only use of a credential. Named here so the signature reads as
/// the one use this module grants, and a caller reaching for a write fails to
/// compile rather than being refused at run time.
pub(super) type CredentialUsage = CredentialUse;

/// An identifier Audiobookshelf gives out: a UUID for a library, a book or a
/// cover request, and a number for a file inside a book.
fn uuid(id: &str) -> bool {
    (8..=64).contains(&id.len())
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
}

/// A file's inode as Audiobookshelf writes it: a number, and as many digits
/// as the filesystem gives it. A card volume, an ext4 array and an NFS export
/// all answer with different widths, and the widest a `u64` inode can be is
/// twenty digits, so the bound is the number's own rather than a guess at a
/// disk's.
fn ino(id: &str) -> bool {
    (1..=20).contains(&id.len())
        && id.bytes().all(|byte| byte.is_ascii_digit())
        && (!id.starts_with('0') || id.len() == 1)
}

fn read_route(route: &str) -> bool {
    let (path, query) = match route.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (route, None),
    };
    // The account's libraries, which is also what a key is proved against.
    if path == "/api/libraries" {
        return query.is_none();
    }
    if let Some(rest) = path.strip_prefix("/api/libraries/") {
        let Some(library) = rest.strip_suffix("/items") else {
            return false;
        };
        return uuid(library) && query.is_some_and(items_query);
    }
    let Some(rest) = path.strip_prefix("/api/items/") else {
        return false;
    };
    let mut parts = rest.split('/');
    let Some(item) = parts.next() else {
        return false;
    };
    if !uuid(item) {
        return false;
    }
    match parts.next() {
        // One book's detail: its files, their sizes and its duration.
        None => query.is_none(),
        // The cover, and the audio itself, which the runtime reads in ranges.
        Some("cover") => query.is_none() && parts.next().is_none(),
        Some("file") => parts.next().is_some_and(ino) && parts.next().is_none() && query.is_none(),
        Some(_) => false,
    }
}

/// The query a page of a library is asked for with.
///
/// Each parameter is from a fixed set with a bounded value, and no parameter
/// may appear twice: what an application can ask the server is a page of
/// books, sorted one of four ways, and nothing else. A query is refused
/// rather than trimmed, because a silently dropped parameter answers a
/// different question than the one that was asked.
fn items_query(query: &str) -> bool {
    if query.is_empty() || query.len() > 128 {
        return false;
    }
    let mut seen: Vec<&str> = Vec::new();
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            return false;
        };
        if seen.contains(&key) {
            return false;
        }
        seen.push(key);
        let ok = match key {
            "limit" => digits(value, 1, 50),
            "page" => digits(value, 0, 9_999),
            "sort" => matches!(value, "addedAt" | "title" | "author" | "duration"),
            "desc" => matches!(value, "0" | "1"),
            "minified" => value == "1",
            _ => false,
        };
        if !ok {
            return false;
        }
    }
    // A page is what the route is for: without a limit the server answers
    // with its own idea of a page, which is not the one the app draws.
    seen.contains(&"limit")
}

fn digits(value: &str, min: u32, max: u32) -> bool {
    (1..=6).contains(&value.len())
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && value
            .parse::<u32>()
            .is_ok_and(|number| (min..=max).contains(&number))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credentials::{allowed_request_with_server, servers};
    const SERVER: &str = "https://shelf.example:8443/abs";
    const LIBRARY: &str = "0b1f9c3e-6d54-4f2a-9a51-2f0e6f5f9c11";
    const ITEM: &str = "9d0e7b62-1c33-4a0e-8f1b-0b7a2c6d4e55";

    fn request(route: &str, usage: CredentialUse, body: Option<&str>, mime: Option<&str>) -> bool {
        allowed_request_with_server(
            "audiobook",
            &Credential::bearer("audiobookshelf"),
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

    #[test]
    fn audiobookshelf_account_is_explicit_and_server_bound() {
        assert!(servers::may_set("audiobook", "audiobookshelf"));
        assert!(!servers::may_set("other", "audiobookshelf"));
        assert!(!servers::may_set("audiobook", "other"));
        for (app, credential, bound, url) in [
            (
                "other",
                Credential::bearer("audiobookshelf"),
                Some(SERVER),
                format!("{SERVER}/api/libraries"),
            ),
            (
                "audiobook",
                Credential::bearer("other"),
                Some(SERVER),
                format!("{SERVER}/api/libraries"),
            ),
            (
                "audiobook",
                Credential::basic("audiobookshelf"),
                Some(SERVER),
                format!("{SERVER}/api/libraries"),
            ),
            (
                "audiobook",
                Credential::bearer("audiobookshelf"),
                None,
                format!("{SERVER}/api/libraries"),
            ),
            (
                "audiobook",
                Credential::bearer("audiobookshelf"),
                Some(SERVER),
                "https://other.example/abs/api/libraries".to_owned(),
            ),
            (
                "audiobook",
                Credential::bearer("audiobookshelf"),
                Some(SERVER),
                format!("{SERVER}/api/libraries#fragment"),
            ),
            (
                "audiobook",
                Credential::bearer("audiobookshelf"),
                Some(SERVER),
                format!("{SERVER}/../api/libraries"),
            ),
            (
                "audiobook",
                Credential::bearer("audiobookshelf"),
                Some(SERVER),
                format!("{SERVER}/api/libraries/../../api/items/x"),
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
                    bound
                ),
                "{app} {url}"
            );
        }
    }

    #[test]
    fn the_library_routes_are_the_only_reads() {
        assert!(get("/api/libraries"));
        assert!(get(&format!(
            "/api/libraries/{LIBRARY}/items?limit=25&page=0&sort=addedAt&desc=1&minified=1"
        )));
        assert!(get(&format!("/api/libraries/{LIBRARY}/items?limit=50")));
        assert!(get(&format!("/api/items/{ITEM}")));
        assert!(get(&format!("/api/items/{ITEM}/cover")));
        assert!(get(&format!("/api/items/{ITEM}/file/12")));
        assert!(get(&format!("/api/items/{ITEM}/file/0")));
    }

    #[test]
    fn a_query_outside_the_page_grammar_is_refused() {
        for query in [
            String::new(),
            "?limit=0".to_owned(),
            "?limit=51".to_owned(),
            "?limit=25&limit=25".to_owned(),
            "?limit=25&filter=series.abc".to_owned(),
            "?limit=25&page=10000".to_owned(),
            "?limit=25&sort=size".to_owned(),
            "?limit=25&desc=2".to_owned(),
            "?limit=25&minified=0".to_owned(),
            "?page=1&sort=title".to_owned(),
            "?limit=25&page=".to_owned(),
            "?limit=25&".to_owned(),
        ] {
            assert!(
                !get(&format!("/api/libraries/{LIBRARY}/items{query}")),
                "{query}"
            );
        }
    }

    #[test]
    fn nothing_that_changes_the_server_is_reachable() {
        for route in [
            format!("/api/items/{ITEM}?expanded=1"),
            format!("/api/items/{ITEM}/cover?raw=1"),
            format!("/api/items/{ITEM}/file/12/download"),
            format!("/api/items/{ITEM}/file/12/../13"),
            format!("/api/items/{ITEM}/media"),
            format!("/api/libraries/{LIBRARY}"),
            format!("/api/libraries/{LIBRARY}/scan"),
            format!("/api/libraries/{LIBRARY}/items?limit=25/../../api/libraries"),
            "/api/me".to_owned(),
            "/api/authorize".to_owned(),
            "/login".to_owned(),
            "/api/api-keys".to_owned(),
            "/api/items/../libraries".to_owned(),
            "/api/items/%2e%2e/libraries".to_owned(),
        ] {
            assert!(!get(&route), "{route}");
        }
        for (usage, body, mime) in [
            (CredentialUse::Post, Some("{}"), Some("application/json")),
            (CredentialUse::Put, Some("{}"), Some("application/json")),
            (CredentialUse::Patch, Some("{}"), Some("application/json")),
        ] {
            assert!(!request(&format!("/api/items/{ITEM}"), usage, body, mime));
            assert!(!request("/api/libraries", usage, body, mime));
        }
        // A read carrying a body is not the read this module granted.
        assert!(!request(
            "/api/libraries",
            CredentialUse::Fetch,
            Some("{}"),
            Some("application/json")
        ));
    }

    #[test]
    fn identifiers_are_the_ones_the_server_gives_out() {
        assert!(uuid(LIBRARY));
        assert!(ino("0"));
        assert!(ino("4294967295"));
        assert!(
            ino("4294967296789"),
            "thirteen digits, as a large volume has"
        );
        assert!(ino("18446744073709551615"), "the widest a u64 inode can be");
        for id in ["", "-abc", "has space", "semi;colon", "..", "%2e%2e"] {
            assert!(!uuid(id), "{id}");
            assert!(!ino(id), "{id}");
        }
        for id in ["01", "184467440737095516151", "1a"] {
            assert!(!ino(id), "{id}");
        }
    }
}
