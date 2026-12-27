//! The connections that pages keep open, over which both sides say something
//! at any time, in the process that talks to servers.
//!
//! The work is done by the same code as on a reader, [`kobo_net::sockets`].
//! What is here gives each connection a name of its page's and hands on what
//! comes. A connection has a set of its own, so that one page that opens many
//! takes no place from another.
//!
//! In:  `(` page, id, address, then names and values of headers; `>` page, id,
//!      `t` or `b`, message; `)` page, id, code, reason; `-` page, for all that
//!      it had.
//! Out: `(` page, id, status, then names and values, for the answer to the
//!      greeting; `<` page, id, and `t` or `b` with a message, `s` with how
//!      many bytes have left, or `c` with clean, code and reason.

use crate::wire::Msg;
use kobo_net::{Asking, Exchange, Exchanged, Reply, Sockets, Verb};
use kobo_protocol::sockets::{news, News, Said, MAX_SAID};
use kobo_protocol::TaskError;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The page, and what it calls the connection.
type Name = (u64, u32);

/// Every connection is the only one of its set.
const ONLY: u32 = 1;
/// Bytes that may wait to leave over one connection. A page that says more has
/// lost its server, and a message that is left out would be missed.
const WAITING: usize = 8 << 20;

struct Line {
    sockets: Arc<Sockets>,
    stop: Arc<AtomicBool>,
    /// One lot leaves at a time, and this is what comes after it.
    next: VecDeque<Said>,
    waits: usize,
    leaves: bool,
}
type Say = Arc<dyn Fn(Msg) + Send + Sync>;

/// All of them.
#[derive(Clone)]
pub struct Lines {
    all: Arc<Mutex<HashMap<Name, Line>>>,
    say: Say,
}

fn about(kind: u8, name: Name) -> Msg {
    Msg::new(kind, 0).num(name.0).num(name.1)
}
fn over(name: Name, clean: bool, code: u16, reason: &str) -> Msg {
    let m = about(b'<', name).with("c").num(u8::from(clean));
    m.num(code).with(reason)
}
/// How a connection has ended that nobody closed.
const LOST: u16 = 1006;

impl Lines {
    pub fn new(say: impl Fn(Msg) + Send + Sync + 'static) -> Lines {
        Lines {
            all: Arc::default(),
            say: Arc::new(say),
        }
    }
    fn all(&self) -> MutexGuard<'_, HashMap<Name, Line>> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Does what a message wants, if it is one of ours.
    pub fn hears(&self, m: &Msg) -> bool {
        let name = (m.get(0), m.get(1));
        match m.kind {
            b'(' => self.open(name, m.text(2), m.pairs(3)),
            b'>' => {
                let message = match m.bytes(2) {
                    b"t" => Said::Text(m.text(3)),
                    _ => Said::Bytes(m.bytes(3).to_vec()),
                };
                self.queue(name, message);
            }
            b')' => {
                let code = Some(m.get::<u16>(2)).filter(|c| *c != 0);
                let said = Said::Close {
                    code,
                    reason: m.text(3),
                };
                self.queue(name, said);
            }
            b'-' => {
                let gone: Vec<Name> = { self.all().keys() }
                    .filter(|n| n.0 == name.0)
                    .copied()
                    .collect();
                for n in gone {
                    self.drops(n);
                }
            }
            _ => return false,
        }
        true
    }
    fn drops(&self, name: Name) -> bool {
        let line = self.all().remove(&name);
        // Not while the others are held, as this may say something.
        line.map(|l| {
            l.stop.store(true, Ordering::SeqCst);
            l.sockets.close_all();
        })
        .is_some()
    }
    fn ends(&self, name: Name) {
        if self.drops(name) {
            (self.say)(over(name, false, LOST, ""));
        }
    }

    fn open(&self, name: Name, url: String, headers: Vec<(String, String)>) {
        let sockets = Arc::new(Sockets::default());
        let stop: Arc<AtomicBool> = Arc::default();
        let line = Line {
            sockets: sockets.clone(),
            stop: stop.clone(),
            next: VecDeque::new(),
            waits: 0,
            leaves: false,
        };
        self.all().insert(name, line);
        let me = self.clone();
        std::thread::spawn(move || {
            let Ok(place) = sockets.place(ONLY) else {
                return me.ends(name);
            };
            let asking = Asking {
                verb: Verb::Get,
                headers: headers.iter().map(|h| (&*h.0, &*h.1)).collect(),
                body: "",
            };
            let greeted = kobo_net::sockets::greet(&url, &Exchange::from(asking), &stop);
            let Ok(greeted) = greeted else {
                return me.ends(name);
            };
            if stop.load(Ordering::SeqCst) {
                return;
            }
            if let Some(answer) = Exchanged::parse(&greeted.answer) {
                let mut m = about(b'(', name).num(answer.status);
                for (n, v) in &answer.headers {
                    let v: String = v.iter().map(|&b| char::from(b)).collect();
                    m = m.with(n.as_bytes()).with(v);
                }
                (me.say)(m);
            }
            let Some(open) = greeted.open else {
                return me.ends(name);
            };
            // The page has been told that it is open, so it may hear now.
            place.keep(open);
            me.listen(name, &sockets);
            me.more(name);
        });
    }

    /// Hands on what comes, until nothing can come any more.
    fn listen(&self, name: Name, sockets: &Arc<Sockets>) {
        let (me, again) = (self.clone(), sockets.clone());
        sockets.hear(Reply::new(move |came| {
            let all = came.ok().and_then(|b| news(&b)).unwrap_or_default();
            if all.is_empty() {
                return me.ends(name);
            }
            for (_, one) in all {
                let m = match one {
                    News::Text(t) => about(b'<', name).with("t").with(t),
                    News::Bytes(b) => about(b'<', name).with("b").with(b),
                    News::Closed {
                        clean,
                        code,
                        reason,
                    } => {
                        if me.drops(name) {
                            (me.say)(over(name, clean, code, &reason));
                        }
                        return;
                    }
                };
                // Nobody wants to hear from one that the page has left.
                if !me.all().contains_key(&name) {
                    return;
                }
                (me.say)(m);
            }
            me.listen(name, &again);
        }));
    }

    fn queue(&self, name: Name, said: Said) {
        let mut all = self.all();
        let Some(line) = all.get_mut(&name) else {
            return;
        };
        let length = said.len();
        let is_close = matches!(said, Said::Close { .. });
        let is_too_much = !said.is_allowed() || line.waits + length > WAITING;
        // One that is not open yet is simply given up.
        if is_too_much || (is_close && line.sockets.count() == 0) {
            drop(all);
            return self.ends(name);
        }
        line.waits += length;
        line.next.push_back(said);
        drop(all);
        self.more(name);
    }
    /// Sends what waits, if nothing is on its way out.
    fn more(&self, name: Name) {
        let mut all = self.all();
        let Some(line) = all.get_mut(&name) else {
            return;
        };
        if line.leaves || line.next.is_empty() {
            return;
        }
        let (mut lot, mut size) = (Vec::new(), 0);
        while let Some(one) = line.next.front() {
            if !lot.is_empty() && size + one.len() > MAX_SAID {
                break;
            }
            size += one.len();
            lot.extend(line.next.pop_front());
        }
        let tries_again = lot.clone();
        line.leaves = true;
        let sockets = line.sockets.clone();
        drop(all);
        let me = self.clone();
        let reply = Reply::new(move |done| {
            {
                let mut all = me.all();
                let Some(line) = all.get_mut(&name) else {
                    return;
                };
                line.leaves = false;
                match done {
                    Ok(_) => line.waits = line.waits.saturating_sub(size),
                    // It is still being opened, and `open` asks again.
                    Err(TaskError::NotFound) => {
                        for one in tries_again.into_iter().rev() {
                            line.next.push_front(one);
                        }
                        return;
                    }
                    Err(_) => return,
                }
            }
            if size > 0 {
                (me.say)(about(b'<', name).with("s").num(size));
            }
            me.more(name);
        });
        sockets.say(ONLY, lot, reply);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn a_connection_that_comes_to_nothing_is_said_to_have_ended_once() {
        let (to, from) = channel();
        let to = Mutex::new(to);
        let lines = Lines::new(move |m| to.lock().unwrap().send(m).unwrap());
        // Refused before anything goes out: nobody at home is reached.
        let open = Msg::new(b'(', 0).num(7).num(3).with("https://127.0.0.1/");
        assert!(lines.hears(&open));
        let m = from.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!((m.kind, m.get::<u64>(0), m.get::<u32>(1)), (b'<', 7, 3));
        assert_eq!((m.text(2), m.get::<u16>(4)), ("c".into(), LOST));
        let more = Msg::new(b'>', 0).num(7).num(3).with("t").with("hello");
        assert!(lines.hears(&more));
        assert!(from.recv_timeout(Duration::from_millis(100)).is_err());
        assert!(!lines.hears(&Msg::new(b'R', 0)));
    }

    #[test]
    fn what_a_page_leaves_behind_is_closed_without_a_word() {
        let (to, from) = channel();
        let to = Mutex::new(to);
        let lines = Lines::new(move |m| _ = to.lock().unwrap().send(m));
        let line = |stop: &Arc<AtomicBool>| Line {
            sockets: Arc::default(),
            stop: stop.clone(),
            next: VecDeque::new(),
            waits: 0,
            leaves: false,
        };
        let [a, b]: [Arc<AtomicBool>; 2] = Default::default();
        lines.all().insert((1, 1), line(&a));
        lines.all().insert((2, 1), line(&b));
        lines.hears(&Msg::new(b'-', 0).num(1));
        assert!(a.load(Ordering::SeqCst) && !b.load(Ordering::SeqCst));
        assert_eq!(lines.all().len(), 1);
        assert!(from.try_recv().is_err());
    }
}
