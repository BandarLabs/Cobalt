//! What Smalt says it is.
//!
//! Forums send a browser they have never heard of a page for search engines,
//! and others send it scripts for browsers of ten years ago. So the name has a
//! form that sites know, with Smalt at its end.

const AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36 Smalt/0.1";
/// The form that belongs to a Mac and the keys it has for locked films.
const OF_THE_MAC: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 \
     (KHTML, like Gecko) Version/27.2 Safari/605.1.15 Smalt/0.1";

/// Sites that lend films and go by the name alone in what they lock them with.
/// By the other name they would send films that nothing here can open.
const LENDS_FILMS: [&str; 2] = ["hotstar.com", "jiohotstar.com"];

/// The name for the pages of this host, and for all that they ask for.
pub fn of(host: &str) -> &'static str {
    let is_of = |site: &str| {
        let before = host.strip_suffix(site);
        before.is_some_and(|b| b.is_empty() || b.ends_with('.'))
    };
    if LENDS_FILMS.into_iter().any(is_of) {
        OF_THE_MAC
    } else {
        AGENT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_site_that_goes_by_the_name_alone_hears_the_other_one() {
        assert_eq!(of("www.hotstar.com"), OF_THE_MAC);
        for host in ["nothotstar.com", "hotstar.com.example", ""] {
            assert_eq!(of(host), AGENT, "{host}");
        }
    }
}
