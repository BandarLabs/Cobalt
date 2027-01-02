//! What Browse says it is.
//!
//! Sites look at this name before anything else of a browser. Forums send one
//! they have never heard of a page for search engines, without its scripts, and
//! others send it scripts for browsers of ten years ago. So the name has the
//! form that they all know, with Browse at its end.

/// It says Linux and not Android, for which encyclopedias fold up their
/// articles and other sites ask their readers to install something.
pub(crate) const AGENT: &str = "Mozilla/5.0 (X11; Linux armv7l) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36 Browse/1.0";
/// That of a phone.
const PHONE: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/159.0.0.0 Mobile Safari/537.36 Browse/1.0";

/// Sites whose page for large screens is too heavy for a reader, or too wide,
/// and that have one for phones which says the same. Theirs go by the name
/// alone. Google News has a page for desks that is never narrower than 1000
/// pixels and says of itself that it fits every screen, so that a third of it
/// would be cut off.
const BETTER_ON_PHONES: [&str; 3] = ["youtube.com", "youtu.be", "news.google.com"];

/// The name for a page at this address, and for all that it asks for.
pub(crate) fn of(page: &str) -> &'static str {
    let host = kobo_page::url::Url::parse(page, None).map_or(String::new(), |u| u.hostname());
    let is_of = |site: &str| {
        let before = host.strip_suffix(site);
        before.is_some_and(|b| b.is_empty() || b.ends_with('.'))
    };
    if BETTER_ON_PHONES.into_iter().any(is_of) {
        PHONE
    } else {
        AGENT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_site_that_is_better_there_is_told_of_a_phone() {
        for page in [
            "https://www.youtube.com/watch?v=1",
            "https://youtu.be/1",
            "https://news.google.com/home?hl=en-IN",
        ] {
            assert_eq!(of(page), PHONE, "{page}");
        }
        for page in [
            "https://en.wikipedia.org/wiki/Ink",
            "https://notyoutube.com/",
            "https://youtube.com.example/",
            "https://www.google.com/search?q=ink",
            "",
        ] {
            assert_eq!(of(page), AGENT, "{page}");
        }
    }
}
