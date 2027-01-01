//! What came back from a fetch, and what to tell the reader when nothing did.
//!
//! Prefer the final response headers. Only legacy body-only replies and
//! responses with no declared type or sniffing restriction need detection.

/// The most of a page that is read, where the runtime sends that much. The
/// longest articles of an encyclopaedia are three megabytes, and whoever wants
/// to read one has nothing from being told that it is long.
pub const MAX_PAGE_BYTES: u32 = 16 * 1024 * 1024;

/// Sent as `Accept`. Only what this browser can set as pages.
pub const ACCEPT: &str = "text/html,application/xhtml+xml,text/plain;q=0.9";

/// What a response body turned out to be.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// HTML or XHTML: parsed and paged.
    Html,
    /// Text with no markup: shown as it is, line by line.
    Plain,
    /// Something this browser cannot show, named for the reader.
    Unsupported(&'static str),
}

/// A combined field can have a second type after the first type's
/// parameters. Commas in a quoted parameter belong to its value.
fn single_value(value: &str) -> bool {
    let mut quoted = false;
    let mut bytes = value.bytes();
    while let Some(byte) = bytes.next() {
        match byte {
            b',' if !quoted => return false,
            b'"' => quoted = !quoted,
            b'\\' if quoted => {
                bytes.next();
            }
            _ => {}
        }
    }
    !quoted
}

/// A declared response type takes precedence over its bytes. A missing
/// type permits inspection only when the server has not opted out.
#[must_use]
pub fn declared(headers: &[(String, String)]) -> Option<Kind> {
    let mut kind = None;
    let mut nosniff = false;
    for (name, value) in headers {
        let token = value.split(';').next().unwrap_or_default().trim();
        if name.eq_ignore_ascii_case("Content-Disposition") {
            if !token.eq_ignore_ascii_case("inline") || !single_value(value) {
                return Some(Kind::Unsupported("a download"));
            }
        } else if name.eq_ignore_ascii_case("X-Content-Type-Options") {
            nosniff |= token
                .split(',')
                .any(|s| s.trim().eq_ignore_ascii_case("nosniff"));
        } else if name.eq_ignore_ascii_case("Content-Type") {
            if !single_value(value) {
                return Some(Kind::Unsupported("a file with conflicting types"));
            }
            let ty = token.to_ascii_lowercase();
            let found = match ty.as_str() {
                "text/html" | "application/xhtml+xml" => Kind::Html,
                "application/json" | "application/xml" | "application/javascript" => Kind::Plain,
                _ if ty.starts_with("text/") || ty.ends_with("+json") || ty.ends_with("+xml") => {
                    Kind::Plain
                }
                _ => Kind::Unsupported("a file of another type"),
            };
            if kind.is_some_and(|before| before != found) {
                return Some(Kind::Unsupported("a file with conflicting types"));
            }
            kind = Some(found);
        }
    }
    kind.or(nosniff.then_some(Kind::Plain))
}

/// The elements a page may begin with. Pages leave out everything above the
/// first one they need, so any of them can be the start of a file.
const TAGS: &str = " a abbr address article aside audio b base big blockquote body br button \
    canvas center code dd del details dialog div dl dt em fieldset figure font footer form \
    frameset h1 h2 h3 h4 h5 h6 head header hgroup hr html i iframe img input ins label li link \
    main marquee math menu meta nav noscript object ol p picture pre s script search section \
    select small span strong style sub sup svg table template textarea time title tt u ul var \
    video ";

/// Whether lower case text begins with the tag of an element there is. What
/// follows the name matters: a text may well begin with `<mathematical ...>`.
fn opens_a_tag(text: &[u8]) -> bool {
    let Some(text) = text.strip_prefix(b"<") else {
        return false;
    };
    let name: &[u8] = text
        .split(|byte| !byte.is_ascii_alphanumeric())
        .next()
        .unwrap_or_default();
    let ends = text
        .get(name.len())
        .is_some_and(|byte| byte.is_ascii_whitespace() || matches!(byte, b'>' | b'/'));
    let known = std::str::from_utf8(name).is_ok_and(|name| TAGS.split(' ').any(|tag| tag == name));
    ends && !name.is_empty() && known
}

/// Reads the kind of a response from its first bytes.
#[must_use]
pub fn sniff(body: &[u8]) -> Kind {
    const MAGIC: &[(&[u8], &str)] = &[
        (b"%PDF-", "a PDF"),
        (b"\x89PNG", "an image"),
        (b"\xFF\xD8\xFF", "an image"),
        (b"GIF8", "an image"),
        (b"RIFF", "a media file"),
        (b"PK\x03\x04", "a ZIP archive, or a document inside one"),
        (b"\x1F\x8B", "a compressed file"),
        (b"ID3", "an audio file"),
        (b"OggS", "a media file"),
        (b"\x00\x00\x00", "a media file"),
    ];
    let body = body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(body);
    for (magic, name) in MAGIC {
        if body.starts_with(magic) {
            return Kind::Unsupported(name);
        }
    }
    let head = &body[..body.len().min(1024)];
    if head.contains(&0) {
        return Kind::Unsupported("a binary file");
    }
    let start = head
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .map_or(&[][..], |at| &head[at..]);
    let lower: Vec<u8> = start.iter().take(512).map(u8::to_ascii_lowercase).collect();
    let markup = ["<!doctype html", "<!--", "<?xml"];
    if markup.iter().any(|tag| lower.starts_with(tag.as_bytes())) || opens_a_tag(&lower) {
        return Kind::Html;
    }
    if lower
        .windows(5)
        .any(|window| window == b"<html" || window == b"<body")
    {
        return Kind::Html;
    }
    // Everything else, JSON included, reads as text.
    Kind::Plain
}

/// Why a page did not arrive, in the reader's terms.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Offline,
    Unreachable,
    TimedOut,
    NotFound,
    TooLarge,
    Denied,
    Refused,
    Busy { retry_after_seconds: u32 },
}

impl Failure {
    /// A heading and a sentence for the error screen.
    #[must_use]
    pub fn explain(self) -> (&'static str, String) {
        match self {
            Self::Offline => (
                "No Wi-Fi",
                "The reader is not connected. Join a network and try again.".into(),
            ),
            Self::Unreachable => (
                "The site did not answer",
                "The address may be wrong, or the site may be down. The reader's own connection is working.".into(),
            ),
            Self::TimedOut => (
                "The site took too long",
                "It may be slow or busy. Trying again often works.".into(),
            ),
            Self::NotFound => (
                "Page not found",
                "The site answered, but there is no page at this address.".into(),
            ),
            Self::TooLarge => (
                "Page too large",
                "This page is larger than the browser will read.".into(),
            ),
            Self::Denied => (
                "Browse cannot use the network",
                "Network access for Browse is turned off in Settings.".into(),
            ),
            Self::Refused => (
                "The site refused access",
                "The site may require sign-in or a browser check.".into(),
            ),
            Self::Busy { retry_after_seconds } => (
                "The site asked to wait",
                format!("It will answer again in about {}.", wait(retry_after_seconds)),
            ),
        }
    }

    /// Whether a Retry button could help.
    #[must_use]
    pub const fn worth_retrying(self) -> bool {
        matches!(
            self,
            Self::Offline | Self::Unreachable | Self::TimedOut | Self::Busy { .. }
        )
    }
}

fn wait(seconds: u32) -> String {
    match seconds {
        0..=1 => "a second".into(),
        2..=59 => format!("{seconds} seconds"),
        60 => "a minute".into(),
        _ => format!("{} minutes", seconds.div_ceil(60)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_headers_decide_whether_a_page_can_be_markup() {
        let header = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        let html = header("content-type", "TEXT/HTML; charset=utf-8");
        let text = header("Content-Type", "text/plain");
        let no = header("X-Content-Type-Options", "noSniff");
        let file = header("Content-Disposition", "Attachment; filename=readme");
        assert_eq!(declared(&[]), None);
        assert_eq!(declared(std::slice::from_ref(&no)), Some(Kind::Plain));
        assert_eq!(declared(&[html.clone(), no]), Some(Kind::Html));
        assert_eq!(declared(std::slice::from_ref(&text)), Some(Kind::Plain));
        assert!(matches!(
            declared(&[text, html.clone()]),
            Some(Kind::Unsupported(_))
        ));
        assert!(matches!(
            declared(&[html, file]),
            Some(Kind::Unsupported(_))
        ));
        assert!(matches!(
            declared(&[header("Content-Type", "application/octet-stream")]),
            Some(Kind::Unsupported(_))
        ));
    }

    #[test]
    fn type_parameters_keep_quoted_commas_but_not_a_second_type() {
        let kind = |v: &str| declared(&[("Content-Type".into(), v.into())]);
        for value in [
            "text/html; charset=utf-8, text/plain",
            r#"text/html; x="a,b", text/plain"#,
            r#"text/html; x="unfinished"#,
        ] {
            assert!(matches!(kind(value), Some(Kind::Unsupported(_))), "{value}");
        }
        assert_eq!(kind(r#"text/html; x="a\",b""#), Some(Kind::Html));
        assert_eq!(kind(r#"text/plain; x="a,b""#), Some(Kind::Plain));
    }

    #[test]
    fn markup_is_html_wherever_the_page_starts() {
        for body in [
            &b"<!DOCTYPE html><html><body>hi"[..],
            b"\xEF\xBB\xBF<!doctype html>",
            b"\n\n  <html lang=en>",
            b"<?xml version=\"1.0\"?><html xmlns=\"http://www.w3.org/1999/xhtml\">",
            b"<!-- generated --><html>",
            b"<p>A fragment of a page",
            b"<math display='block'><mi>x</mi></math>",
            b"<BLOCKQUOTE>Given a number</BLOCKQUOTE>",
            b"Server banner\n<html><body>late start",
            b"<button onclick='go()'>Go</button>",
            b"<link rel=stylesheet href=a.css><main>",
            b"<svg viewBox='0 0 9 9'></svg>",
            b"<h2>Second</h2>",
            b"<hr/>",
        ] {
            assert_eq!(
                sniff(body),
                Kind::Html,
                "{:?}",
                String::from_utf8_lossy(body)
            );
        }
    }

    #[test]
    fn text_without_markup_is_plain() {
        assert_eq!(sniff(b"<mathematical expression>"), Kind::Plain);
        assert_eq!(sniff(b"<p.name@example.com> wrote:"), Kind::Plain);
        assert_eq!(sniff(b"<> is not equal to ="), Kind::Plain);
        assert_eq!(sniff(b"RFC 9110\n\nHTTP Semantics"), Kind::Plain);
        assert_eq!(sniff(b"{\"ok\": true}"), Kind::Plain);
        assert_eq!(sniff(b""), Kind::Plain);
    }

    #[test]
    fn files_that_are_not_pages_are_named() {
        assert_eq!(sniff(b"%PDF-1.7\n..."), Kind::Unsupported("a PDF"));
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\n"), Kind::Unsupported("an image"));
        assert_eq!(
            sniff(b"\x1F\x8B\x08\x00"),
            Kind::Unsupported("a compressed file")
        );
        assert_eq!(sniff(b"abc\x00def"), Kind::Unsupported("a binary file"));
    }

    #[test]
    fn every_failure_has_words_and_only_some_retry() {
        let all = [
            Failure::Offline,
            Failure::Unreachable,
            Failure::TimedOut,
            Failure::NotFound,
            Failure::TooLarge,
            Failure::Denied,
            Failure::Refused,
            Failure::Busy {
                retry_after_seconds: 90,
            },
        ];
        for failure in all {
            let (heading, sentence) = failure.explain();
            assert!(
                !heading.is_empty() && sentence.ends_with('.'),
                "{failure:?}"
            );
            assert!(!sentence.contains('\u{2014}'), "{failure:?}");
        }
        assert!(Failure::TimedOut.worth_retrying());
        assert!(!Failure::NotFound.worth_retrying());
        assert!(!Failure::Denied.worth_retrying());
        assert_eq!(
            Failure::Busy {
                retry_after_seconds: 90
            }
            .explain()
            .1,
            "It will answer again in about 2 minutes."
        );
    }
}
