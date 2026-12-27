//! What sites have sent and said may be used again: style sheets, scripts,
//! fonts and small pictures.
//!
//! The pages of a site share most of their files, and over a slow radio each
//! one costs seconds. A server says with `Cache-Control` or `Expires` for how
//! long an answer stays good, and for so long the next page has it at once. It
//! stays in memory until Browse is closed and is gone before that when memory
//! is short; what may be there for the next visit is written down by
//! `shelved.rs`. Nothing is asked again just to hear that it has not
//! changed.

use crate::jar::Answer;
use kobo_page::net::{Rank, Request};
use std::time::{Duration, Instant, SystemTime};

/// For all sites together, on a reader.
const MOST: usize = 8 << 20;
/// Pictures are many and large, and are kept once more as they are shown.
const PICTURE: usize = 128 << 10;
/// What is not good for this long is not worth writing down for another visit.
pub(crate) const LONG_ENOUGH: Duration = Duration::from_secs(600);

/// What has to be the same for an answer to be the answer to another request.
///
/// The page in front belongs to it: otherwise a site could find out from how
/// long a file takes whether its reader has been to another one.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Key {
    pub(crate) front: String,
    pub(crate) url: String,
    pub(crate) from: String,
    pub(crate) credentials: bool,
    pub(crate) headers: Vec<(String, String)>,
}

impl Key {
    /// `None` for a request whose answer is for this once.
    pub(crate) fn of(front: &str, request: &Request) -> Option<Self> {
        // The server is to be asked in any case, or for a part only.
        let once = [
            "authorization",
            "cache-control",
            "if-match",
            "if-modified-since",
            "if-none-match",
            "if-range",
            "if-unmodified-since",
            "pragma",
            "range",
        ];
        let is_once = |h: &(String, String)| once.iter().any(|o| h.0.eq_ignore_ascii_case(o));
        let fits = request.method == "GET" && !request.headers.iter().any(is_once);
        fits.then(|| Self {
            front: front.to_owned(),
            url: request.url.clone(),
            from: request.from.clone(),
            credentials: request.credentials,
            headers: request.headers.clone(),
        })
    }
}

pub(crate) struct Kept {
    pub(crate) key: Key,
    pub(crate) answer: Answer,
    /// By two clocks, as one of them stands still while the reader sleeps and
    /// the other may be set.
    since: (Instant, SystemTime),
    good_for: Duration,
    /// Anybody who asks gets the same, so it may be written down.
    is_for_all: bool,
    /// How early the page needed it.
    pub(crate) rank: u8,
}

impl Kept {
    /// One that was written down.
    pub(crate) fn again(key: Key, answer: Answer, good_for: Duration, rank: u8) -> Self {
        Self {
            key,
            answer,
            since: (Instant::now(), SystemTime::now()),
            good_for,
            is_for_all: true,
            rank,
        }
    }
    /// For how much longer it is good.
    pub(crate) fn left(&self) -> Option<Duration> {
        let by_the_wall = self.since.1.elapsed().unwrap_or_default();
        self.good_for
            .checked_sub(self.since.0.elapsed().max(by_the_wall))
            .filter(|left| !left.is_zero())
    }
    fn is_good(&self) -> bool {
        self.left().is_some()
    }
    pub(crate) fn size(&self) -> usize {
        let headers = self.answer.headers.iter().map(|h| h.0.len() + h.1.len());
        self.answer.body.len() + headers.sum::<usize>() + 2 * self.key.url.len()
    }
}

pub(crate) struct Fresh {
    /// The last one used is the last in the list.
    all: Vec<Kept>,
    most: usize,
    picture: usize,
    /// The sites of which something has come that is not written down yet, and
    /// when the last of it came.
    owed: Vec<(String, Instant)>,
    /// Things were thrown out for want of memory. What is left of a site is
    /// less than what was written down before.
    is_short: bool,
}
impl Default for Fresh {
    fn default() -> Self {
        Self::with_room(MOST, PICTURE)
    }
}

impl Fresh {
    /// Holds so many bytes in all, and no picture that is larger than that.
    pub(crate) fn with_room(most: usize, picture: usize) -> Self {
        Self {
            all: Vec::new(),
            most,
            picture,
            owed: Vec::new(),
            is_short: false,
        }
    }

    pub(crate) fn find(&mut self, key: &Key) -> Option<Answer> {
        let at = self.all.iter().position(|k| k.key == *key)?;
        let kept = self.all.remove(at);
        let answer = kept.is_good().then(|| kept.answer.clone())?;
        self.all.push(kept);
        Some(answer)
    }

    /// Keeps an answer if the server lets it. What it is for says how early it
    /// is written down.
    pub(crate) fn keep(&mut self, key: Key, answer: &Answer, is_picture: bool, rank: Rank) {
        // One file that takes more would push out everything else.
        let largest = self.most / 2;
        let most = if is_picture {
            self.picture.min(largest)
        } else {
            largest
        };
        if answer.body.len() > most {
            return;
        }
        let Some(good_for) = good_for(answer) else {
            return;
        };
        self.all.retain(|k| k.key != key && k.is_good());
        let mut answer = answer.clone();
        let is_for_all = is_for_all(&answer);
        if is_for_all && !self.is_short && good_for >= LONG_ENOUGH {
            self.owed.retain(|o| o.0 != key.front);
            self.owed.push((key.front.clone(), Instant::now()));
        }
        // A cookie is set by the server and not once more by what it has left
        // here.
        let is_cookie = |h: &(String, String)| h.0.to_ascii_lowercase().starts_with("set-cookie");
        answer.headers.retain(|h| !is_cookie(h));
        self.all.push(Kept {
            key,
            answer,
            since: (Instant::now(), SystemTime::now()),
            good_for,
            is_for_all,
            rank: match rank {
                Rank::First => 0,
                Rank::Font => 1,
                Rank::Usual | Rank::Later => 2,
                Rank::Seen | Rank::Picture => 3,
            },
        });
        self.make_room();
    }

    fn make_room(&mut self) {
        let mut all: usize = self.all.iter().map(Kept::size).sum();
        while all > self.most {
            all -= self.all.remove(0).size();
        }
    }

    /// What was written down on an earlier visit. What has come since is newer.
    pub(crate) fn join(&mut self, written: Vec<Kept>) {
        for kept in written.into_iter().rev() {
            if self.all.iter().all(|k| k.key != kept.key) {
                self.all.push(kept);
            }
        }
        self.make_room();
    }

    /// All of a site that may be written down. First what its pages cannot be
    /// shown without, and of that what was used last.
    pub(crate) fn of_site(&self, front: &str) -> Vec<&Kept> {
        let all = self.all.iter().rev();
        let mut all: Vec<_> = all
            .filter(|k| k.is_for_all && k.key.front == front)
            .collect();
        all.sort_by_key(|k| k.rank);
        all
    }

    /// A site of which something is to be written down, if nothing more has
    /// come for a while.
    pub(crate) fn owes(&mut self, after: Duration, may: impl Fn(&str) -> bool) -> Option<String> {
        let is_due = |o: &(String, Instant)| o.1.elapsed() >= after && may(&o.0);
        let at = self.owed.iter().position(is_due)?;
        Some(self.owed.remove(at).0)
    }

    pub(crate) fn clear(&mut self) {
        self.all = Vec::new();
        self.owed.clear();
        self.is_short = false;
    }

    /// Lets go of everything because memory is short.
    pub(crate) fn give_back(&mut self) {
        self.clear();
        self.is_short = true;
    }
}

/// Whether this is the design or the program of a site, as anybody gets it.
fn is_for_all(answer: &Answer) -> bool {
    let of = |name: &'static str| {
        let all = answer.headers.iter();
        all.filter(move |h| h.0.eq_ignore_ascii_case(name))
            .map(|h| h.1.trim().to_ascii_lowercase())
    };
    let kind = of("content-type").next().unwrap_or_default();
    let kind = kind.split(';').next().unwrap_or_default().trim();
    let fits = ["font/", "image/", "application/font", "application/x-font"];
    let fits = fits.iter().any(|f| kind.starts_with(f))
        || kind == "text/css"
        || kind == "application/vnd.ms-fontobject"
        || kind.ends_with("javascript");
    let is_private = |v: String| {
        let mut all = v.split(',');
        all.any(|rule| rule.trim().starts_with("private"))
    };
    fits && of("set-cookie").next().is_none() && !of("cache-control").any(is_private)
}

/// For how long the server lets this be used without asking it again. `None`
/// when it does not say, or when the next answer may be another one.
fn good_for(answer: &Answer) -> Option<Duration> {
    if answer.status != 200 {
        return None;
    }
    let of = |name: &'static str| {
        let all = answer.headers.iter();
        all.filter(move |h| h.0.eq_ignore_ascii_case(name))
            .map(|h| h.1.trim())
    };
    // All other headers are part of the key or the same for every request.
    let varies = |v: &str| v.eq_ignore_ascii_case("cookie") || v == "*";
    if of("vary")
        .flat_map(|v| v.split(','))
        .any(|v| varies(v.trim()))
    {
        return None;
    }
    let mut most = None;
    for rule in of("cache-control").flat_map(|v| v.split(',')) {
        let (name, value) = rule.split_once('=').unwrap_or((rule, ""));
        match &*name.trim().to_ascii_lowercase() {
            "no-store" | "no-cache" => return None,
            "max-age" => most = value.trim().trim_matches('"').parse::<u64>().ok(),
            _ => {}
        }
    }
    let date = |name| kobo_page::cookies::read_date(of(name).next()?);
    let until = || u64::try_from(date("expires")? - date("date")?).ok();
    // A server that says nothing leaves it to the browser. What has not changed
    // for ten days will hardly do so within one.
    let is_silent = || of("cache-control").chain(of("expires")).next().is_none();
    let guess = || {
        let age = u64::try_from(date("date")? - date("last-modified")?).ok()?;
        Some((age / 10).min(24 * 3600))
    };
    let most = most
        .or_else(until)
        .or_else(|| is_silent().then(guess).flatten())?;
    // What lies between may have had it for a while already.
    let age = of("age").next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let left = most.saturating_sub(age);
    // A year is the most that servers are to say.
    (left > 0).then(|| Duration::from_secs(left.min(365 * 24 * 3600)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(headers: &[(&str, &str)], size: usize) -> Answer {
        let own = |h: &(&str, &str)| (h.0.to_owned(), h.1.to_owned());
        Answer {
            status: 200,
            url: "https://example.com/a.css".into(),
            headers: headers.iter().map(own).collect(),
            body: vec![b'x'; size],
        }
    }
    fn key(front: &str, url: &str) -> Key {
        Key::of(front, &Request::get(url)).unwrap()
    }
    fn seconds(headers: &[(&str, &str)]) -> Option<u64> {
        good_for(&answer(headers, 1)).map(|d| d.as_secs())
    }

    #[test]
    fn an_answer_is_good_for_as_long_as_the_server_says() {
        assert_eq!(
            seconds(&[("Cache-Control", "public, max-age=600")]),
            Some(600)
        );
        assert_eq!(
            seconds(&[("cache-control", "max-age=\"600\""), ("Age", "60")]),
            Some(540)
        );
        let date = ("Date", "Sat, 26 Dec 2026 10:00:00 GMT");
        let expires = ("Expires", "Sat, 26 Dec 2026 11:00:00 GMT");
        assert_eq!(seconds(&[date, expires]), Some(3600));
        assert_eq!(
            seconds(&[expires, date, ("Cache-Control", "max-age=5")]),
            Some(5)
        );
        assert_eq!(seconds(&[date, ("Expires", "0")]), None);
        assert_eq!(seconds(&[]), None);
    }

    #[test]
    fn what_is_for_one_reader_or_for_once_is_not_used_again() {
        let long = ("Cache-Control", "max-age=600");
        for other in [
            ("Cache-Control", "no-cache"),
            ("Cache-Control", "No-Store"),
            ("Vary", "Accept-Encoding, Cookie"),
            ("Vary", "*"),
            ("Age", "600"),
        ] {
            assert_eq!(seconds(&[long, other]), None, "{other:?}");
        }
        assert_eq!(
            seconds(&[long, ("Vary", "Accept-Encoding, Origin")]),
            Some(600)
        );
        let mut request = Request::get("https://example.com/a.css");
        request.headers.push(("Range".into(), "bytes=1-".into()));
        assert!(Key::of("https://example.com", &request).is_none());
        request.headers.clear();
        request.method = "POST".into();
        assert!(Key::of("https://example.com", &request).is_none());
    }

    #[test]
    fn a_file_is_found_again_by_pages_of_the_same_site_only() {
        let mut fresh = Fresh::default();
        let long = answer(&[("Cache-Control", "max-age=600")], 9);
        let of = |front| key(front, "https://cdn.example/a.css");
        fresh.keep(of("https://one.example"), &long, false, Rank::Usual);
        assert_eq!(
            fresh.find(&of("https://one.example")).unwrap().body,
            long.body
        );
        assert!(fresh.find(&of("https://two.example")).is_none());
        fresh.clear();
        assert!(fresh.find(&of("https://one.example")).is_none());
    }

    #[test]
    fn a_file_that_came_with_a_cookie_is_kept_without_it() {
        let mut fresh = Fresh::default();
        let of = key("https://one.example", "https://one.example/a.css");
        let long = ("Cache-Control", "public, max-age=600");
        fresh.keep(
            of.clone(),
            &answer(&[("Set-Cookie", "a=1"), long], 9),
            false,
            Rank::Usual,
        );
        let headers = fresh.find(&of).unwrap().headers;
        assert_eq!(headers, [(long.0.to_owned(), long.1.to_owned())]);
    }

    #[test]
    fn what_a_silent_server_has_not_changed_for_long_is_good_for_a_while() {
        let date = ("Date", "Sat, 26 Dec 2026 10:00:00 GMT");
        let of = |day: &str| {
            let day = format!("{day} 10:00:00 GMT");
            let changed = ("Last-Modified", &*day);
            (
                seconds(&[date, changed]),
                seconds(&[date, changed, ("Cache-Control", "public")]),
            )
        };
        assert_eq!(of("Wed, 16 Dec 2026"), (Some(24 * 3600), None));
        assert_eq!(of("Fri, 25 Dec 2026"), (Some(8640), None));
        assert_eq!(of("Mon, 01 Jan 2024"), (Some(24 * 3600), None));
        assert_eq!(of("Sun, 27 Dec 2026"), (None, None));
    }

    #[test]
    fn the_file_that_was_used_longest_ago_makes_room() {
        let mut fresh = Fresh::default();
        let large = answer(&[("Cache-Control", "max-age=600")], 3 << 20);
        let of = |n: u8| key("https://one.example", &format!("https://one.example/{n}"));
        fresh.keep(of(1), &large, false, Rank::Usual);
        fresh.keep(of(2), &large, false, Rank::Usual);
        assert!(fresh.find(&of(1)).is_some());
        fresh.keep(of(3), &large, false, Rank::Usual);
        assert!(fresh.find(&of(2)).is_none());
        assert!(fresh.find(&of(1)).is_some() && fresh.find(&of(3)).is_some());
        // A large picture does not stay at all.
        fresh.keep(of(4), &large, true, Rank::Usual);
        assert!(fresh.find(&of(4)).is_none());
    }
}
