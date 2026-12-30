//! Talks to servers. One exchange for each message, each on a thread of its
//! own; the broker says how many there are at a time.
//!
//! In:  `R` id, method, address, body, then names and values of headers; `K`
//!      id of one whose answer nobody wants any more.
//! Out: `H` id, shared, status, body, then names and values; or `X` id,
//!      shared, why not. `shared` is 1 when the host takes any number of
//!      requests over one connection. A page comes piece by piece: `h` like
//!      `H` with an empty body, `[` id, bytes, and `]` id, why it ended early
//!      if it did.
//!
//! What stays open for a page is in [`crate::lines`].

use crate::lines::Lines;
use crate::wire::Msg;
use kobo_net::{exchange_arriving, Asking, Exchange, Exchanged, Piece, SignIn, Verb};
use std::collections::HashMap;
use std::io::{stdin, stdout, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// The largest answer that is taken in.
const LARGEST: u32 = 48 << 20;

/// More of a page, and that there is no more. The page gets these letters too,
/// so they are none that the window sends it.
pub const MORE: u8 = b'[';
pub const END: u8 = b']';
/// The number of the tab in a request for what somebody opens in one.
pub const OPENED: u32 = 1;
/// The same where the page is of use only as a whole, as for its source.
pub const OPENED_WHOLE: u32 = 2;
/// A file that is shorter is here before anybody looks for it.
const SHORT: u64 = 4 << 20;
/// Whether an answer with this head is shown in a tab, or is here at once. It
/// is not for one that is to be kept as a file.
fn is_for_a_page(head: &[u8]) -> bool {
    let head = String::from_utf8_lossy(head);
    let mut lines = head.split("\r\n");
    let status = lines.next().and_then(|l| l.split(' ').nth(1));
    let of = |name: &str| {
        let mut all = head.split("\r\n").skip(1).filter_map(|l| l.split_once(':'));
        let found = all.find(|h| h.0.eq_ignore_ascii_case(name));
        found.map_or(String::new(), |h| h.1.trim().to_ascii_lowercase())
    };
    let kind = of("content-type");
    let kind = kind.split(';').next().unwrap_or("").trim();
    let is_kept = of("content-disposition").starts_with("attachment");
    let is_shown = crate::broker::may_be_shown(kind) && !is_kept;
    let is_short = of("content-length").parse().is_ok_and(|n: u64| n < SHORT);
    !status.is_some_and(|s| s.starts_with('2')) || is_shown || is_short
}

/// Whether this is a page that can be shown while it comes.
fn is_shown_early(head: &Exchanged<'_>) -> bool {
    let of = |name: &str| {
        let value = String::from_utf8_lossy(head.header(name).unwrap_or(b"")).into_owned();
        value.trim().to_ascii_lowercase()
    };
    let kind = of("content-type");
    let kind = kind.split(';').next().unwrap_or("").trim();
    matches!(kind, "text/html" | "application/xhtml+xml")
        && !(300..400).contains(&head.status)
        && !of("content-disposition").starts_with("attachment")
}

/// Files and connections that may be open at once. A program that is started
/// from the dock gets 256, and each request may need a connection.
const MOST_OPEN: u64 = 1024;

/// How long a server may say nothing before it is asked whether it is still
/// there, and again to answer that. Somebody is looking at a blank page.
const PATIENCE: std::time::Duration = std::time::Duration::from_millis(2500);

pub fn run() {
    use nix::sys::resource::{getrlimit, setrlimit, Resource::RLIMIT_NOFILE};
    kobo_net::be_patient_for(PATIENCE);
    #[cfg(not(target_os = "linux"))]
    kobo_net::look_names_up_with(crate::names::look_up);
    #[cfg(target_os = "linux")]
    kobo_net::look_names_up_with(crate::linux::remote);
    if let Ok((_, most)) = getrlimit(RLIMIT_NOFILE) {
        let _ = setrlimit(RLIMIT_NOFILE, MOST_OPEN.min(most), most);
    }
    let under_way: Arc<Mutex<HashMap<u64, Arc<AtomicBool>>>> = Arc::default();
    let lines = Lines::new(|m| _ = m.send(&mut stdout().lock()));
    let mut from = BufReader::new(stdin());
    while let Ok(m) = Msg::read(&mut from) {
        if lines.hears(&m) {
            continue;
        }
        let id = m.get(0);
        let mut all = under_way.lock().unwrap_or_else(PoisonError::into_inner);
        if m.kind == b'K' {
            if let Some(stop) = all.get(&id) {
                stop.store(true, Ordering::SeqCst);
            }
            continue;
        }
        let stop: Arc<AtomicBool> = Arc::default();
        all.insert(id, Arc::clone(&stop));
        drop(all);
        let under_way = Arc::clone(&under_way);
        std::thread::spawn(move || {
            let answer = exchange(&m, &stop);
            let shared = u8::from(is_shared(&m.text(2)));
            let answer = match answer {
                Ok(Some(answer)) => {
                    let mut out = Msg::new(b'H', 0).num(id).num(shared);
                    out.fields.extend(answer);
                    out
                }
                Ok(None) => Msg::new(END, 0).num(id),
                Err((true, why)) => Msg::new(END, 0).num(id).with(why),
                Err((false, why)) => Msg::new(b'X', 0).num(id).num(shared).with(why),
            };
            under_way
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
            let _ = answer.send(&mut stdout().lock());
        });
    }
}

fn is_shared(url: &str) -> bool {
    kobo_net::parse(url).is_ok_and(|to| kobo_net::is_shared(&to.host, to.port))
}

/// The request as a frame of it goes through on a reader, with the same check.
///
/// What signs somebody in stands apart from the headers there, with the one
/// server that it is for. Without that nothing of a site works for those who
/// have an account, and many sites send such a line for everybody.
fn framed(method: &str, url: &str, headers: &[(String, String)]) -> Result<String, String> {
    let signs = |h: &&(String, String)| h.0.eq_ignore_ascii_case("authorization");
    let own = headers.iter().find(signs).filter(|h| !h.1.is_empty());
    let asking = Asking {
        verb: Verb::parse(method).ok_or("a method that is not known")?,
        headers: headers
            .iter()
            .filter(|h| !signs(h))
            .map(|h| (&*h.0, &*h.1))
            .collect(),
        body: "",
    };
    let framed = match own {
        Some((_, value)) => {
            let own = SignIn::of_page(url, value).ok_or("a sign-in that may not be sent")?;
            asking.framed_as(&own)
        }
        None => asking.framed(),
    };
    Ok(framed.ok_or("headers that may not be sent")?)
}

/// Status, body, and names and values of headers.
fn fields(answer: &Exchanged<'_>) -> Vec<Vec<u8>> {
    let mut out = vec![answer.status.to_string().into_bytes(), answer.body.to_vec()];
    for (name, value) in &answer.headers {
        // Each byte of a header is a character to the engine.
        let value: String = value.iter().map(|&b| char::from(b)).collect();
        out.extend([name.as_bytes().to_vec(), value.into_bytes()]);
    }
    out
}

/// The answer, or nothing when it was sent on as it came. An error says whether
/// a part of it was.
fn exchange(m: &Msg, stop: &AtomicBool) -> Result<Option<Vec<Vec<u8>>>, (bool, String)> {
    let mut has_begun = false;
    let done = exchange_with(m, stop, &mut has_begun);
    done.map_err(|why| (has_begun, why))
}
fn exchange_with(
    m: &Msg,
    stop: &AtomicBool,
    has_begun: &mut bool,
) -> Result<Option<Vec<Vec<u8>>>, String> {
    let (method, url) = (m.text(1), m.text(2));
    let headers = m.pairs(4);
    let framed = framed(&method, &url, &headers)?;
    let mut exchange = Exchange::parse(&framed).ok_or("headers that may not be sent")?;
    if !m.bytes(3).is_empty() {
        let body = m.bytes(3).to_vec();
        exchange = exchange.with_bytes(body).ok_or("no body goes with this")?;
    }
    // Of what somebody opens only the head is read where it is a file that takes
    // a while. The window fetches that one, and shows how far it is.
    if matches!(m.tab, OPENED | OPENED_WHOLE) {
        exchange = exchange.if_wanted(is_for_a_page);
    }
    let id: u64 = m.get(0);
    let shared = || u8::from(is_shared(&url));
    let mut listener = |piece: Piece<'_>| {
        let out = match piece {
            Piece::Head(head) if m.tab == OPENED && is_shown_early(head) => {
                *has_begun = true;
                let mut out = Msg::new(b'h', 0).num(id).num(shared());
                out.fields.extend(fields(head));
                out
            }
            Piece::Head(_) => return false,
            Piece::Body(bytes) => Msg::new(MORE, 0).num(id).with(bytes),
        };
        let _ = out.send(&mut stdout().lock());
        true
    };
    let framed = exchange_arriving(&url, exchange, LARGEST, stop, &mut listener);
    let Some(framed) = framed.map_err(|e| format!("{e:?}"))? else {
        return Ok(None);
    };
    let answer = Exchanged::parse(&framed).ok_or("an answer nobody can read")?;
    Ok(Some(fields(&answer)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_long_file_is_left_to_the_window() {
        let is =
            |rest: &str| is_for_a_page(format!("HTTP/1.1 200 OK\r\n{rest}\r\n\r\n").as_bytes());
        assert!(is("Content-Type: text/html; charset=utf-8"));
        assert!(is(
            "content-type: application/pdf\r\ncontent-length: 40000000"
        ));
        assert!(is("content-type: application/zip\r\ncontent-length: 5000"));
        assert!(!is(
            "content-type: application/zip\r\ncontent-length: 40000000"
        ));
        assert!(!is(
            "content-type: application/zip\r\ntransfer-encoding: chunked"
        ));
        assert!(!is(
            "content-type: text/plain\r\nContent-Disposition: Attachment; filename=a"
        ));
        assert!(is_for_a_page(
            b"HTTP/1.1 302 Found\r\ncontent-type: application/zip\r\n\r\n"
        ));
    }
    #[test]
    fn a_page_is_shown_while_it_comes_but_no_file_and_no_way_onward() {
        let is = |status: u16, headers: &[(&'static str, &'static [u8])]| {
            is_shown_early(&Exchanged {
                status,
                address: "https://a.test/",
                headers: headers.to_vec(),
                body: b"",
            })
        };
        let html = ("Content-Type", &b"Text/HTML; charset=utf-8"[..]);
        assert!(is(200, &[html]) && is(404, &[html]));
        assert!(!is(302, &[html]));
        assert!(!is(200, &[html, ("content-disposition", b"Attachment")]));
        assert!(!is(200, &[("content-type", b"application/pdf")]) && !is(200, &[]));
    }
    #[test]
    fn what_signs_somebody_in_is_sent_and_only_to_its_server() {
        let headers = [("accept", "*/*"), ("Authorization", "Bearer abc")];
        let headers = headers.map(|h| (h.0.to_string(), h.1.to_string()));
        let text = framed("GET", "https://a.test/x", &headers).unwrap();
        let read = Exchange::parse(&text).unwrap();
        assert!(read.signs_in() && read.asking.headers == [("accept", "*/*")]);
        assert!(read.may_go_to("https://a.test/y") && !read.may_go_to("https://b.test/x"));
        let text = framed("GET", "https://a.test/x", &headers[..1]).unwrap();
        assert!(!Exchange::parse(&text).unwrap().signs_in());
        // What only we may write is refused as before.
        let own = [("Host".to_string(), "b.test".to_string())];
        assert!(framed("GET", "https://a.test/x", &own).is_err());
    }
}
