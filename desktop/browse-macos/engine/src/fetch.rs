//! Talks to servers. One exchange for each message, each on a thread of its
//! own; the broker says how many there are at a time.
//!
//! In:  `R` id, method, address, body, then names and values of headers; `K`
//!      id of one whose answer nobody wants any more.
//! Out: `H` id, shared, status, body, then names and values; or `X` id,
//!      shared, why not. `shared` is 1 when the host takes any number of
//!      requests over one connection.
//!
//! What stays open for a page is in [`crate::lines`].

use crate::lines::Lines;
use crate::wire::Msg;
use kobo_net::{exchange_framed, Asking, Exchange, Exchanged, SignIn, Verb};
use std::collections::HashMap;
use std::io::{stdin, stdout, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// The largest answer that is taken in.
const LARGEST: u32 = 48 << 20;

/// Files and connections that may be open at once. A program that is started
/// from the dock gets 256, and each request may need a connection.
const MOST_OPEN: u64 = 1024;

/// How long a server may say nothing before it is asked whether it is still
/// there, and again to answer that. Somebody is looking at a blank page.
const PATIENCE: std::time::Duration = std::time::Duration::from_millis(2500);

pub fn run() {
    use nix::sys::resource::{getrlimit, setrlimit, Resource::RLIMIT_NOFILE};
    kobo_net::be_patient_for(PATIENCE);
    kobo_net::look_names_up_with(crate::names::look_up);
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
            let answer = answer.map_or_else(
                |why| Msg::new(b'X', 0).num(id).num(shared).with(why),
                |answer| {
                    let mut out = Msg::new(b'H', 0).num(id).num(shared);
                    out.fields.extend(answer);
                    out
                },
            );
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
fn exchange(m: &Msg, stop: &AtomicBool) -> Result<Vec<Vec<u8>>, String> {
    let (method, url) = (m.text(1), m.text(2));
    let headers = m.pairs(4);
    let framed = framed(&method, &url, &headers)?;
    let mut exchange = Exchange::parse(&framed).ok_or("headers that may not be sent")?;
    if !m.bytes(3).is_empty() {
        let body = m.bytes(3).to_vec();
        exchange = exchange.with_bytes(body).ok_or("no body goes with this")?;
    }
    let framed =
        exchange_framed(&url, &exchange, LARGEST, true, stop).map_err(|e| format!("{e:?}"))?;
    let answer = Exchanged::parse(&framed).ok_or("an answer nobody can read")?;
    let mut out = vec![answer.status.to_string().into_bytes(), answer.body.to_vec()];
    for (name, value) in &answer.headers {
        // Each byte of a header is a character to the engine.
        let value: String = value.iter().map(|&b| char::from(b)).collect();
        out.extend([name.as_bytes().to_vec(), value.into_bytes()]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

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
