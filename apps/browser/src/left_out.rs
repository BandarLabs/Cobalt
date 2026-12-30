//! What a page asks for that nobody who reads it wants: advertising, and
//! whatever tells others what they read.
//!
//! Our own list covers domains and their subdomains. `AdAway` lists individual
//! hosts. Both are sorted for lookup directly in read-only memory.

use kobo_page::cookies::Owner;
use kobo_web_document::Url;

const LIST: &str = include_str!("../data/left-out.txt");
const HOSTS: &str = include_str!("../data/adaway.txt");

/// Parts of a path that only counting and matching of visitors have. `track`
/// is not among them: parcels and pieces of music have such paths.
const TELLING: [&str; 14] = [
    "pixel",
    "pixels",
    "beacon",
    "beacons",
    "collect",
    "prebid",
    "px",
    "usersync",
    "cookiesync",
    "cookie-sync",
    "cksync",
    "setuid",
    "getuid",
    "idsync",
];

/// Whether the page at `page` goes without what is at `to`.
///
/// A page of the same owner gets it: whoever opens the site of such a company
/// wants to read it, and what a shop calls its own files is its own affair.
pub(crate) fn is_left_out(page: &Url, to: &Url) -> bool {
    let host = to.host().trim_end_matches('.');
    let here = page.host().trim_end_matches('.');
    is_on(LIST, here, host)
        || (!is_within(here, host) && listed(HOSTS, host))
        || is_ad_request(host, to.path())
        || (is_telling(to.path()) && !is_same_owner(page, to))
}

/// Whether both addresses belong to one site. What a page tells others about
/// its reader without waiting for an answer goes to its own site only.
pub(crate) fn is_same_owner(page: &Url, to: &Url) -> bool {
    let owner = |url: &Url| Owner::at(&url.upgraded().to_string());
    owner(page) == owner(to)
}

/// Whether one part of a path is one of [`TELLING`], maybe with an ending.
fn is_telling(path: &str) -> bool {
    path.split('/').any(|part| {
        let name = part.split_once('.').map_or(part, |(name, _)| name);
        TELLING.iter().any(|t| name.eq_ignore_ascii_case(t))
    })
}

/// Check the path on the actual host. A query containing an ad URL, a
/// player request or a media segment must never match on that alone.
fn is_ad_request(host: &str, path: &str) -> bool {
    match host {
        "youtube.com"
        | "www.youtube.com"
        | "m.youtube.com"
        | "music.youtube.com"
        | "www.youtube-nocookie.com" => {
            path.starts_with("/pagead/") || matches!(path, "/api/stats/ads" | "/api/stats/ads/")
        }
        "www.facebook.com" | "facebook.com" => matches!(path, "/tr" | "/tr/"),
        "www.google.com" => path.starts_with("/pagead/"),
        _ => false,
    }
}

/// Each file starts with its credit, then a blank line and sorted ASCII
/// names. Bisect at line boundaries without a heap index on the reader.
fn listed(list: &str, host: &str) -> bool {
    let Some((_, mut rest)) = list.split_once("\n\n") else {
        return false;
    };
    while !rest.is_empty() {
        let start = rest[..rest.len() / 2].rfind('\n').map_or(0, |i| i + 1);
        let (name, after) = rest[start..]
            .split_once('\n')
            .unwrap_or((&rest[start..], ""));
        match host.cmp(name) {
            std::cmp::Ordering::Less => rest = &rest[..start],
            std::cmp::Ordering::Equal => return true,
            std::cmp::Ordering::Greater => rest = after,
        }
    }
    false
}

fn is_on(list: &str, page: &str, host: &str) -> bool {
    let mut name = host;
    while let Some((_, parent)) = name.split_once('.') {
        if listed(list, name) {
            return !is_within(page, name);
        }
        name = parent;
    }
    false
}

/// Whether `host` is `domain` or below it.
fn is_within(host: &str, domain: &str) -> bool {
    let host = host.trim_end_matches('.');
    let Some(cut) = host.len().checked_sub(domain.len()) else {
        return false;
    };
    host.is_char_boundary(cut)
        && host[cut..].eq_ignore_ascii_case(domain)
        && (cut == 0 || host[..cut].ends_with('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOME: &str = "# domains\n\nads.example\nstats.shop.example\n";

    #[test]
    fn a_domain_stands_for_all_hosts_below_it_and_for_no_other() {
        let is = |host: &str| {
            is_on(
                SOME,
                "news.example",
                &host.trim_end_matches('.').to_ascii_lowercase(),
            )
        };
        assert!(is("ads.example"));
        assert!(is("cdn.ADS.example"));
        assert!(is("a.b.ads.example."));
        assert!(!is("bads.example"));
        assert!(!is("ads.example.org"));
        assert!(!is("example"));
        assert!(is("stats.shop.example"));
        assert!(!is("shop.example"));
        assert!(!is("# advertising"));
        assert!(!is(""));
        assert!(!is("ä.example"));
    }

    #[test]
    fn a_site_gets_its_own_files_though_others_do_without_them() {
        assert!(!is_on(SOME, "www.ads.example", "cdn.ads.example"));
        assert!(is_on(SOME, "www.shop.example", "stats.shop.example"));
    }

    #[test]
    fn a_path_that_says_it_counts_visitors_is_left_out_only_at_another_owner() {
        let is = |page: &str, to: &str| {
            is_left_out(&Url::parse(page).unwrap(), &Url::parse(to).unwrap())
        };
        let news = "https://www.news.example/today";
        assert!(is(news, "https://other.example/g/collect?v=2"));
        assert!(is(news, "https://other.example/a/Pixel.gif"));
        assert!(!is(news, "https://cdn.news.example/g/collect"));
        assert!(!is(news, "http://news.example/pixel.gif"));
        assert!(!is(
            news,
            "https://other.example/collection/pixels-of-art.png"
        ));
        assert!(!is(news, "https://other.example/track/7"));
        assert!(!is(news, "https://other.example/?to=/collect"));
        // Two who have their names under one suffix are two owners.
        assert!(is("https://a.github.io/", "https://b.github.io/collect"));
    }

    #[test]
    fn the_two_lists_are_sorted_and_searchable_to_the_last_line() {
        for list in [LIST, HOSTS] {
            let (_, names) = list.split_once("\n\n").unwrap();
            let mut previous = "";
            for name in names.lines() {
                assert!(
                    name.contains('.')
                        && name.bytes().all(|b| b.is_ascii_lowercase()
                            || b.is_ascii_digit()
                            || b".-".contains(&b)),
                    "{name}"
                );
                assert!(previous < name && listed(list, name), "{name}");
                previous = name;
            }
            assert!(!previous.is_empty());
            assert!(!listed(list, "localhost") && !listed(list, "zzzz.invalid"));
        }
    }

    #[test]
    fn the_player_and_the_film_are_separate_from_ads() {
        let page = Url::parse("https://www.youtube.com/watch?v=a").unwrap();
        let blocked = |url| is_left_out(&page, &Url::parse(url).unwrap());
        for url in [
            "https://ADS.YouTube.com./ad",
            "https://www.youtube.com/pagead/interaction/",
            "https://m.youtube.com/api/stats/ads?x=1",
            "https://googleads.g.doubleclick.net/pagead/ads",
            "https://www.facebook.com/tr/?id=1",
            "https://analytics.163.com/count",
        ] {
            assert!(blocked(url), "{url}");
        }
        for url in [
            "https://www.youtube.com/youtubei/v1/player",
            "https://www.youtube.com/watch?next=/pagead/test",
            "https://www.youtube.com/api/stats/adsense",
            "https://www.youtube.com.example/pagead/interaction/",
            "https://r1.googlevideo.com/videoplayback?id=a",
            "https://i.ytimg.com/vi/a/default.jpg",
            "https://accounts.google.com/signin",
            "https://cdn.analytics.163.com/news",
        ] {
            assert!(!blocked(url), "{url}");
        }
        let own = Url::parse("https://analytics.163.com/").unwrap();
        assert!(!is_left_out(&own, &own));
    }
}
