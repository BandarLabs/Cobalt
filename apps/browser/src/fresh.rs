//! What sites have sent and said may be used again: style sheets, scripts,
//! fonts and small pictures.
//!
//! The pages of a site share most of their files, and over a slow radio each
//! one costs seconds. A server says with `Cache-Control` or `Expires` for how
//! long an answer stays good, and for so long the next page has it at once. It
//! stays in memory until Browse is closed and is gone before that when memory
//! is short; what may be there for the next visit is written down by
//! `shelved.rs`.
//!
//! After that time the server is asked whether the file has changed. Most have
//! not, and then only a few words come instead of the whole file.

use crate::jar::Answer;
use kobo_page::net::{Rank, Request};
use std::time::{Duration, Instant, SystemTime};

/// For all sites together, on a reader.
const MOST: usize = 8 << 20;
/// Pictures are many and large, and are kept once more as they are shown.
const PICTURE: usize = 128 << 10;
/// What is not good for this long is not worth writing down for another visit.
pub(crate) const LONG_ENOUGH: Duration = Duration::from_secs(600);
const A_DAY: Duration = Duration::from_secs(24 * 3600);
/// The longest mark of a file that is sent back to its server.
const MARK: usize = 256;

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
        // Which page of a site it is for makes no other file of it. Where that
        // matters the server says so, and then it is not kept.
        let is_page = |h: &&(String, String)| h.0.eq_ignore_ascii_case("referer");
        let headers = request.headers.iter().filter(|h| !is_page(h));
        fits.then(|| Self {
            front: front.to_owned(),
            url: request.url.clone(),
            from: request.from.clone(),
            credentials: request.credentials,
            headers: headers.cloned().collect(),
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
    /// A page has wanted it since Browse was opened.
    is_used: bool,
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
            is_used: false,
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
    /// Whether it can still save sending the file.
    pub(crate) fn is_of_use(&self) -> bool {
        self.is_good() || self.is_of_use_later()
    }
    /// Whether that is so also when its time is over.
    pub(crate) fn is_of_use_later(&self) -> bool {
        !questions(&self.answer).is_empty()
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
        let at = self.at(key).filter(|&at| self.all[at].is_good())?;
        Some(self.used(at))
    }

    fn at(&self, key: &Key) -> Option<usize> {
        self.all.iter().position(|k| k.key == *key)
    }

    fn used(&mut self, at: usize) -> Answer {
        let mut kept = self.all.remove(at);
        kept.is_used = true;
        let answer = kept.answer.clone();
        self.all.push(kept);
        answer
    }

    /// The headers that ask a server whether its file has changed since. There
    /// are none when it has to send it in any case.
    pub(crate) fn questions(&self, key: &Key) -> Vec<(&'static str, String)> {
        let kept = self.at(key).map(|at| &self.all[at].answer);
        kept.map_or_else(Vec::new, questions)
    }

    /// The server says that the file is the same as before. What it says about
    /// it now takes the place of what it said then. `None` when the file is
    /// not here any more.
    pub(crate) fn is_the_same(&mut self, key: &Key, said: &Answer) -> Option<Answer> {
        let at = self.at(key)?;
        let kept = &mut self.all[at];
        let is_of_the_file = |name: &str| {
            let name = name.to_ascii_lowercase();
            let others = ["content-", "set-cookie", "transfer-encoding"];
            !others.iter().any(|o| name.starts_with(o))
        };
        let is = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        // How long it had been under way was true of the answer before.
        let old = |name: &str| is(name, "age") || said.headers.iter().any(|h| is(&h.0, name));
        let all = &mut kept.answer.headers;
        all.retain(|h| !(is_of_the_file(&h.0) && old(&h.0)));
        let new = said.headers.iter().filter(|h| is_of_the_file(&h.0));
        all.extend(new.cloned());
        kept.since = (Instant::now(), SystemTime::now());
        let good_for = good_for(&kept.answer);
        kept.good_for = good_for.unwrap_or_default();
        kept.is_for_all &= is_for_all(&kept.answer);
        // Writing it down is worth it if that saves the question for a while.
        let is_owed = kept.is_for_all && kept.good_for >= A_DAY;
        let answer = self.used(at);
        if good_for.is_none() {
            self.all.pop();
        } else if is_owed {
            self.owe(&key.front);
        }
        Some(answer)
    }

    fn owe(&mut self, front: &str) {
        if !self.is_short {
            self.owed.retain(|o| o.0 != front);
            self.owed.push((front.to_owned(), Instant::now()));
        }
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
        self.all.retain(|k| k.key != key && k.is_of_use());
        let mut answer = answer.clone();
        let is_for_all = is_for_all(&answer);
        if is_for_all && (good_for >= LONG_ENOUGH || !questions(&answer).is_empty()) {
            self.owe(&key.front);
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
            is_used: true,
        });
        self.make_room();
    }

    fn make_room(&mut self) {
        let mut all: usize = self.all.iter().map(Kept::size).sum();
        while all > self.most {
            let at = self.all.iter().position(|k| !k.is_good()).unwrap_or(0);
            all -= self.all.remove(at).size();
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

    /// All of a site that may be written down. First what has been wanted on
    /// this visit, as a site gives its files new names when they change. Of
    /// that first what its pages cannot be shown without, and then what was
    /// used last.
    pub(crate) fn of_site(&self, front: &str) -> Vec<&Kept> {
        let all = self.all.iter().rev();
        let mut all: Vec<_> = all
            .filter(|k| k.is_for_all && k.key.front == front)
            .collect();
        all.sort_by_key(|k| (!k.is_used, k.rank));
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

/// What asks a server whether this is still what it would send.
fn questions(answer: &Answer) -> Vec<(&'static str, String)> {
    let asks = [
        ("etag", "If-None-Match"),
        ("last-modified", "If-Modified-Since"),
    ];
    let question = |(said, ask): (&str, &'static str)| {
        let mut all = answer.headers.iter();
        let mark = &all.find(|h| h.0.eq_ignore_ascii_case(said))?.1;
        let is_plain = mark.bytes().all(|b| matches!(b, b' '..=b'~'));
        let fits = is_plain && (1..=MARK).contains(&mark.len());
        fits.then(|| (ask, mark.clone()))
    };
    asks.into_iter().filter_map(question).collect()
}

/// For how long the server lets this be used without asking it again. It is no
/// time at all when it is to be asked each time. `None` when keeping it is of
/// no use, or when the next answer may be another one.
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
    let varies = |v: &str| {
        let by = ["cookie", "referer", "*"];
        by.iter().any(|b| v.eq_ignore_ascii_case(b))
    };
    if of("vary")
        .flat_map(|v| v.split(','))
        .any(|v| varies(v.trim()))
    {
        return None;
    }
    let (mut most, mut is_asked) = (None, false);
    for rule in of("cache-control").flat_map(|v| v.split(',')) {
        let (name, value) = rule.split_once('=').unwrap_or((rule, ""));
        match &*name.trim().to_ascii_lowercase() {
            "no-store" => return None,
            "no-cache" => is_asked = true,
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
        .or_else(|| is_silent().then(guess).flatten())
        .filter(|_| !is_asked)
        .unwrap_or(0);
    // What lies between may have had it for a while already.
    let age = of("age").next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let left = most.saturating_sub(age);
    // A year is the most that servers are to say.
    let is_of_use = left > 0 || !questions(answer).is_empty();
    is_of_use.then(|| Duration::from_secs(left.min(365 * 24 * 3600)))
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
    fn what_has_not_changed_is_used_again_with_what_the_server_says_now() {
        let mark = ("ETag", "\"a1\"");
        let mut fresh = Fresh::default();
        let of = key("https://example.com", "https://example.com/a.css");
        let asks = [
            ("Cache-Control", "no-cache"),
            mark,
            ("Age", "7"),
            ("X-Own", "1"),
        ];
        fresh.keep(of.clone(), &answer(&asks, 9), false, Rank::First);
        // It is never used without asking first.
        assert!(fresh.find(&of).is_none());
        assert_eq!(
            fresh.questions(&of),
            [("If-None-Match", "\"a1\"".to_owned())]
        );
        let mut said = answer(
            &[("cache-control", "max-age=60"), ("Content-Length", "0")],
            0,
        );
        said.status = 304;
        let same = fresh.is_the_same(&of, &said).unwrap();
        assert_eq!((same.status, same.body.len()), (200, 9));
        let names: Vec<_> = same.headers.iter().map(|h| &*h.0).collect();
        assert_eq!(names, ["ETag", "X-Own", "cache-control"]);
        assert!(fresh.find(&of).is_some());
        // It may say by now that nothing of it is to be kept.
        said.headers = vec![("Cache-Control".into(), "no-store".into())];
        assert!(fresh.is_the_same(&of, &said).is_some());
        assert!(fresh.is_the_same(&of, &said).is_none());
        assert!(fresh.questions(&of).is_empty());
    }

    #[test]
    fn a_mark_that_cannot_be_sent_back_is_no_question() {
        let long = "x".repeat(MARK + 1);
        for mark in ["", "\u{e9}", "a\r\nb", &long] {
            assert_eq!(
                seconds(&[("ETag", mark), ("Cache-Control", "no-cache")]),
                None
            );
        }
        let old = ("Last-Modified", "Sat, 26 Dec 2026 10:00:00 GMT");
        assert_eq!(seconds(&[old, ("Cache-Control", "max-age=0")]), Some(0));
        assert_eq!(seconds(&[old, ("Cache-Control", "no-store")]), None);
        assert_eq!(seconds(&[old, ("Vary", "Cookie")]), None);
    }

    #[test]
    fn what_is_for_one_reader_or_for_once_is_not_used_again() {
        let long = ("Cache-Control", "max-age=600");
        for other in [
            ("Cache-Control", "no-cache"),
            ("Cache-Control", "No-Store"),
            ("Vary", "Accept-Encoding, Cookie"),
            ("Vary", "*"),
            ("Vary", "referer"),
            ("Age", "600"),
        ] {
            assert_eq!(seconds(&[long, other]), None, "{other:?}");
        }
        assert_eq!(
            seconds(&[long, ("Vary", "Accept-Encoding, Origin")]),
            Some(600)
        );
        let mut request = Request::get("https://example.com/a.css");
        let of = |request: &Request| Key::of("https://example.com", request);
        let plain = of(&request);
        let page = "https://example.com/page";
        request.headers.push(("Referer".into(), page.into()));
        assert!(plain.is_some() && of(&request) == plain);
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
        assert_eq!(of("Wed, 16 Dec 2026"), (Some(24 * 3600), Some(0)));
        assert_eq!(of("Fri, 25 Dec 2026"), (Some(8640), Some(0)));
        assert_eq!(of("Mon, 01 Jan 2024"), (Some(24 * 3600), Some(0)));
        assert_eq!(of("Sun, 27 Dec 2026"), (Some(0), Some(0)));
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
