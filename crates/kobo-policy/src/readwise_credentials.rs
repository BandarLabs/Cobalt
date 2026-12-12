//! Readwise Reader requests on its one public origin.
//!
//! Readwise sends a token as `Authorization: Token …`, so the value the owner
//! enters is the whole header value, and the header name is fixed here. Only
//! the two lists the panel reads and the one move between Reader's places are
//! permitted: no save, no delete, no account route.
use kobo_protocol::{Credential, CredentialUse, SecretHeader};

const HOST: &str = "readwise.io";
const HEADER: &str = "Authorization";

pub(super) fn allowed(
    credential: &Credential,
    url: &str,
    usage: CredentialUse,
    body: Option<&str>,
    content_type: Option<&str>,
) -> bool {
    if credential.secret != "readwise"
        || credential.header != SecretHeader::Named(HEADER.to_owned())
        || url.contains('#')
        || url.chars().any(char::is_control)
        || !kobo_net::has_origin(url, HOST, 443)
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
        CredentialUse::Patch => {
            content_type == Some("application/json")
                && update_route(&target.path)
                && body.is_some_and(location_body)
        }
        _ => false,
    }
}

/// The documents in one of Reader's places, and the highlights beside them.
fn read_route(path: &str) -> bool {
    if path == "/api/v2/highlights/?page_size=30" {
        return true;
    }
    let Some(rest) = path.strip_prefix("/api/v3/list/?location=") else {
        return false;
    };
    match rest.split_once("&limit=50&withHtmlContent=true") {
        Some((place, "")) => matches!(place, "new" | "later" | "shortlist" | "archive"),
        _ => false,
    }
}

/// One document, moved to another of Reader's places.
fn update_route(path: &str) -> bool {
    path.strip_prefix("/api/v3/update/")
        .and_then(|rest| rest.strip_suffix('/'))
        .is_some_and(document_id)
}

fn document_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn location_body(body: &str) -> bool {
    matches!(
        body,
        r#"{"location":"new"}"#
            | r#"{"location":"later"}"#
            | r#"{"location":"shortlist"}"#
            | r#"{"location":"archive"}"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credentials::allowed_request;

    const LIST: &str =
        "https://readwise.io/api/v3/list/?location=later&limit=50&withHtmlContent=true";
    const HIGHLIGHTS: &str = "https://readwise.io/api/v2/highlights/?page_size=30";
    const UPDATE: &str = "https://readwise.io/api/v3/update/01a1b2c3-d4e5-6f70-8192-a3b4c5d6e7f8/";

    fn token() -> Credential {
        Credential::in_header("readwise", HEADER)
    }

    fn request(url: &str, usage: CredentialUse, body: Option<&str>, mime: Option<&str>) -> bool {
        allowed_request("readlater", &token(), url, usage, body, mime)
    }

    #[test]
    fn readwise_account_is_explicit_and_origin_bound() {
        assert!(crate::credentials::may_set("readlater", "readwise"));
        assert!(!crate::credentials::may_set("other", "readwise"));
        assert!(!crate::credentials::may_set("readlater", "other"));
        assert!(request(LIST, CredentialUse::Fetch, None, None));
        assert!(request(HIGHLIGHTS, CredentialUse::Fetch, None, None));
        for (app, credential, url) in [
            ("other", token(), LIST.to_owned()),
            (
                "readlater",
                Credential::bearer("readwise"),
                LIST.to_owned(),
            ),
            (
                "readlater",
                Credential::in_header("other", HEADER),
                LIST.to_owned(),
            ),
            (
                "readlater",
                token(),
                "https://readwise.io.evil.example/api/v3/list/?location=later&limit=50&withHtmlContent=true".to_owned(),
            ),
            (
                "readlater",
                token(),
                "http://readwise.io/api/v3/list/?location=later&limit=50&withHtmlContent=true".to_owned(),
            ),
            (
                "readlater",
                token(),
                format!("{LIST}#fragment"),
            ),
        ] {
            assert!(
                !allowed_request(app, &credential, &url, CredentialUse::Fetch, None, None),
                "{url}"
            );
        }
    }

    #[test]
    fn only_the_two_lists_and_one_move_are_permitted() {
        for place in ["new", "later", "shortlist", "archive"] {
            assert!(request(
                &format!("https://readwise.io/api/v3/list/?location={place}&limit=50&withHtmlContent=true"),
                CredentialUse::Fetch,
                None,
                None
            ));
        }
        for url in [
            "https://readwise.io/api/v3/list/?location=feed&limit=50&withHtmlContent=true",
            "https://readwise.io/api/v3/list/?location=later&limit=100&withHtmlContent=true",
            "https://readwise.io/api/v3/list/?location=later&limit=50",
            "https://readwise.io/api/v2/highlights/?page_size=100",
            "https://readwise.io/api/v2/auth/",
            "https://readwise.io/api/v3/save/",
            "https://readwise.io/api/v2/books/",
            UPDATE,
        ] {
            assert!(!request(url, CredentialUse::Fetch, None, None), "{url}");
        }
        for body in [
            r#"{"location":"later"}"#,
            r#"{"location":"shortlist"}"#,
            r#"{"location":"archive"}"#,
            r#"{"location":"new"}"#,
        ] {
            assert!(request(
                UPDATE,
                CredentialUse::Patch,
                Some(body),
                Some("application/json")
            ));
        }
        for (body, mime) in [
            (Some(r#"{"location":"feed"}"#), Some("application/json")),
            (
                Some(r#"{"location":"later","title":"x"}"#),
                Some("application/json"),
            ),
            (Some(r#"{"location":"later"}"#), Some("text/plain")),
            (None, None),
        ] {
            assert!(
                !request(UPDATE, CredentialUse::Patch, body, mime),
                "{body:?}"
            );
        }
        for usage in [CredentialUse::Post, CredentialUse::Put] {
            assert!(!request(
                UPDATE,
                usage,
                Some("{}"),
                Some("application/json")
            ));
            assert!(!request(LIST, usage, None, None));
        }
        for url in [
            "https://readwise.io/api/v3/update//",
            "https://readwise.io/api/v3/update/-abc/",
            "https://readwise.io/api/v3/update/abc",
            "https://readwise.io/api/v3/update/abc/extra/",
            "https://readwise.io/api/v3/update/01234567890123456789012345678901234567890123456789012345678901234/",
        ] {
            assert!(
                !request(url, CredentialUse::Patch, Some(r#"{"location":"later"}"#), Some("application/json")),
                "{url}"
            );
        }
    }
}
