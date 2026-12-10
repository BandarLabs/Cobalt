//! Copies of a page that the archives kept, for a page that will not give
//! its story up itself.
//!
//! A news site hands a download the opening of a story and keeps the rest
//! for a subscriber, and says so on the page, so the clip is refused for
//! holding too little of it. The same page was often read in full by
//! somebody who put a copy in an archive, and a copy is fetched and clipped
//! exactly as the page itself would have been.
//!
//! Two archives are asked: the Wayback Machine, which has an API and
//! addresses that stay put, and archive.today, which answers by moving to
//! the newest copy it holds. Whether a copy is the whole story is not
//! decided here. The caller weighs it against what the page itself gave,
//! because a short post is short in a copy too, and only the caller knows
//! what it already had.

use std::time::Duration;

use crate::{Answer, Fetch, Kind, Request};

/// The archive that kept a copy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Keeper {
    Wayback,
    ArchiveToday,
}

impl Keeper {
    /// The name the owner knows the archive by, as a note names it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Wayback => "the Wayback Machine",
            Self::ArchiveToday => "archive.today",
        }
    }
}

/// One copy of a page, and where it can be read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub keeper: Keeper,
    /// The address of the copy itself, in the form that hands back the page
    /// rather than the archive's own frame drawn around it.
    pub address: String,
    /// The day the copy was taken, as the archive records it: `20251203`.
    pub taken: Option<String>,
}

impl Snapshot {
    /// The day the copy was taken, in the words a note uses, or nothing when
    /// the archive did not say which day it was.
    #[must_use]
    pub fn day(&self) -> Option<String> {
        let taken = self.taken.as_deref()?;
        if taken.len() < 8 || !taken.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let date = format!("{}-{}-{}", &taken[0..4], &taken[4..6], &taken[6..8]);
        Some(crate::book::spoken_date(&date, "en"))
    }
}

/// Where the Wayback Machine is asked what it holds of a page: its
/// availability API, which answers with the copy closest to now.
const WAYBACK_ASK: &str = "https://archive.org/wayback/available?url=";

/// Where the Wayback Machine's index is asked what copies of a page hold it,
/// when the copy closest to now is one that does not.
const WAYBACK_INDEX: &str = "https://web.archive.org/cdx/search/cdx?url=";

/// Where archive.today is asked for the newest copy it holds: its own
/// address for one, which moves to the copy instead of answering with a page.
const ARCHIVE_TODAY_ASK: &str = "https://archive.ph/newest/";

/// The largest answer an archive is read for. An availability answer is a
/// few hundred bytes, and a copy's own address is smaller than this.
const ASK_BYTES: usize = 256 * 1024;

/// How long an archive is given to answer. Asking is worth a few seconds and
/// no more: the clip has something to say whether a copy is found or not.
const ASK_SECONDS: u64 = 15;

/// The copies of `page` that the archives hold, in the order they are asked
/// for: the Wayback Machine first, because it has an API and addresses that
/// stay put, and archive.today after it.
///
/// An archive that does not answer, or answers that it holds nothing, is
/// passed over. A clip is not failed for the sake of a copy.
pub fn copies(page: &str, fetch: &dyn Fetch) -> Vec<Snapshot> {
    let mut copies = Vec::new();
    if let Some(kept) = wayback(page, fetch) {
        copies.push(kept);
    }
    if let Some(kept) = archive_today(page, fetch) {
        copies.push(kept);
    }
    copies
}

/// What the Wayback Machine holds of `page`, when it holds anything.
///
/// The availability API names the copy closest to now, which for a news site
/// is often the answer it gave the archive rather than the story: a
/// redirect, or an empty page. The index is asked for the newest copies that
/// hold the page when that answer is not one of them.
fn wayback(page: &str, fetch: &dyn Fetch) -> Option<Snapshot> {
    let held = ask(&format!("{WAYBACK_ASK}{}", escaped(page)), fetch)
        .and_then(|answer| wayback_copy(&String::from_utf8_lossy(&answer.body)));
    if let Some(kept) = held {
        return Some(kept);
    }
    ask(&wayback_index_ask(page), fetch)
        .and_then(|answer| wayback_index(&String::from_utf8_lossy(&answer.body)))
}

/// The index's own question: the newest three copies that answered with the
/// page itself. Three, because the newest of them may still be a page the
/// archive holds only part of.
fn wayback_index_ask(page: &str) -> String {
    format!(
        "{WAYBACK_INDEX}{}&output=json&filter=statuscode:200&limit=-3",
        escaped(page)
    )
}

/// The newest copy an index answer names, as an address that hands back the
/// page itself.
///
/// The answer is a list of rows, the first naming the columns: `urlkey`,
/// `timestamp`, `original`, `mimetype`, `statuscode`, `digest` and `length`.
/// The rows come oldest first, so the last is the newest.
fn wayback_index(said: &str) -> Option<Snapshot> {
    let rows = kobo_json::parse(said).ok()?;
    let rows = rows.as_array()?;
    if rows.len() < 2 {
        return None;
    }
    let cells = rows.last()?.as_array()?;
    let timestamp = cells.get(1)?.as_str()?;
    let original = cells.get(2)?.as_str()?;
    if timestamp.is_empty()
        || !timestamp.bytes().all(|byte| byte.is_ascii_digit())
        || !crate::address::is_web_address(original)
    {
        return None;
    }
    Some(Snapshot {
        keeper: Keeper::Wayback,
        address: format!("https://web.archive.org/web/{timestamp}id_/{original}"),
        taken: Some(timestamp.to_owned()),
    })
}

/// The copy an availability answer names, as an address that hands back the
/// page itself.
///
/// The answer is JSON: `archived_snapshots.closest` holds `available`, the
/// copy's own address and the timestamp it was taken at. A page with no copy
/// is answered with `available: false`, and an answer that is not the API's
/// at all — a proxy's error page, say — holds no copy either.
fn wayback_copy(said: &str) -> Option<Snapshot> {
    let value = kobo_json::parse(said).ok()?;
    let closest = value.get("archived_snapshots")?.get("closest")?;
    if !closest.get("available")?.as_bool()? {
        return None;
    }
    // A copy the site answered with a redirect or an empty page is a copy of
    // the answer, not of the story: only a page that answered in full is a
    // page to read.
    if let Some(status) = closest.get("status").and_then(kobo_json::Value::as_str) {
        if status != "200" {
            return None;
        }
    }
    let address = closest.get("url")?.as_str()?;
    let taken = closest
        .get("timestamp")
        .and_then(kobo_json::Value::as_str)
        .map(str::to_owned);
    Some(Snapshot {
        keeper: Keeper::Wayback,
        address: raw(address)?,
        taken,
    })
}

/// A Wayback address that hands back the page itself.
///
/// The archive's own toolbar is left off when `id_` follows the timestamp,
/// and a copy with the toolbar on it is a copy whose article is the
/// archive's banner and its search box. The API answers over plain HTTP, and
/// the copy is fetched over TLS like everything else.
fn raw(address: &str) -> Option<String> {
    let secure = match address.strip_prefix("http://") {
        Some(rest) => format!("https://{rest}"),
        None => address.to_owned(),
    };
    let (before, after) = secure.split_once("/web/")?;
    let stamp = after
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(after.len());
    if stamp == 0 {
        return None;
    }
    if after[stamp..].starts_with("id_") {
        return Some(secure);
    }
    Some(format!(
        "{before}/web/{}id_{}",
        &after[..stamp],
        &after[stamp..]
    ))
}

/// What archive.today holds of `page`, when it holds anything.
fn archive_today(page: &str, fetch: &dyn Fetch) -> Option<Snapshot> {
    let asked = format!("{ARCHIVE_TODAY_ASK}{page}");
    let answer = ask(&asked, fetch)?;
    archive_today_copy(&answer.address)
}

/// The copy archive.today moved to, when it moved to one.
///
/// A copy's own address carries the day and time it was taken,
/// `https://archive.ph/2025.12.03-123456/https://example.org/a`. An address
/// still under `newest` is the search that found nothing, and the search page
/// it lands on is not a page to send. A copy named by a short code is passed
/// over for the same reason: nothing in the address says it is a copy.
fn archive_today_copy(address: &str) -> Option<Snapshot> {
    let (_, rest) = address.split_once("://")?;
    let (_, path) = rest.split_once('/')?;
    let (stamp, _) = path.split_once('/')?;
    let taken = stamp_of(stamp)?;
    Some(Snapshot {
        keeper: Keeper::ArchiveToday,
        address: address.to_owned(),
        taken: Some(taken),
    })
}

/// The day in a copy's timestamp, `2025.12.03-123456`, as `20251203`.
fn stamp_of(stamp: &str) -> Option<String> {
    let (day, time) = stamp.split_once('-')?;
    if time.is_empty() || !time.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let parts: Vec<&str> = day.split('.').collect();
    let [year, month, date] = parts.as_slice() else {
        return None;
    };
    let digits = |part: &str, width: usize| {
        part.len() == width && part.bytes().all(|byte| byte.is_ascii_digit())
    };
    if !digits(year, 4) || !digits(month, 2) || !digits(date, 2) {
        return None;
    }
    Some(format!("{year}{month}{date}"))
}

/// One request to an archive, for what it knows about a page.
fn ask(address: &str, fetch: &dyn Fetch) -> Option<Answer> {
    fetch
        .fetch(&Request {
            address,
            referer: None,
            kind: Kind::Page,
            max_bytes: ASK_BYTES,
            timeout: Duration::from_secs(ASK_SECONDS),
        })
        .ok()
}

/// `page` as a query's value: everything but the characters a query may
/// carry as they are, escaped. An address holds `:`, `/` and `?`, each of
/// which ends the value it sits in or splits it.
fn escaped(page: &str) -> String {
    let mut out = String::with_capacity(page.len() * 3 / 2);
    for byte in page.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(char::from(byte));
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The answer the availability API gives for a page it holds.
    const HELD: &str = r#"{"url":"https://example.org/a","archived_snapshots":{"closest":{
        "available":true,
        "url":"http://web.archive.org/web/20251203123456/https://example.org/a",
        "timestamp":"20251203123456","status":"200"}}}"#;

    #[test]
    fn a_copy_the_wayback_machine_holds_is_read_as_the_page_itself() {
        let copy = wayback_copy(HELD).expect("a copy");
        assert_eq!(copy.keeper, Keeper::Wayback);
        assert_eq!(
            copy.address,
            "https://web.archive.org/web/20251203123456id_/https://example.org/a"
        );
        assert_eq!(copy.taken.as_deref(), Some("20251203123456"));
        assert_eq!(copy.day().as_deref(), Some("3 December 2025"));
    }

    #[test]
    fn a_page_no_archive_holds_is_no_copy_and_neither_is_a_broken_answer() {
        let none = r#"{"url":"https://example.org/a","archived_snapshots":{}}"#;
        assert_eq!(wayback_copy(none), None);
        let unavailable = r#"{"archived_snapshots":{"closest":{"available":false}}}"#;
        assert_eq!(wayback_copy(unavailable), None);
        assert_eq!(wayback_copy("<html>Not Found</html>"), None);
        assert_eq!(wayback_copy(""), None);
    }

    #[test]
    fn a_copy_that_is_a_redirect_or_an_empty_answer_is_no_copy() {
        // The answer a news site gave the archive, rather than the story.
        let empty = r#"{"archived_snapshots":{"closest":{"available":true,
            "url":"http://web.archive.org/web/20261210232440/https://example.org/a",
            "timestamp":"20261210232440","status":"204"}}}"#;
        assert_eq!(wayback_copy(empty), None);
        // A copy that answered with the page is the page.
        assert!(wayback_copy(HELD).is_some());
    }

    #[test]
    fn the_newest_copy_that_holds_the_page_is_read_from_the_index() {
        let said = r#"[["urlkey","timestamp","original","mimetype","statuscode","digest","length"],
            ["org,example)/a","20261117181018","https://example.org/a","text/html","200","AAA","192604"],
            ["org,example)/a","20261125014202","https://example.org/a","text/html","200","BBB","209040"]]"#;
        let copy = wayback_index(said).expect("a copy");
        assert_eq!(
            copy.address,
            "https://web.archive.org/web/20261125014202id_/https://example.org/a"
        );
        assert_eq!(copy.day().as_deref(), Some("25 November 2026"));
        // A page the index holds nothing of, and an answer that is not a list.
        assert_eq!(
            wayback_index(r#"[["urlkey","timestamp","original"]]"#),
            None
        );
        assert_eq!(wayback_index("[]"), None);
        assert_eq!(wayback_index("<html>Blocked</html>"), None);
        // A row whose original is not a web address names no copy.
        assert_eq!(
            wayback_index(r#"[["urlkey"],["org,example)/a","20261125014202","not a page"]]"#),
            None
        );
    }

    #[test]
    fn a_wayback_address_is_turned_into_the_page_without_the_archives_frame() {
        assert_eq!(
            raw("http://web.archive.org/web/20251203123456/https://example.org/a?b=1").as_deref(),
            Some("https://web.archive.org/web/20251203123456id_/https://example.org/a?b=1")
        );
        // A copy already named without the frame is left as it is.
        assert_eq!(
            raw("https://web.archive.org/web/20251203123456id_/https://example.org/a").as_deref(),
            Some("https://web.archive.org/web/20251203123456id_/https://example.org/a")
        );
        // An address that is not a copy at all names nothing.
        assert_eq!(raw("https://web.archive.org/"), None);
        assert_eq!(raw("https://example.org/a"), None);
    }

    #[test]
    fn a_copy_archive_today_moved_to_is_read_and_a_search_is_not() {
        let copy = archive_today_copy("https://archive.ph/2025.12.03-123456/https://example.org/a")
            .expect("a copy");
        assert_eq!(copy.keeper, Keeper::ArchiveToday);
        assert_eq!(copy.taken.as_deref(), Some("20251203"));
        assert_eq!(copy.day().as_deref(), Some("3 December 2025"));
        // The search that found nothing, a short code, and an address that
        // is not archive.today's at all.
        assert_eq!(
            archive_today_copy("https://archive.ph/newest/https://example.org/a"),
            None
        );
        assert_eq!(archive_today_copy("https://archive.ph/AbCdE"), None);
        assert_eq!(archive_today_copy("https://example.org/a"), None);
    }

    #[test]
    fn an_address_asked_for_as_a_query_keeps_its_own_separators() {
        assert_eq!(
            escaped("https://example.org/a?b=1&c=two"),
            "https%3A%2F%2Fexample.org%2Fa%3Fb%3D1%26c%3Dtwo"
        );
        // What a query may carry as it is stays as it is.
        assert_eq!(escaped("a-b_c.d~e"), "a-b_c.d~e");
    }
}
