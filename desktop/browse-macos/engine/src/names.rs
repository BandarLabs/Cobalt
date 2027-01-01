//! Looks names of hosts up without waiting for what is not needed.
//!
//! The system answers with the addresses of both kinds once it has them, and
//! there are networks where the question for the newer kind gets lost: the
//! answer is there in half a second and is told after four, or sixteen. So each
//! kind is asked for by itself.

use dns_lookup::{getaddrinfo, AddrFamily, AddrInfoHints, SockType};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

/// How much longer one waits for the newer kind, as RFC 8305 has it.
const A_LITTLE: Duration = Duration::from_millis(50);
/// And for the older kind once there is the newer one.
const A_WHILE: Duration = Duration::from_millis(400);
/// Questions for the newer kind that may be open at once. Each holds a thread,
/// and on a network that loses them they stay.
const MOST: usize = 48;
static OPEN: AtomicUsize = AtomicUsize::new(0);

type Found = Result<Vec<SocketAddr>, ()>;

pub fn look_up(host: &str, port: u16) -> Found {
    first_of(host, port, ask)
}

fn ask(host: &str, port: u16, newer: bool) -> Found {
    let family = if newer {
        AddrFamily::Inet6
    } else {
        AddrFamily::Inet
    };
    let hints = AddrInfoHints {
        address: family.into(),
        socktype: SockType::Stream.into(),
        ..AddrInfoHints::default()
    };
    let all = getaddrinfo(Some(host), Some(&port.to_string()), Some(hints)).map_err(|_| ())?;
    let all: Vec<SocketAddr> = all.flatten().map(|a| a.sockaddr).collect();
    if all.is_empty() {
        Err(())
    } else {
        Ok(all)
    }
}

/// Asks for both kinds and answers as soon as it makes sense.
fn first_of(host: &str, port: u16, ask: fn(&str, u16, bool) -> Found) -> Found {
    let (say, hear) = channel();
    let mut asked = 0;
    for newer in [false, true] {
        if newer && OPEN.load(Ordering::SeqCst) >= MOST {
            continue;
        }
        let (say, host) = (say.clone(), host.to_owned());
        let begins = std::thread::Builder::new().name("smalt-name".into());
        let begins = begins.stack_size(512 << 10).spawn(move || {
            if newer {
                OPEN.fetch_add(1, Ordering::SeqCst);
            }
            let found = ask(&host, port, newer);
            if newer {
                OPEN.fetch_sub(1, Ordering::SeqCst);
            }
            let _ = say.send((newer, found));
        });
        asked += usize::from(begins.is_ok());
    }
    drop(say);
    let mut kinds: [Vec<SocketAddr>; 2] = Default::default();
    let mut until: Option<Instant> = None;
    while asked > 0 {
        let heard = match until {
            None => hear.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(at) => hear.recv_timeout(at.saturating_duration_since(Instant::now())),
        };
        let Ok((newer, found)) = heard else { break };
        asked -= 1;
        // One that has none says nothing about the other.
        if let Ok(found) = found {
            kinds[usize::from(newer)] = found;
            until = Some(Instant::now() + if newer { A_WHILE } else { A_LITTLE });
        }
    }
    // In turn, the older kind first: it is the one that leads somewhere on
    // almost any network.
    let [older, newer] = kinds;
    let most = older.len().max(newer.len());
    let in_turn = |i: usize| older.get(i).into_iter().chain(newer.get(i)).copied();
    let all: Vec<SocketAddr> = (0..most).flat_map(in_turn).collect();
    if all.is_empty() {
        Err(())
    } else {
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Vec<SocketAddr> {
        vec![text.parse().expect("an address")]
    }
    const OLD: &str = "192.0.2.1:443";
    const NEW: &str = "[2001:db8::1]:443";
    fn sleep(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    #[test]
    fn a_question_that_got_lost_is_not_waited_for() {
        let from = Instant::now();
        let found = first_of("a.test", 443, |_, _, newer| {
            sleep(if newer { 3000 } else { 10 });
            Ok(at(if newer { NEW } else { OLD }))
        });
        assert_eq!(found, Ok(at(OLD)));
        assert!(from.elapsed() < Duration::from_secs(1));
    }
    #[test]
    fn both_kinds_are_used_when_both_are_there() {
        let both = [at(OLD), at(NEW)].concat();
        let found = first_of("a.test", 443, |_, _, newer| {
            Ok(at(if newer { NEW } else { OLD }))
        });
        assert_eq!(found, Ok(both.clone()));
        let found = first_of("a.test", 443, |_, _, newer| {
            sleep(if newer { 0 } else { 100 });
            Ok(at(if newer { NEW } else { OLD }))
        });
        assert_eq!(found, Ok(both));
    }
    #[test]
    fn a_host_with_one_kind_is_found_and_one_with_none_is_not() {
        let only_new = |_: &str, _: u16, newer: bool| {
            if newer {
                sleep(50);
                Ok(at(NEW))
            } else {
                Err(())
            }
        };
        assert_eq!(first_of("a.test", 443, only_new), Ok(at(NEW)));
        assert_eq!(first_of("a.test", 443, |_, _, _| Err(())), Err(()));
    }
    #[test]
    fn the_system_knows_this_computer() {
        let found = look_up("localhost", 443).expect("it has a name");
        assert!(
            found
                .iter()
                .all(|a| a.ip().is_loopback() && a.port() == 443),
            "{found:?}"
        );
    }
}
