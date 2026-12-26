//! What a page asks for that nobody who reads it wants: advertising, and
//! whatever tells others what they read.
//!
//! On a reader this is most of the work of many a page. The list is our own,
//! made from what pages were seen to ask for. It leaves alone what a page
//! needs to be read, to sign in, to pay or to comment.

use kobo_page::cookies::Owner;
use kobo_web_document::Url;

/// One host or domain for each line, which stands for all hosts below it too.
/// Lines that begin with `#` say what comes after them.
const LIST: &str = include_str!("../data/left-out.txt");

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
    is_on(LIST, page.host(), to.host()) || (is_telling(to.path()) && !is_same_owner(page, to))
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

fn is_on(list: &str, page: &str, host: &str) -> bool {
    let entries = || {
        list.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
    };
    let found = entries().find(|entry| is_within(host, entry));
    found.is_some_and(|entry| !is_within(page, entry))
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

    const SOME: &str = "# advertising\nads.example\n\n# measuring\nstats.shop.example\n";

    #[test]
    fn a_domain_stands_for_all_hosts_below_it_and_for_no_other() {
        let is = |host| is_on(SOME, "news.example", host);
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
    fn every_line_of_the_list_is_a_host_and_there_once() {
        let mut seen = std::collections::BTreeSet::new();
        for line in LIST
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let fine = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || ".-".contains(c);
            assert!(line.contains('.') && line.chars().all(fine), "{line}");
            assert!(seen.insert(line), "{line} is there twice");
        }
    }
}
