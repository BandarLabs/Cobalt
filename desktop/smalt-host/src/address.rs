//! What somebody means who types something into the address field.

/// Where a search goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Search {
    #[default]
    DuckDuckGo,
    Google,
    Bing,
    Brave,
    Kagi,
}
impl Search {
    pub const ALL: [Search; 5] = [
        Search::DuckDuckGo,
        Search::Google,
        Search::Bing,
        Search::Brave,
        Search::Kagi,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Search::DuckDuckGo => "DuckDuckGo",
            Search::Google => "Google",
            Search::Bing => "Bing",
            Search::Brave => "Brave",
            Search::Kagi => "Kagi",
        }
    }
    pub fn of(name: &str) -> Option<Search> {
        Search::ALL.into_iter().find(|s| s.name() == name)
    }
    fn start(self) -> &'static str {
        match self {
            Search::DuckDuckGo => "https://duckduckgo.com/",
            Search::Google => "https://www.google.com/search",
            Search::Bing => "https://www.bing.com/search",
            Search::Brave => "https://search.brave.com/search",
            Search::Kagi => "https://kagi.com/search",
        }
    }
    pub fn url(self, words: &str) -> String {
        format!("{}?q={}", self.start(), escaped(words))
    }
}
/// With everything in it written out that an address has another meaning for.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        let c = char::from(b);
        if c.is_ascii_alphanumeric() || "-._~".contains(c) {
            out.push(c);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Turns what was typed into an address: one as it is, the name of a site with
/// https in front, or a search.
///
/// `None` for what is neither: no name of a site after https, or the name of a
/// file on this computer, which is nobody's business and so is not searched for.
pub fn address(typed: &str, search: Search) -> Option<String> {
    let t = typed.trim();
    if t.is_empty() {
        return None;
    }
    let low = t.to_lowercase();
    for start in ["https://", "http://", "view-source:https://"] {
        if low.starts_with(start) {
            let first = t.chars().nth(start.len())?;
            return (!"/?#:".contains(first)).then(|| t.to_string());
        }
    }
    let is_path = t.starts_with('/') && t[1..].contains('/');
    if low.starts_with("file:") || t.starts_with("~/") || is_path {
        return None;
    }
    // Whatever comes behind the name may have any letters in it.
    let site = t.split(['/', '?', '#']).next().unwrap_or("");
    let name = site.split(':').next().unwrap_or("");
    let end = name.rsplit('.').next().unwrap_or("");
    let is_name = !t.contains(char::is_whitespace)
        && name.contains('.')
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !site.contains('@')
        && end.chars().count() > 1
        && !end.chars().all(|c| c.is_ascii_digit());
    // Letters that an address may not have are for the engine to write out.
    Some(match is_name {
        true => format!("https://{t}"),
        false => search.url(t),
    })
}
/// The name of the site that an address leads to, or nothing.
pub fn host(url: &str) -> &str {
    let url = url.strip_prefix("view-source:").unwrap_or(url);
    let Some((_, rest)) = url.split_once("://") else {
        return "";
    };
    let site = rest.split(['/', '?', '#']).next().unwrap_or("");
    let site = site.rsplit('@').next().unwrap_or("");
    match site.starts_with('[') {
        true => site.split_inclusive(']').next().unwrap_or(""),
        false => site.split(':').next().unwrap_or(""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(typed: &str) -> Option<String> {
        address(typed, Search::default())
    }
    fn searched(words: &str) -> Option<String> {
        Some(Search::default().url(words))
    }

    #[test]
    fn what_is_typed_is_an_address_or_a_search() {
        assert_eq!(of(" example.com/a ").unwrap(), "https://example.com/a");
        assert_eq!(of("what is a kobo"), searched("what is a kobo"));
        assert_eq!(of("3.14"), searched("3.14"));
        assert_eq!(of("  "), None);
        assert_eq!(
            of("C++ library").unwrap(),
            "https://duckduckgo.com/?q=C%2B%2B%20library"
        );
    }
    #[test]
    fn a_name_may_have_anything_behind_it() {
        for (typed, url) in [
            (
                "example.org/a?ref=user@host",
                "https://example.org/a?ref=user@host",
            ),
            (
                "example.org?to=https://a.b/",
                "https://example.org?to=https://a.b/",
            ),
            ("bücher.example/ä", "https://bücher.example/ä"),
            ("example.org:8443/%20", "https://example.org:8443/%20"),
        ] {
            assert_eq!(of(typed).as_deref(), Some(url));
        }
        assert_eq!(of("user@example.org/a"), searched("user@example.org/a"));
    }
    #[test]
    fn what_is_no_address_is_not_sent_to_a_search() {
        for t in [
            "https://",
            "http:///a",
            "view-source:https://",
            "https://?q",
            "file:///home/me/a.pdf",
            "~/a.pdf",
            "/home/me/my letter.txt",
        ] {
            assert_eq!(of(t), None, "{t}");
        }
        assert!(of("/shrug").is_some());
    }
    #[test]
    fn the_name_of_a_site_is_found_in_its_address() {
        for (url, name) in [
            ("https://example.org/a", "example.org"),
            ("https://a:b@example.org:444?x", "example.org"),
            ("view-source:https://example.org", "example.org"),
            ("https://[::1]:80/", "[::1]"),
            ("about:blank", ""),
        ] {
            assert_eq!(host(url), name);
        }
    }
}
