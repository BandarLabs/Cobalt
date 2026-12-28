//! Threads that make pixels of the files of pictures while the page goes on.
//!
//! A photo takes as long to decode as many scripts take to run, and nothing of
//! a page depends on its pixels but how it looks. Where there is more than one
//! processor the page does not wait for them. The reader has only one, and a
//! page there has no helpers.

use kobo_paint::scene::Loose;
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

/// Makes pixels of a file, see [`super::pictures::Decoder::decode`].
pub type Decode = fn(&[u8], [u32; 2], bool) -> Option<Loose>;
/// Tells whoever runs the page that there is something to look at.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Some kinds of files go deep, and a thread has little room by itself.
const STACK: usize = 16 << 20;

/// What there is to do. The file is shared, not copied.
struct Job {
    ticket: u64,
    file: Arc<Vec<u8>>,
    need: [u32; 2],
    greys: bool,
    /// Somebody looks at where it belongs.
    is_seen: bool,
}
#[derive(Default)]
struct Desk {
    jobs: VecDeque<Job>,
    /// How many threads wait for one.
    idle: usize,
    is_closed: bool,
}
#[derive(Default)]
struct Shared {
    desk: Mutex<Desk>,
    news: Condvar,
}
impl Shared {
    fn desk(&self) -> MutexGuard<'_, Desk> {
        self.desk.lock().unwrap_or_else(PoisonError::into_inner)
    }
    /// The next job. `None` once there will be no more.
    fn next(&self) -> Option<Job> {
        let mut desk = self.desk();
        loop {
            if desk.is_closed {
                return None;
            }
            if let Some(job) = desk.jobs.pop_front() {
                return Some(job);
            }
            desk.idle += 1;
            let woken = self.news.wait(desk);
            desk = woken.unwrap_or_else(PoisonError::into_inner);
            desk.idle -= 1;
        }
    }
}

type Done = (u64, Option<Loose>);
pub struct Helpers {
    /// How many there may be, and how many there are: a page without pictures
    /// starts none.
    most: usize,
    started: usize,
    decode: Decode,
    wake: Wake,
    shared: Arc<Shared>,
    tell: Sender<Done>,
    done: Receiver<Done>,
}
impl Helpers {
    pub fn new(most: usize, decode: Decode, wake: Wake) -> Helpers {
        let (tell, done) = channel();
        Helpers {
            most,
            started: 0,
            decode,
            wake,
            shared: Arc::default(),
            tell,
            done,
        }
    }
    /// Has a picture made, before all that are not seen yet if it is. False if
    /// there is nobody who could.
    pub fn begin(
        &mut self,
        ticket: u64,
        file: Arc<Vec<u8>>,
        (need, greys): ([u32; 2], bool),
        is_seen: bool,
    ) -> bool {
        let mut desk = self.shared.desk();
        let first = desk.jobs.iter().take_while(|j| j.is_seen).count();
        let at = if is_seen { first } else { desk.jobs.len() };
        let job = Job {
            ticket,
            file,
            need,
            greys,
            is_seen,
        };
        desk.jobs.insert(at, job);
        let is_short = desk.jobs.len() > desk.idle;
        drop(desk);
        if is_short {
            self.start();
        }
        if self.started == 0 {
            self.shared.desk().jobs.clear();
            return false;
        }
        self.shared.news.notify_one();
        true
    }
    fn start(&mut self) {
        if self.started >= self.most {
            return;
        }
        let (shared, tell) = (self.shared.clone(), self.tell.clone());
        let (decode, wake) = (self.decode, self.wake.clone());
        let work = move || {
            while let Some(job) = shared.next() {
                // The file is a stranger's. One that a decoder stumbles over is
                // a broken picture, and the others still have to be made.
                let make = || decode(&job.file, job.need, job.greys);
                let made = catch_unwind(AssertUnwindSafe(make)).unwrap_or(None);
                if tell.send((job.ticket, made)).is_err() {
                    return;
                }
                wake();
            }
        };
        let thread = std::thread::Builder::new().stack_size(STACK);
        self.started += usize::from(thread.spawn(work).is_ok());
    }
    /// One that is done, waiting for it if told so.
    pub fn done(&self, waits: bool) -> Option<Done> {
        match waits {
            true => self.done.recv().ok(),
            false => self.done.try_recv().ok(),
        }
    }
    /// Takes back what nobody has begun with and nobody wants any more. Says
    /// which these were.
    pub fn call_off(&self, unwanted: impl Fn(u64) -> bool) -> Vec<u64> {
        let mut gone = Vec::new();
        self.shared.desk().jobs.retain(|j| {
            let goes = unwanted(j.ticket);
            if goes {
                gone.push(j.ticket);
            }
            !goes
        });
        gone
    }
}
impl Drop for Helpers {
    fn drop(&mut self) {
        let mut desk = self.shared.desk();
        desk.is_closed = true;
        desk.jobs.clear();
        self.shared.news.notify_all();
    }
}
