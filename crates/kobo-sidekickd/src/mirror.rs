//! What this computer is showing, held for the reader to fetch.
//!
//! Mirror on the reader shows the page in front of the owner on the
//! computer: a book when there is something to read, a picture when there is
//! not. Whatever watches the screen hands each page to this helper over
//! loopback, and the reader asks for it over TLS, the way it asks for
//! everything else.
//!
//! Only the newest page is kept. A reader that was asleep while the owner
//! went through ten tabs wants the tab they are on, and a queue of the other
//! nine would make it flash its way through them. Nothing is written to disk:
//! what somebody was looking at is nobody's business once it is off the
//! screen, and a helper that is stopped forgets it.
//!
//! A page and a place in it are separate things. Scrolling on the computer
//! changes the place many times for one page, so a reader that already holds
//! the page is told the new place alone, in a few hundred bytes.

use crate::http::{respond_json, Request};
use kobo_json::{ObjectBuilder, Value};
use kobo_mirror_format::{join, split, Header, Wish, MOST_BYTES};
use std::collections::VecDeque;
use std::io::Write;
use std::net::IpAddr;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The longest either side is held waiting for something to change.
const LONGEST_WAIT: Duration = Duration::from_secs(25);

/// Taps kept for the computer. A tap is only worth anything while the owner
/// is looking at the picture they tapped, so an old one is dropped rather
/// than acted on late.
const MOST_TAPS: usize = 4;

/// How long since the reader last asked before Mirror counts as closed there.
///
/// The reader holds a request open for up to [`LONGEST_WAIT`] and asks again
/// at once, so silence past this is a reader that has put Mirror away. The
/// computer stops reading the screen then, which is the point of knowing.
const WATCHING_FOR: Duration = Duration::from_secs(40);

/// One page as it was handed over.
#[derive(Clone)]
struct Page {
    /// Names the content. The same page scrolled is the same id.
    id: String,
    /// The header as it came, sent on to the reader untouched.
    header: Value,
    body: Arc<Vec<u8>>,
}

/// Something asked for on the reader, and where the reader was then. What is
/// put among its owner's books goes back to the one that asked.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Tap {
    wish: Wish,
    from: Option<IpAddr>,
}

/// A tap and the count it was noticed at.
///
/// The computer says how far it has heard, and a tap is kept until that is
/// past it. Handing one to whoever is waiting loses it when the program that
/// was waiting has been restarted: its request stands here for some seconds
/// after it, and would be given the tap with nobody left to hear.
struct Numbered {
    at: u64,
    tap: Tap,
}

#[derive(Default)]
struct State {
    page: Option<Page>,
    /// Counts every change the reader could be told about.
    sequence: u64,
    /// The last thing the computer had to say to the reader, and the count it
    /// was said at, so that it is heard once.
    word: Option<(u64, String)>,
    taps: VecDeque<Numbered>,
    /// Counts taps and comings and goings, for the computer's side.
    noticed: u64,
    seen: Option<Instant>,
    /// Whether the computer has been told the reader is watching.
    watching: bool,
    /// When whatever watches the screen last asked what was tapped.
    listened: Option<Instant>,
}

#[derive(Default)]
pub struct Mirror {
    state: Mutex<State>,
    changed: Condvar,
}

/// Why a page handed over was not taken.
#[derive(Debug, Eq, PartialEq)]
pub enum Refused {
    NotAPage,
    TooLarge,
    /// A place in a page this helper does not hold, which happens when it was
    /// restarted. The computer sends the page again.
    Unknown,
}

impl Mirror {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A thread that panicked while holding the lock leaves a page that is
    /// still a whole page: every change here is one assignment.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes a page, or a new place in the page already held.
    ///
    /// # Errors
    ///
    /// [`Refused`] when the bytes are not a page, are too many, or name a
    /// place in a page that is not here.
    pub fn show(&self, bytes: &[u8]) -> Result<u64, Refused> {
        if bytes.len() > MOST_BYTES {
            return Err(Refused::TooLarge);
        }
        let (header, body) = split(bytes).ok_or(Refused::NotAPage)?;
        let id = Header::from_value(&header).ok_or(Refused::NotAPage)?.id;
        let mut state = self.lock();
        let body = if body.is_empty() {
            match state.page.as_ref().filter(|page| page.id == id) {
                Some(page) => Arc::clone(&page.body),
                None => return Err(Refused::Unknown),
            }
        } else {
            Arc::new(body.to_vec())
        };
        state.page = Some(Page { id, header, body });
        state.sequence += 1;
        let sequence = state.sequence;
        drop(state);
        self.changed.notify_all();
        Ok(sequence)
    }

    /// Forgets the page, which the reader is told about.
    pub fn clear(&self) {
        let mut state = self.lock();
        if state.page.take().is_some() {
            state.sequence += 1;
        }
        state.taps.clear();
        drop(state);
        self.changed.notify_all();
    }

    /// Has something said on the reader about what it asked for.
    pub fn say(&self, word: &str) {
        let mut state = self.lock();
        state.sequence += 1;
        state.word = Some((state.sequence, word.to_owned()));
        drop(state);
        self.changed.notify_all();
    }

    /// The page after `since`, waiting up to `wait` for one, with its body
    /// left out when it is one of the pages the reader says it holds.
    fn after(&self, since: u64, held: &str, wait: Duration) -> Vec<u8> {
        let until = Instant::now() + wait;
        let mut state = self.lock();
        state.arrived();
        self.changed.notify_all();
        loop {
            // A helper that was restarted counts from nothing again, so a
            // reader ahead of it is behind it.
            if state.sequence != since {
                break;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        state.arrived();
        let mut envelope = ObjectBuilder::new()
            .set("seq", state.sequence.to_string())
            .set("heard", state.is_heard());
        if let Some((_, word)) = state.word.as_ref().filter(|(at, _)| *at > since) {
            envelope = envelope.set("word", word.as_str());
        }
        if state.sequence == since {
            return join(&envelope.set("same", true).build(), &[]);
        }
        let Some(page) = state.page.clone() else {
            return join(&envelope.set("nothing", true).build(), &[]);
        };
        drop(state);
        let whole = !held.split(',').any(|held| held == page.id);
        join(
            &envelope
                .set("whole", whole)
                .set("page", page.header)
                .build(),
            if whole { &page.body } else { &[] },
        )
    }

    /// Passes a tap on, and says whether anything here is listening for it. A
    /// page put up by one command has nothing behind it to open its links.
    fn tap(&self, tap: Tap) -> bool {
        let mut state = self.lock();
        state.arrived();
        if !state.is_heard() {
            return false;
        }
        if state.taps.len() == MOST_TAPS {
            state.taps.pop_front();
        }
        state.noticed += 1;
        let at = state.noticed;
        state.taps.push_back(Numbered { at, tap });
        drop(state);
        self.changed.notify_all();
        true
    }

    /// What the computer needs to know: whether anybody is watching, and what
    /// they tapped after `since`. Waits up to `wait` for either to change.
    fn news(&self, since: u64, wait: Duration) -> Value {
        let until = Instant::now() + wait;
        let mut state = self.lock();
        loop {
            state.listened = Some(Instant::now());
            state.departed();
            if state.noticed != since {
                break;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            // Leaving is noticed by the clock and not by a request, so the
            // wait is cut short enough to notice it.
            state = self
                .changed
                .wait_timeout(state, left.min(Duration::from_secs(2)))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        // A program that has only just started has heard of nothing, and says
        // so with a count that has not been reached. What was tapped before
        // it came was not meant for it.
        let taps = state
            .taps
            .iter()
            .filter(|kept| kept.at > since)
            .map(|kept| {
                let from = kept.tap.from.map(|from| from.to_string());
                ObjectBuilder::new()
                    .set("wish", kept.tap.wish.to_value())
                    .set("from", from.unwrap_or_default())
                    .build()
            })
            .collect();
        if since <= state.noticed {
            state.taps.retain(|kept| kept.at > since);
        }
        ObjectBuilder::new()
            .set("noticed", state.noticed.to_string())
            .set("watching", state.watching)
            .set("holding", state.page.is_some())
            .set("taps", Value::Array(taps))
            .build()
    }
}

impl State {
    /// Whether whatever watches the screen is there to hear what is tapped.
    fn is_heard(&self) -> bool {
        self.listened
            .is_some_and(|listened| listened.elapsed() <= WATCHING_FOR)
    }

    fn arrived(&mut self) {
        self.seen = Some(Instant::now());
        if !self.watching {
            self.watching = true;
            self.noticed += 1;
        }
    }

    fn departed(&mut self) {
        let gone = self.seen.is_none_or(|seen| seen.elapsed() > WATCHING_FOR);
        if self.watching && gone {
            self.watching = false;
            self.noticed += 1;
        }
    }
}

fn wait_in(request: &Request) -> Duration {
    request
        .query("wait")
        .and_then(|value| value.parse().ok())
        .map_or(LONGEST_WAIT, Duration::from_secs)
        .min(LONGEST_WAIT)
}

fn number(request: &Request, name: &str) -> u64 {
    request
        .query(name)
        .and_then(|value| value.parse().ok())
        .unwrap_or_default()
}

/// The reader's side: `GET /mirror` for the page, `POST /mirror/tap` for a
/// touch on it. `from` is where the reader is.
pub fn reader_route(
    mirror: &Mirror,
    pairing: &str,
    from: Option<IpAddr>,
    request: &Request,
    stream: &mut impl Write,
) {
    if request.query("token") != Some(pairing) {
        respond_json(stream, 403, "Forbidden", "{}");
        return;
    }
    match (request.method.as_str(), request.path()) {
        ("GET", "/mirror") => {
            let held = request.query("page").unwrap_or_default();
            let bytes = mirror.after(number(request, "seq"), held, wait_in(request));
            respond_bytes(stream, &bytes);
        }
        ("POST", "/mirror/tap") => {
            let Some(wish) = body_of(request).as_ref().and_then(Wish::from_value) else {
                respond_json(stream, 400, "Bad Request", "{}");
                return;
            };
            if mirror.tap(Tap { wish, from }) {
                respond_json(stream, 200, "OK", "{}");
            } else {
                respond_json(stream, 503, "Service Unavailable", "{}");
            }
        }
        _ => respond_json(stream, 404, "Not Found", "{}"),
    }
}

fn body_of(request: &Request) -> Option<Value> {
    kobo_json::parse(std::str::from_utf8(&request.body).ok()?).ok()
}

/// The computer's side, on loopback.
///
/// Loopback is open to every program here, and a web page can make a browser
/// post to it, so this asks for the pairing code as well. The code is in a
/// file only the owner can read, which is where the caller gets it.
pub fn local_route(mirror: &Mirror, pairing: &str, request: &Request, stream: &mut impl Write) {
    if request.query("token") != Some(pairing) {
        respond_json(stream, 403, "Forbidden", "{}");
        return;
    }
    match (request.method.as_str(), request.path()) {
        ("POST", "/mirror/show") => match mirror.show(&request.body) {
            Ok(sequence) => {
                let reply = ObjectBuilder::new()
                    .set("seq", sequence.to_string())
                    .build();
                respond_json(stream, 200, "OK", &reply.to_json());
            }
            Err(Refused::NotAPage) => respond_json(stream, 400, "Bad Request", "{}"),
            Err(Refused::TooLarge) => respond_json(stream, 413, "Too Large", "{}"),
            Err(Refused::Unknown) => respond_json(stream, 409, "Conflict", "{}"),
        },
        ("POST", "/mirror/say") => {
            let body = body_of(request);
            let word = body.as_ref().and_then(|body| body.get("word"));
            if let Some(word) = word.and_then(Value::as_str) {
                mirror.say(word);
            }
            respond_json(stream, 200, "OK", "{}");
        }
        ("POST", "/mirror/clear") => {
            mirror.clear();
            respond_json(stream, 200, "OK", "{}");
        }
        ("GET", "/mirror/news") => {
            let news = mirror.news(number(request, "noticed"), wait_in(request));
            respond_json(stream, 200, "OK", &news.to_json());
        }
        _ => respond_json(stream, 404, "Not Found", "{}"),
    }
}

fn respond_bytes(stream: &mut impl Write, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(id: &str, place: &str, body: &[u8]) -> Vec<u8> {
        join(
            &ObjectBuilder::new()
                .set("id", id)
                .set("kind", "book")
                .set("place", place)
                .build(),
            body,
        )
    }

    fn get(target: &str) -> Request {
        Request {
            method: "GET".to_owned(),
            target: target.to_owned(),
            body: Vec::new(),
        }
    }

    fn post(target: &str, body: &[u8]) -> Request {
        Request {
            method: "POST".to_owned(),
            target: target.to_owned(),
            body: body.to_vec(),
        }
    }

    fn field(header: &Value, name: &str) -> Option<bool> {
        header.get(name).and_then(Value::as_bool)
    }

    #[test]
    fn a_reader_is_sent_the_page_in_front_and_not_the_ones_before_it() {
        let mirror = Mirror::new();
        mirror.show(&page("first", "", b"one")).expect("taken");
        mirror.show(&page("second", "", b"two")).expect("taken");
        let answer = mirror.after(0, "", Duration::ZERO);
        let (header, body) = split(&answer).expect("a page");
        assert_eq!(body, b"two");
        assert_eq!(field(&header, "whole"), Some(true));
    }

    #[test]
    fn scrolling_sends_the_new_place_without_sending_the_page_again() {
        let mirror = Mirror::new();
        let first = mirror.show(&page("story", "top", b"words")).expect("taken");
        mirror.show(&page("story", "middle", b"")).expect("taken");
        let answer = mirror.after(first, "story", Duration::ZERO);
        let (header, body) = split(&answer).expect("a page");
        assert!(body.is_empty());
        assert_eq!(field(&header, "whole"), Some(false));
        let place = header.get("page").and_then(|page| page.get("place"));
        assert_eq!(place.and_then(Value::as_str), Some("middle"));
    }

    #[test]
    fn a_page_the_reader_kept_from_before_is_not_sent_to_it_again() {
        let mirror = Mirror::new();
        mirror.show(&page("story", "top", b"words")).expect("taken");
        for (held, whole) in [("other,story", false), ("other,stor", true), ("", true)] {
            let answer = mirror.after(0, held, Duration::ZERO);
            let (header, body) = split(&answer).expect("a page");
            assert_eq!(field(&header, "whole"), Some(whole), "{held}");
            assert_eq!(body.is_empty(), !whole);
        }
    }

    #[test]
    fn a_reader_that_missed_the_page_is_sent_all_of_it_with_the_newest_place() {
        let mirror = Mirror::new();
        mirror.show(&page("story", "top", b"words")).expect("taken");
        mirror.show(&page("story", "middle", b"")).expect("taken");
        let answer = mirror.after(0, "", Duration::ZERO);
        let (_, body) = split(&answer).expect("a page");
        assert_eq!(body, b"words");
    }

    #[test]
    fn a_place_in_a_page_the_helper_never_had_asks_for_the_page() {
        assert_eq!(
            Mirror::new().show(&page("story", "middle", b"")),
            Err(Refused::Unknown)
        );
    }

    #[test]
    fn a_reader_with_the_newest_page_waits_and_is_told_nothing_changed() {
        let mirror = Mirror::new();
        let sequence = mirror.show(&page("story", "", b"words")).expect("taken");
        let answer = mirror.after(sequence, "story", Duration::from_millis(20));
        let (header, body) = split(&answer).expect("an answer");
        assert_eq!(field(&header, "same"), Some(true));
        assert!(body.is_empty());
    }

    #[test]
    fn a_waiting_reader_is_woken_by_a_page_and_not_left_to_the_end_of_its_wait() {
        let mirror = Arc::new(Mirror::new());
        let shown = Arc::clone(&mirror);
        let started = Instant::now();
        let waiting = std::thread::spawn(move || mirror.after(0, "", Duration::from_secs(20)));
        std::thread::sleep(Duration::from_millis(30));
        shown.show(&page("story", "", b"words")).expect("taken");
        let answer = waiting.join().expect("answered");
        assert_eq!(split(&answer).expect("a page").1, b"words");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_reader_ahead_of_a_restarted_helper_is_sent_what_it_holds_now() {
        let mirror = Mirror::new();
        mirror.show(&page("story", "", b"words")).expect("taken");
        let answer = mirror.after(900, "", Duration::from_secs(5));
        assert_eq!(split(&answer).expect("a page").1, b"words");
    }

    #[test]
    fn turning_it_off_tells_the_reader_there_is_nothing_to_show() {
        let mirror = Mirror::new();
        let sequence = mirror.show(&page("story", "", b"words")).expect("taken");
        mirror.clear();
        let answer = mirror.after(sequence, "story", Duration::ZERO);
        let (header, _) = split(&answer).expect("an answer");
        assert_eq!(field(&header, "nothing"), Some(true));
    }

    #[test]
    fn the_computer_hears_of_a_tap_once_and_of_somebody_watching() {
        let mirror = Mirror::new();
        assert_eq!(
            field(&mirror.news(0, Duration::ZERO), "watching"),
            Some(false)
        );
        let mut out = Vec::new();
        reader_route(
            &mirror,
            "code",
            "192.168.1.40".parse().ok(),
            &post(
                "/mirror/tap?token=code",
                br#"{"do":"read","page":"desk","section":"window-4"}"#,
            ),
            &mut out,
        );
        let news = mirror.news(0, Duration::ZERO);
        assert_eq!(field(&news, "watching"), Some(true));
        let taps = news.get("taps").and_then(Value::as_array).expect("taps");
        assert_eq!(taps.len(), 1);
        assert_eq!(
            taps[0].get("wish").and_then(Wish::from_value),
            Some(Wish::Read {
                page: "desk".to_owned(),
                section: "window-4".to_owned(),
            })
        );
        // Where it came from, which is where a page it asks to keep goes.
        assert_eq!(
            taps[0].get("from").and_then(Value::as_str),
            Some("192.168.1.40")
        );
        let heard = news
            .get("noticed")
            .and_then(Value::as_str)
            .and_then(|count| count.parse().ok())
            .expect("a count");
        let again = mirror.news(heard, Duration::ZERO);
        assert_eq!(
            again.get("taps").and_then(Value::as_array).map(<[_]>::len),
            Some(0)
        );
    }

    #[test]
    fn a_tap_is_not_lost_to_the_request_of_a_program_that_has_gone() {
        let mirror = Mirror::new();
        let count = |news: &Value| -> u64 {
            let count = news.get("noticed").and_then(Value::as_str);
            count.and_then(|count| count.parse().ok()).expect("a count")
        };
        let taps = |news: &Value| news.get("taps").and_then(Value::as_array).map(<[_]>::len);
        let gone = count(&mirror.news(u64::MAX, Duration::ZERO));
        let here = count(&mirror.news(u64::MAX, Duration::ZERO));
        mirror.tap(Tap {
            wish: Wish::Keep {
                key: "story".to_owned(),
            },
            from: None,
        });
        assert_eq!(taps(&mirror.news(gone, Duration::ZERO)), Some(1));
        assert_eq!(taps(&mirror.news(here, Duration::ZERO)), Some(1));
        // One that starts now was not there when it was tapped.
        assert_eq!(taps(&mirror.news(u64::MAX, Duration::ZERO)), Some(0));
    }

    #[test]
    fn a_tap_with_nothing_here_to_act_on_it_is_not_said_to_have_been_taken() {
        let mirror = Mirror::new();
        let ask = || {
            let mut out = Vec::new();
            let request = post("/mirror/tap?token=code", br#"{"do":"keep","key":"story"}"#);
            reader_route(&mirror, "code", None, &request, &mut out);
            String::from_utf8(out).expect("text")
        };
        assert!(ask().starts_with("HTTP/1.1 503"));
        let heard = || kobo_mirror_format::is_heard(&mirror.after(0, "", Duration::ZERO));
        assert!(!heard(), "so the reader does not offer to ask");
        mirror.news(0, Duration::ZERO);
        assert!(heard());
        assert!(ask().starts_with("HTTP/1.1 200"));
    }

    #[test]
    fn a_word_for_the_reader_reaches_one_that_is_waiting_and_is_said_once() {
        let mirror = Mirror::new();
        let sequence = mirror.show(&page("story", "", b"words")).expect("taken");
        mirror.say("Saved.");
        let answer = mirror.after(sequence, "story", Duration::ZERO);
        assert_eq!(kobo_mirror_format::word(&answer).as_deref(), Some("Saved."));
        let (header, body) = split(&answer).expect("a page");
        assert!(body.is_empty(), "the page is not sent again for it");
        let heard = header
            .get("seq")
            .and_then(Value::as_str)
            .and_then(|count| count.parse().ok())
            .expect("a count");
        mirror
            .show(&page("story", "further on", b""))
            .expect("taken");
        let answer = mirror.after(heard, "story", Duration::ZERO);
        assert_eq!(kobo_mirror_format::word(&answer), None);
    }

    #[test]
    fn a_tap_that_names_no_section_is_refused() {
        let mut out = Vec::new();
        let request = post(
            "/mirror/tap?token=code",
            br#"{"do":"read","page":"desk","section":""}"#,
        );
        reader_route(&Mirror::new(), "code", None, &request, &mut out);
        assert!(out.starts_with(b"HTTP/1.1 400"));
    }

    #[test]
    fn neither_side_is_answered_without_the_pairing_code() {
        let mirror = Mirror::new();
        mirror
            .show(&page("story", "", b"private words"))
            .expect("taken");
        for target in ["/mirror?wait=0", "/mirror?wait=0&token=wrong"] {
            let mut out = Vec::new();
            reader_route(&mirror, "code", None, &get(target), &mut out);
            assert!(out.starts_with(b"HTTP/1.1 403"), "{target}");
        }
        let mut out = Vec::new();
        local_route(
            &mirror,
            "code",
            &post("/mirror/show", &page("x", "", b"y")),
            &mut out,
        );
        assert!(out.starts_with(b"HTTP/1.1 403"));
    }

    #[test]
    fn a_page_that_is_too_large_or_is_not_one_is_refused() {
        let mirror = Mirror::new();
        assert_eq!(mirror.show(b"GET / HTTP/1.1"), Err(Refused::NotAPage));
        assert_eq!(mirror.show(b"CBM1\xff\xff\xff\xff"), Err(Refused::NotAPage));
        assert_eq!(mirror.show(&page("", "", b"y")), Err(Refused::NotAPage));
        assert_eq!(
            mirror.show(&vec![0; MOST_BYTES + 1]),
            Err(Refused::TooLarge)
        );
    }
}
