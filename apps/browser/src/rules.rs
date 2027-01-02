//! What a server has said about its page besides the page: which scripts may
//! run in it, where its forms may go, whom it tells that it was read, and in
//! which letters it is written.
//!
//! A copy that is kept for later has to keep to the same rules, so they are
//! written behind it, in a comment that no page shows. Nobody gains by writing
//! such a comment into a page of their own: rules only ever take away.

/// Those that still count when a page is shown again.
const KEPT: [&str; 4] = [
    "content-security-policy",
    "permissions-policy",
    "referrer-policy",
    TYPE,
];
/// What a server asks to be done now that its page is here. A copy that is shown
/// later must not have it done again, or whoever goes back to a page would lose
/// what its site has kept since.
const ONCE: &str = "clear-site-data";
/// Only for the encoding in it, as Browse sees for itself what a page is.
const TYPE: &str = "content-type";
const MARK: &str = "<!--cobalt-rules ";
/// Longer than this no rules of a site are, and a page is not made much larger
/// by them.
const MOST: usize = 16 * 1024;

pub(crate) type Rules = Vec<(String, String)>;

/// The rules among the headers of an answer.
pub(crate) fn among(headers: &[(String, String)]) -> Rules {
    let counts = |(name, value): &&(String, String)| {
        let name = name.to_ascii_lowercase();
        name == ONCE
            || KEPT.contains(&&*name)
                && (name != TYPE || value.to_ascii_lowercase().contains("charset="))
    };
    headers.iter().filter(counts).cloned().collect()
}
fn lasts(header: &(String, String)) -> bool {
    !header.0.eq_ignore_ascii_case(ONCE)
}
pub(crate) fn without_encoding(rules: &Rules) -> Rules {
    let stays = |h: &&(String, String)| !h.0.eq_ignore_ascii_case(TYPE);
    rules.iter().filter(stays).cloned().collect()
}
/// The type of the page with the encoding that the server names, which counts
/// before what the page says of itself.
pub(crate) fn encoding(rules: &Rules) -> Option<String> {
    let named = rules.iter().rfind(|h| h.0.eq_ignore_ascii_case(TYPE))?;
    let (_, rest) = named.1.split_once(';')?;
    Some(format!("text/html;{rest}"))
}

/// The page with its rules behind it. `None` when they are too long to keep,
/// and then the page must not be kept either.
pub(crate) fn behind(page: impl Into<Vec<u8>>, rules: &Rules) -> Option<Vec<u8>> {
    let mut out = page.into();
    let mut rules = rules.iter().filter(|h| lasts(h)).peekable();
    if rules.peek().is_none() {
        return Some(out);
    }
    let start = out.len();
    out.extend_from_slice(MARK.as_bytes());
    for (name, value) in rules {
        for byte in format!("{name}:{value}\n").bytes() {
            // A comment ends at two dashes, so none is written as it is.
            if byte == b' ' || (byte.is_ascii_graphic() && !matches!(byte, b'-' | b'>' | b'%')) {
                out.push(byte);
            } else {
                out.extend_from_slice(format!("%{byte:02x}").as_bytes());
            }
        }
    }
    out.extend_from_slice(b"-->");
    (out.len() - start <= MOST).then_some(out)
}

/// The rules behind a page that was kept.
pub(crate) fn of_kept(page: &[u8]) -> Rules {
    let tail = &page[page.len().saturating_sub(MOST)..];
    let mark = MARK.as_bytes();
    let Some(inner) = tail.strip_suffix(b"-->") else {
        return Rules::new();
    };
    let Some(at) = inner.windows(mark.len()).rposition(|w| w == mark) else {
        return Rules::new();
    };
    let mut bytes = inner[at + mark.len()..].iter().copied();
    let mut text = Vec::new();
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            text.push(byte);
            continue;
        }
        let mut digit = || char::from(bytes.next()?).to_digit(16);
        let (Some(high), Some(low)) = (digit(), digit()) else {
            return Rules::new();
        };
        text.push(u8::try_from(high * 16 + low).unwrap_or(b' '));
    }
    let text = String::from_utf8_lossy(&text);
    let lines = text.lines().filter_map(|l| l.split_once(':'));
    let lines: Vec<_> = lines.map(|(n, v)| (n.into(), v.into())).collect();
    among(&lines).into_iter().filter(lasts).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rules_of_a_page_are_found_again_behind_its_copy() {
        let rules: Rules = vec![
            (
                "Content-Security-Policy".into(),
                "script-src 'nonce-a--b>%' https://*.example; \u{e9}".into(),
            ),
            ("Referrer-Policy".into(), "no-referrer".into()),
        ];
        let mut said = rules.clone();
        said.push(("Set-Cookie".into(), "made=up".into()));
        let page = behind(b"<p>Hello</p>", &among(&said)).expect("short enough");
        assert!(page.starts_with(b"<p>Hello</p><!--"));
        assert_eq!(of_kept(&page), rules);
        assert!(!String::from_utf8_lossy(&page).contains("made"));
    }

    #[test]
    fn what_a_server_asks_for_once_is_not_asked_for_by_a_copy() {
        let clear = ("Clear-Site-Data".to_owned(), "\"storage\"".to_owned());
        let said = among(&[clear.clone()]);
        assert_eq!(said, [clear]);
        assert_eq!(behind(b"<p>", &said).as_deref(), Some(&b"<p>"[..]));
        let made_up = b"<p><!--cobalt-rules clear%2dsite%2ddata:\"storage\"%0a-->";
        assert!(of_kept(made_up).is_empty());
    }

    #[test]
    fn of_the_type_of_a_page_only_its_encoding_is_kept() {
        let said = |value: &str| among(&[("Content-Type".to_owned(), value.to_owned())]);
        assert!(said("text/html").is_empty());
        assert_eq!(encoding(&said("text/html")), None);
        let kept = behind(b"<p>", &said("application/xhtml+xml; Charset=GBK")).expect("short");
        let kept = encoding(&of_kept(&kept));
        assert_eq!(kept.as_deref(), Some("text/html; Charset=GBK"));
    }

    #[test]
    fn a_page_without_rules_is_kept_as_it_is() {
        let page = b"<p>Hello</p><!-- mine -->";
        assert_eq!(behind(page, &Rules::new()).as_deref(), Some(&page[..]));
        assert!(of_kept(page).is_empty());
        assert!(of_kept(b"<!--cobalt-rules %zz-->").is_empty());
        let long = vec![("Referrer-Policy".to_owned(), "x".repeat(MOST))];
        assert!(behind(page, &long).is_none());
    }
}
