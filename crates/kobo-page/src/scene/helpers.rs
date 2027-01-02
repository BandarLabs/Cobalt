//! Threads that make pixels of the files of pictures while the page goes on.
//!
//! A photo takes as long to decode as many scripts take to run, and nothing of
//! a page depends on its pixels but how it looks. Where there is more than one
//! processor the page does not wait for them. The reader has only one, and a
//! page there has no helpers.

use kobo_paint::careful::or_none;
use kobo_paint::scene::{Frames, Loose, Place};
use std::collections::VecDeque;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Makes pixels of a file, see [`super::pictures::Decoder::decode`].
pub type Decode = fn(&[u8], [u32; 2], bool) -> Option<Loose>;
/// The pictures of a file that has one after another. `None` for one that
/// stands still.
pub type Moves = fn(Arc<Vec<u8>>, [u32; 2], bool) -> Option<Box<dyn Frames>>;
/// Tells whoever runs the page that there is something to look at.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Some kinds of files go deep, and a thread has little room by itself.
const STACK: usize = 16 << 20;

/// What there is to do. The file is shared, not copied.
enum Work {
    Decode(Arc<Vec<u8>>, [u32; 2], bool),
    /// The first that is wanted of the pictures that a file has, and the next
    /// one of them.
    Begin(Arc<Vec<u8>>, [u32; 2], bool, Place),
    Next(Box<dyn Frames>),
}
struct Job {
    ticket: u64,
    work: Work,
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

/// What has come of a job.
pub enum Did {
    Made(Option<Loose>),
    /// The next picture and for how long it is shown, and what makes those that
    /// come after it. `None` when there are no more.
    Next(Option<(Loose, Duration, Box<dyn Frames>)>),
}
type Done = (u64, Did);
fn next(mut all: Box<dyn Frames>) -> Option<(Loose, Duration, Box<dyn Frames>)> {
    let (picture, stays) = all.next()?;
    Some((picture, stays, all))
}
pub struct Helpers {
    /// How many there may be, and how many there are: a page without pictures
    /// starts none.
    most: usize,
    started: usize,
    decode: Decode,
    moves: Moves,
    wake: Wake,
    shared: Arc<Shared>,
    tell: Sender<Done>,
    done: Receiver<Done>,
}
impl Helpers {
    pub fn new(most: usize, decode: Decode, moves: Moves, wake: Wake) -> Helpers {
        let (tell, done) = channel();
        Helpers {
            most,
            started: 0,
            decode,
            moves,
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
        self.does(ticket, Work::Decode(file, need, greys), is_seen)
    }
    /// Has the picture at some place made of a file that may have one after
    /// another.
    pub fn opens(
        &mut self,
        ticket: u64,
        file: Arc<Vec<u8>>,
        (need, greys): ([u32; 2], bool),
        place: Place,
    ) {
        self.does(ticket, Work::Begin(file, need, greys, place), true);
    }
    /// Has the next one made, before it is time for it.
    pub fn goes_on(&mut self, ticket: u64, all: Box<dyn Frames>) {
        self.does(ticket, Work::Next(all), true);
    }
    fn does(&mut self, ticket: u64, work: Work, is_seen: bool) -> bool {
        let mut desk = self.shared.desk();
        let first = desk.jobs.iter().take_while(|j| j.is_seen).count();
        let at = if is_seen { first } else { desk.jobs.len() };
        let job = Job {
            ticket,
            work,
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
        let (decode, moves, wake) = (self.decode, self.moves, self.wake.clone());
        let work = move || {
            while let Some(job) = shared.next() {
                let did = match job.work {
                    Work::Decode(file, need, greys) => {
                        Did::Made(or_none(|| decode(&file, need, greys)))
                    }
                    Work::Begin(file, need, greys, place) => Did::Next(or_none(|| {
                        let mut all = moves(file, need, greys)?;
                        all.go_to(place);
                        next(all)
                    })),
                    Work::Next(all) => Did::Next(or_none(|| next(all))),
                };
                if tell.send((job.ticket, did)).is_err() {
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
            let goes = matches!(j.work, Work::Decode(..)) && unwanted(j.ticket);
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
