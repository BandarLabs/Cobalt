//! The addresses of hosts looked up lately, shared by all requests.

use crate::moment::Moment;
use crate::IO_POLL;
use kobo_protocol::TaskError;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

/// How long the addresses of a host are used again without asking.
///
/// The system's resolver does not pass on how long a name is good for, and
/// this is what browsers take that ask the same one.
const NAME_LIMIT: Duration = Duration::from_secs(60);

/// How many hosts are remembered at once.
const NAMES_KEPT: usize = 64;

/// The addresses of hosts looked up lately, shared by all requests.
///
/// The files of a page come from a few hosts and are asked for at the same
/// moment. Each request used to look its host up by itself, a way to the
/// network and back every time, and all but two of them waited in line for it.
pub static NAMES: Names = Names::new();

pub type HostPort = (String, u16);

pub struct Names {
    known: Mutex<Option<HashMap<HostPort, Arc<Lookup>>>>,
}

struct Lookup {
    since: Moment,
    /// `None` until it is answered.
    answer: Mutex<Option<Result<Vec<SocketAddr>, TaskError>>>,
    answered: Condvar,
}

impl Lookup {
    fn answer(&self, answer: Result<Vec<SocketAddr>, TaskError>) {
        *self.answer.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
        self.answered.notify_all();
    }
}

impl Names {
    pub const fn new() -> Self {
        Self {
            known: Mutex::new(None),
        }
    }

    /// The addresses of a host, and whether they were looked up just now. Who
    /// asks while somebody else is looking waits for the same answer.
    pub fn find(
        &self,
        key: &HostPort,
        cancelled: &dyn Fn() -> bool,
        look_up: impl Fn() -> Result<Vec<SocketAddr>, TaskError>,
    ) -> Result<(Vec<SocketAddr>, bool), TaskError> {
        loop {
            let (shared, is_mine) = self.join(key);
            if is_mine {
                let found = look_up();
                if found.is_err() {
                    self.forget(key);
                }
                shared.answer(found.clone());
                return found.map(|addresses| (addresses, true));
            }
            let mut answer = shared.answer.lock().unwrap_or_else(PoisonError::into_inner);
            let mut waited = false;
            while answer.is_none() {
                if cancelled() {
                    return Err(TaskError::TimedOut);
                }
                waited = true;
                answer = shared
                    .answered
                    .wait_timeout(answer, IO_POLL)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
            match &*answer {
                Some(Ok(addresses)) => return Ok((addresses.clone(), waited)),
                // Whoever was looking was told to stop. This one was not.
                Some(Err(TaskError::TimedOut)) | None => {}
                Some(Err(error)) => return Err(*error),
            }
        }
    }

    /// The lookup of this host that is under way or still good, or a new one,
    /// which whoever gets it has to answer.
    fn join(&self, key: &HostPort) -> (Arc<Lookup>, bool) {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let known = known.get_or_insert_with(HashMap::new);
        known.retain(|_, lookup| lookup.since.age() < NAME_LIMIT);
        if let Some(lookup) = known.get(key) {
            return (Arc::clone(lookup), false);
        }
        if known.len() >= NAMES_KEPT {
            let oldest = known.iter().max_by_key(|(_, lookup)| lookup.since.age());
            if let Some(oldest) = oldest.map(|(key, _)| key.clone()) {
                known.remove(&oldest);
            }
        }
        let lookup = Arc::new(Lookup {
            since: Moment::now(),
            answer: Mutex::new(None),
            answered: Condvar::new(),
        });
        known.insert(key.clone(), Arc::clone(&lookup));
        (lookup, true)
    }

    /// Puts the address that somebody has just been connected to in front of
    /// the others, so that the next does not try those that lead nowhere again.
    pub fn prefer(&self, key: &HostPort, address: SocketAddr) {
        let known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(lookup) = known.as_ref().and_then(|known| known.get(key)) else {
            return;
        };
        let mut answer = lookup.answer.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(Ok(addresses)) = answer.as_mut() {
            if let Some(at) = addresses.iter().position(|known| *known == address) {
                addresses[..=at].rotate_right(1);
            }
        }
    }

    pub fn forget(&self, key: &HostPort) {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = known.as_mut() {
            known.remove(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Lookup, Names, NAME_LIMIT};
    use kobo_protocol::TaskError;
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{mpsc, Arc, Condvar, Mutex};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn requests_that_ask_for_one_host_at_once_share_a_single_lookup() {
        let names = Arc::new(Names::new());
        let key = ("a.example".to_owned(), 443);
        let calls = Arc::new(AtomicUsize::new(0));
        let address: SocketAddr = "192.0.2.7:443".parse().expect("an address");
        let ask = |answer: Result<Vec<SocketAddr>, TaskError>| {
            let (names, calls, key) = (Arc::clone(&names), Arc::clone(&calls), key.clone());
            thread::spawn(move || {
                names.find(&key, &|| false, || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(200));
                    answer.clone()
                })
            })
        };
        // A host that is not found is told to all who asked, and is looked up
        // again for the next.
        let all: Vec<_> = (0..6).map(|_| ask(Err(TaskError::Offline))).collect();
        for one in all {
            assert_eq!(one.join().expect("a thread"), Err(TaskError::Offline));
        }
        assert_eq!(calls.swap(0, Ordering::SeqCst), 1);
        let all: Vec<_> = (0..6).map(|_| ask(Ok(vec![address]))).collect();
        for one in all {
            let (found, _) = one.join().expect("a thread").expect("the host");
            assert_eq!(found, [address]);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let again = ask(Err(TaskError::Unreachable)).join().expect("a thread");
        assert_eq!(again, Ok((vec![address], false)));
        names.forget(&key);
        let again = ask(Err(TaskError::Unreachable)).join().expect("a thread");
        assert_eq!(again, Err(TaskError::Unreachable));
    }

    /// Another network may be around the reader when it wakes, and the clock
    /// that was used here before had stood still.
    #[test]
    fn a_host_looked_up_before_a_night_asleep_is_looked_up_again() {
        let names = Names::new();
        let key = ("a.example".to_owned(), 443);
        let address = |last| SocketAddr::from(([192, 0, 2, last], 443));
        let find = |last| {
            names
                .find(&key, &|| false, || Ok(vec![address(last)]))
                .expect("the host")
        };
        assert_eq!(find(1), (vec![address(1)], true));
        assert_eq!(find(2), (vec![address(1)], false));
        let mut known = names.known.lock().expect("the table");
        let known_then = known.take().expect("a table").into_iter();
        *known = Some(
            known_then
                .map(|(key, lookup)| {
                    let slept = Lookup {
                        since: lookup.since.slept(NAME_LIMIT),
                        answer: Mutex::new(lookup.answer.lock().expect("an answer").clone()),
                        answered: Condvar::new(),
                    };
                    (key, Arc::new(slept))
                })
                .collect(),
        );
        drop(known);
        assert_eq!(find(3), (vec![address(3)], true));
    }

    #[test]
    fn an_address_that_answered_is_tried_before_the_others_next_time() {
        let names = Names::new();
        let key = ("a.example".to_owned(), 443);
        let address = |last| SocketAddr::from(([192, 0, 2, last], 443));
        let find = || {
            let found = names.find(&key, &|| false, || Ok((1..5).map(address).collect()));
            found.expect("the host").0
        };
        assert_eq!(find(), [1, 2, 3, 4].map(address));
        names.prefer(&key, address(3));
        assert_eq!(find(), [3, 1, 2, 4].map(address));
        // One that nobody has looked up is not added.
        names.prefer(&key, address(9));
        names.prefer(&("b.example".to_owned(), 443), address(1));
        assert_eq!(find(), [3, 1, 2, 4].map(address));
    }

    #[test]
    fn a_lookup_whose_request_was_cancelled_is_taken_over_by_the_next_one() {
        let names = Arc::new(Names::new());
        let key = ("a.example".to_owned(), 443);
        let address: SocketAddr = "192.0.2.7:443".parse().expect("an address");
        let (began, begins) = mpsc::channel();
        let first = thread::spawn({
            let (names, key) = (Arc::clone(&names), key.clone());
            move || {
                names.find(&key, &|| false, || {
                    began.send(()).expect("the test waits");
                    thread::sleep(Duration::from_millis(200));
                    Err(TaskError::TimedOut)
                })
            }
        });
        begins.recv().expect("the first lookup");
        let second = names.find(&key, &|| false, || Ok(vec![address]));
        assert_eq!(second, Ok((vec![address], true)));
        assert_eq!(first.join().expect("a thread"), Err(TaskError::TimedOut));
    }
}
