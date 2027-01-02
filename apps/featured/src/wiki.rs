//! What is asked of Wikipedia, and what its answers say.

use crate::article::{plain_name, Figure};
use kobo_json::Value;
use kobo_sdk::clock::Date;
use kobo_sdk::{Header, Task, MAX_URL_LEN};

/// How the app says what it is, which Wikimedia asks of everything that
/// fetches from it. It names the app and nobody who uses it.
const AGENT: &str = "CobaltFeaturedArticle/0.1 (https://github.com/BandarLabs/Cobalt)";
const API: &str = "https://en.wikipedia.org/w/api.php?format=json&formatversion=2&";

/// The largest answers taken. The longest articles are a little over a
/// megabyte of page.
pub const MOST_FEED: u32 = 1024 * 1024;
pub const MOST_PAGE: u32 = 4 * 1024 * 1024;
pub const MOST_DETAILS: u32 = 512 * 1024;
pub const MOST_PICTURE: u32 = 3 * 1024 * 1024;

/// Pictures are asked for at one of the widths the encyclopedia keeps ready.
const PICTURE_WIDTH: u32 = 960;

/// What the feed says about a day's article.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Featured {
    /// The name the article is asked for by.
    pub page: String,
    pub title: String,
    pub description: String,
    pub address: String,
    pub opening: String,
    /// The file of the picture it is shown with.
    pub lead: Option<String>,
}

/// Where a picture is, who made it and on what terms.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Details {
    pub file: String,
    pub url: String,
    pub credit: String,
}

#[must_use]
pub fn fetch(url: String, max_bytes: u32) -> Task {
    Task::Fetch {
        url,
        offset: 0,
        max_bytes,
        credential: None,
        headers: vec![Header::new("User-Agent", AGENT)],
    }
}

#[must_use]
pub fn feed_address(date: Date) -> String {
    format!(
        "https://en.wikipedia.org/api/rest_v1/feed/featured/{:04}/{:02}/{:02}",
        date.year, date.month, date.day
    )
}

/// The address of an article's text, without its contents list and its edit
/// links.
#[must_use]
pub fn page_address(page: &str) -> String {
    let mut url = format!(
        "{API}action=parse&prop=text%7Crevid&redirects=1&disableeditsection=1&disabletoc=1&page="
    );
    encode(page, &mut url);
    url
}

/// The address that says who made these pictures and on what terms.
///
/// As many as fit in one address, which is all of them unless their names are
/// remarkable.
#[must_use]
pub fn details_address(files: &[String]) -> String {
    let mut url = format!(
        "{API}action=query&prop=imageinfo&iiprop=extmetadata%7Curl&iiurlwidth={PICTURE_WIDTH}&iiextmetadatalanguage=en&iiextmetadatafilter=LicenseShortName%7CArtist%7CNonFree&titles="
    );
    let mut first = true;
    for file in files {
        let mut title = String::new();
        if !first {
            title.push_str("%7C");
        }
        title.push_str("File:");
        encode(file, &mut title);
        if url.len() + title.len() > MAX_URL_LEN {
            break;
        }
        url.push_str(&title);
        first = false;
    }
    url
}

fn encode(text: &str, out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            b' ' => out.push('_'),
            _ => {
                out.push('%');
                out.push(char::from(HEX[usize::from(byte >> 4)]));
                out.push(char::from(HEX[usize::from(byte & 15)]));
            }
        }
    }
}

fn json(bytes: &[u8]) -> Option<Value> {
    kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()
}

/// Reads the feed's answer for one day. `None` when it is not the feed at
/// all, and `Some(None)` when it is and has no featured article.
#[must_use]
#[allow(
    clippy::option_option,
    reason = "a page that is not the feed and a day with no article are told to the owner differently"
)]
pub fn read_feed(bytes: &[u8]) -> Option<Option<Featured>> {
    let root = json(bytes)?;
    let Some(article) = root.get("tfa") else {
        // The rest of the day's feed is there, so this is the feed.
        let feed = root.get("mostread").or_else(|| root.get("image"));
        return feed.map(|_| None);
    };
    let words = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let titles = article.get("titles");
    let page = words(titles.and_then(|titles| titles.get("canonical")));
    if page.is_empty() {
        return Some(None);
    }
    let address = words(
        article
            .get("content_urls")
            .and_then(|urls| urls.get("desktop"))
            .and_then(|urls| urls.get("page")),
    );
    Some(Some(Featured {
        title: {
            let title = words(titles.and_then(|titles| titles.get("normalized")));
            if title.is_empty() {
                page.replace('_', " ")
            } else {
                title
            }
        },
        description: words(article.get("description")),
        address: plain_name(&address)
            .replace(' ', "_")
            .trim_start_matches("https://")
            .to_owned(),
        opening: words(article.get("extract")),
        lead: article
            .get("originalimage")
            .or_else(|| article.get("thumbnail"))
            .and_then(|image| image.get("source"))
            .and_then(Value::as_str)
            .and_then(file_in_address),
        page,
    }))
}

/// The name of the file a picture's address leads to. A resized copy has the
/// name of its original in the part before its own.
fn file_in_address(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next()?;
    let mut parts = path.rsplit('/');
    let last = parts.next()?;
    let name = if path.contains("/thumb/") {
        parts.next()?
    } else {
        last
    };
    (!name.is_empty()).then(|| plain_name(name))
}

/// Reads an article's page: its text and the number of the version.
#[must_use]
pub fn read_page(bytes: &[u8]) -> Option<(String, u64)> {
    let root = json(bytes)?;
    let page = root.get("parse")?;
    let text = page.get("text")?.as_str()?.to_owned();
    let revision = page
        .get("revid")
        .and_then(Value::as_i64)
        .and_then(|number| u64::try_from(number).ok())
        .unwrap_or(0);
    Some((text, revision))
}

/// Reads where each picture is and on what terms. A picture that may not be
/// passed on, or whose terms are not said, is not in the answer.
#[must_use]
pub fn read_details(bytes: &[u8]) -> Vec<Details> {
    let Some(root) = json(bytes) else {
        return Vec::new();
    };
    root.get("query")
        .and_then(|query| query.get("pages"))
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|page| {
            let file = page.get("title")?.as_str()?.strip_prefix("File:")?;
            let info = page.get("imageinfo")?.index(0)?;
            let url = info.get("thumburl").or_else(|| info.get("url"))?.as_str()?;
            let said = |key: &str| {
                info.get("extmetadata")?
                    .get(key)?
                    .get("value")
                    .and_then(Value::as_str)
            };
            if said("NonFree").is_some_and(|value| value != "false") {
                return None;
            }
            let terms = terms(said("LicenseShortName")?)?;
            let maker = said("Artist").map(maker).unwrap_or_default();
            // Every licence here but the first two asks for the maker's name.
            let named = matches!(terms.as_str(), "Public domain" | "CC0");
            if maker.is_empty() && !named {
                return None;
            }
            url.starts_with("https://").then(|| Details {
                file: file.to_owned(),
                url: url.to_owned(),
                credit: if maker.is_empty() {
                    format!("{terms}.")
                } else {
                    format!("{maker}, {terms}.")
                },
            })
        })
        .collect()
}

/// The terms a picture may be shown on, if they are ones that allow it: out
/// of copyright, given away, or Creative Commons without a ban on changes or
/// on trade.
fn terms(licence: &str) -> Option<String> {
    let licence = licence.trim();
    let upper = licence.to_ascii_uppercase().replace('-', " ");
    if upper == "PUBLIC DOMAIN" || upper == "PD" || upper.starts_with("PD ") {
        return Some("Public domain".to_owned());
    }
    if upper.starts_with("CC0") || upper.starts_with("CC ZERO") {
        return Some("CC0".to_owned());
    }
    let words: Vec<&str> = upper.split_whitespace().collect();
    let barred = words.iter().any(|word| matches!(*word, "NC" | "ND"));
    (words.starts_with(&["CC", "BY"]) && !barred).then(|| licence.to_owned())
}

/// Who made a picture, out of the web page their name comes in.
fn maker(html: &str) -> String {
    // The name is often there twice, the second time for machines.
    let mut shown = String::new();
    let mut rest = html;
    while let Some(at) = rest.find("<span style=\"display: none;\">") {
        shown.push_str(&rest[..at]);
        rest = rest[at..]
            .find("</span>")
            .map_or("", |end| &rest[at + end + 7..]);
    }
    shown.push_str(rest);
    let words = kobo_html::to_text(&shown);
    let first = words.lines().find(|line| !line.trim().is_empty());
    let name = first
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if name.chars().count() <= 90 {
        return name;
    }
    let mut short = String::new();
    for word in name.split(' ') {
        if short.chars().count() + word.chars().count() > 86 {
            break;
        }
        if !short.is_empty() {
            short.push(' ');
        }
        short.push_str(word);
    }
    format!("{short}\u{2026}")
}

/// Gives each picture its credit, and says where the ones that can be shown
/// are. The rest keep no credit and are never fetched.
pub fn credit(figures: &mut [Figure], details: &[Details]) -> Vec<Option<String>> {
    figures
        .iter_mut()
        .map(|figure| {
            let found = details
                .iter()
                .find(|details| details.file.eq_ignore_ascii_case(&figure.file))?;
            figure.credit.clone_from(&found.credit);
            Some(found.url.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: &str = r#"{"tfa":{"titles":{"canonical":"Skerry_Point_Light","normalized":"Skerry Point Light"},
        "description":"Lighthouse on an invented coast","extract":"A lighthouse.",
        "originalimage":{"source":"https://upload.example/wikipedia/commons/a/ab/Skerry_%28north%29.jpg?x=1"},
        "content_urls":{"desktop":{"page":"https://en.wikipedia.org/wiki/Skerry_Point_Light_%28north%29"}}},"mostread":{}}"#;

    #[test]
    fn the_feed_names_the_article_and_its_picture() {
        let featured = read_feed(FEED.as_bytes()).flatten().expect("an article");
        assert_eq!(featured.page, "Skerry_Point_Light");
        assert_eq!(featured.title, "Skerry Point Light");
        assert_eq!(featured.lead.as_deref(), Some("Skerry (north).jpg"));
        assert_eq!(
            featured.address,
            "en.wikipedia.org/wiki/Skerry_Point_Light_(north)"
        );
    }

    #[test]
    fn a_day_without_an_article_is_not_mistaken_for_a_sign_in_page() {
        assert_eq!(read_feed(b"{\"mostread\":{}}"), Some(None));
        assert_eq!(read_feed(b"<html>Sign in</html>"), None);
        assert_eq!(read_feed(b"{}"), None);
    }

    #[test]
    fn a_resized_picture_is_known_by_the_name_of_its_original() {
        assert_eq!(
            file_in_address(
                "https://x.example/thumb/3/3a/Okapi_in_florida.jpg/960px-Okapi_in_florida.jpg?a=b"
            )
            .as_deref(),
            Some("Okapi in florida.jpg")
        );
    }

    #[test]
    fn a_name_is_written_into_an_address_whole() {
        let url = page_address("Nativity_(Christus) & \u{e9}");
        assert!(url.ends_with("&page=Nativity_%28Christus%29_%26_%C3%A9"));
        let many = vec!["A very long name of a file ".repeat(9); 30];
        assert!(details_address(&many).len() <= MAX_URL_LEN);
    }

    fn details(licence: &str, more: &str) -> Vec<Details> {
        read_details(
            format!(
                r#"{{"query":{{"pages":[{{"title":"File:Okapi in florida.jpg","missing":true,"known":true,"imageinfo":[{{"thumburl":"https://x.example/960px.jpg","url":"https://x.example/full.jpg","extmetadata":{{"LicenseShortName":{{"value":"{licence}"}}{more}}}}}]}}]}}}}"#
            )
            .as_bytes(),
        )
    }

    const MAKER: &str = r#","Artist":{"value":"<a href=\"//x.example\">Eric Kilby</a><span style=\"display: none;\">Eric Kilby</span>"}"#;

    #[test]
    fn a_picture_is_credited_to_its_maker_on_its_own_terms() {
        assert_eq!(
            details("CC BY-SA 2.0", MAKER),
            [Details {
                file: "Okapi in florida.jpg".to_owned(),
                url: "https://x.example/960px.jpg".to_owned(),
                credit: "Eric Kilby, CC BY-SA 2.0.".to_owned(),
            }]
        );
        assert_eq!(details("Public domain", "")[0].credit, "Public domain.");
    }

    #[test]
    fn a_picture_that_may_not_be_passed_on_is_left_out() {
        for licence in ["Fair use", "CC BY-NC 2.0", "CC BY-ND 4.0", "GFDL", ""] {
            assert!(details(licence, MAKER).is_empty(), "{licence}");
        }
        assert!(details("CC BY 4.0", "").is_empty(), "nobody to credit");
        assert!(details("Public domain", r#","NonFree":{"value":"true"}"#).is_empty());
    }

    #[test]
    fn damaged_answers_say_nothing() {
        assert!(read_details(b"{\"query\":{\"pages\":7}}").is_empty());
        assert_eq!(read_page(b"{\"error\":{\"code\":\"missingtitle\"}}"), None);
        assert_eq!(read_page(&[0xff, 0x00]), None);
    }
}
