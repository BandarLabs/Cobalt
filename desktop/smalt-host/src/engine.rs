//! The engine beside a window: the broker's process, and what is said to it and
//! heard from it. Nothing here waits on the thread that draws.

use crate::boards::{self, Boards};
use crate::plan::Tile;
use crate::wire::Msg;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{self, BufReader, BufWriter};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// Several windows full of tiles, on the largest screens too.
const BEHIND: usize = 256 << 20;
/// For so long it may write down what is new before it is ended.
const LAST: Duration = Duration::from_secs(3);

pub enum News {
    Says(Msg),
    Tile(Box<Tile>),
    /// Why it is not there any more. It starts again with the next word to it.
    Ended(String),
}
/// How it is started.
pub struct Start {
    pub program: PathBuf,
    pub arguments: Vec<OsString>,
    /// What each new one is told first.
    pub greeting: Vec<Msg>,
}
enum Line {
    Says(Msg),
    Ends,
}
struct Running {
    child: Child,
    to: Sender<Line>,
    writer: thread::JoinHandle<()>,
}
/// What has come and was not looked at yet. Whoever listens waits while this is
/// full, and with them the broker and the page, instead of having pictures pile
/// up. Nothing is left out: a tile may be only some rows of the one before it.
#[derive(Default)]
struct Inbox {
    all: VecDeque<(u32, News, usize)>,
    size: usize,
    is_over: bool,
}
struct Shared {
    start: Mutex<Start>,
    /// Counts its processes. A new one knows nothing of the tabs there are.
    running: Mutex<(u32, Option<Running>)>,
    inbox: Mutex<Inbox>,
    has_room: Condvar,
    /// Called from another thread when there is something new.
    wakes: Box<dyn Fn() + Send + Sync>,
}
fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone)]
pub struct Engine(Arc<Shared>);
impl Engine {
    pub fn new(start: Start, wakes: impl Fn() + Send + Sync + 'static) -> Engine {
        Engine(Arc::new(Shared {
            start: Mutex::new(start),
            running: Mutex::new((0, None)),
            inbox: Mutex::default(),
            has_room: Condvar::new(),
            wakes: Box::new(wakes),
        }))
    }
    /// Starts it if it is not there. Gives how often it was.
    pub fn starts(&self) -> u32 {
        let is_over = held(&self.0.inbox).is_over;
        let mut running = held(&self.0.running);
        if running.1.is_none() && !is_over {
            running.0 += 1;
            match self.start(running.0) {
                Ok(new) => running.1 = Some(new),
                Err(why) => {
                    let why = format!("The page engine could not be started: {why}.");
                    self.0.comes(0, News::Ended(why), 0);
                }
            }
        }
        running.0
    }
    fn start(&self, number: u32) -> io::Result<Running> {
        let start = held(&self.0.start);
        let mut child = Command::new(&start.program)
            .args(&start.arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let gone = || io::Error::from(io::ErrorKind::BrokenPipe);
        let input = child.stdin.take().ok_or_else(gone)?;
        let output = child.stdout.take().ok_or_else(gone)?;
        let (to, lines) = channel();
        for m in &start.greeting {
            let _ = to.send(Line::Says(m.clone()));
        }
        let writer = thread::Builder::new()
            .name("to the engine".into())
            .spawn(move || write(&lines, input))?;
        let (shared, answers) = (self.0.clone(), to.clone());
        thread::Builder::new()
            .name("from the engine".into())
            .spawn(move || shared.listens(number, output, &answers))?;
        Ok(Running { child, to, writer })
    }
    pub fn send(&self, m: Msg) {
        self.starts();
        if let Some(r) = &held(&self.0.running).1 {
            let _ = r.to.send(Line::Says(m));
        }
    }
    /// Says it to the one that runs, and to each that comes after it.
    pub fn always(&self, m: Msg) {
        let greeting = &mut held(&self.0.start).greeting;
        greeting.retain(|g| g.kind != m.kind);
        greeting.push(m.clone());
        if let Some(r) = &held(&self.0.running).1 {
            let _ = r.to.send(Line::Says(m));
        }
    }
    /// The next of what has come, and for which tab.
    pub fn next(&self) -> Option<(u32, News)> {
        let mut inbox = held(&self.0.inbox);
        let (tab, news, size) = inbox.all.pop_front()?;
        inbox.size -= size;
        self.0.has_room.notify_one();
        Some((tab, news))
    }
    /// Has it write down what is new, and waits until it has. After that it is
    /// not started again.
    pub fn ends(&self) {
        held(&self.0.inbox).is_over = true;
        self.0.has_room.notify_all();
        let Some(mut r) = held(&self.0.running).1.take() else {
            return;
        };
        let _ = r.to.send(Line::Ends);
        let until = Instant::now() + LAST;
        while Instant::now() < until {
            match r.child.try_wait() {
                Ok(None) => thread::sleep(Duration::from_millis(5)),
                _ => break,
            }
        }
        let _ = r.child.kill();
        let _ = r.child.wait();
        let _ = r.writer.join();
    }
}
/// Ends its input when there is nothing more to say, which has it end too.
fn write(lines: &Receiver<Line>, input: ChildStdin) {
    let mut input = BufWriter::new(input);
    while let Ok(Line::Says(m)) = lines.recv() {
        if m.send(&mut input).is_err() {
            return;
        }
    }
}
impl Shared {
    fn comes(&self, tab: u32, news: News, size: usize) {
        let mut inbox = held(&self.inbox);
        // What is larger than all there is room for comes alone.
        while inbox.size > 0 && inbox.size + size > BEHIND && !inbox.is_over {
            let waited = self.has_room.wait(inbox);
            inbox = waited.unwrap_or_else(PoisonError::into_inner);
        }
        inbox.all.push_back((tab, news, size));
        inbox.size += size;
        drop(inbox);
        (self.wakes)();
    }
    fn listens(&self, number: u32, from: ChildStdout, answers: &Sender<Line>) {
        let mut from = BufReader::with_capacity(1 << 16, from);
        let mut boards = Boards::default();
        while let Ok(m) = Msg::read(&mut from) {
            let tab = m.tab;
            if m.kind == boards::KIND {
                if let Some(answer) = boards.hears(&m) {
                    let _ = answers.send(Line::Says(answer));
                }
            } else if m.kind == b'i' {
                let (lies, free) = match boards.read(&m) {
                    Some((pixels, free)) => (pixels, Some(free)),
                    None => (None, None),
                };
                if let Some(t) = Tile::of(m, lies) {
                    let size = t.pixels.len();
                    self.comes(tab, News::Tile(Box::new(t)), size);
                }
                if let Some(free) = free {
                    let _ = answers.send(Line::Says(free));
                }
            } else {
                let size = m.fields.iter().map(Vec::len).sum();
                self.comes(tab, News::Says(m), size);
            }
        }
        // One that was ended, or that a newer one has replaced, is not missed.
        let mut running = held(&self.running);
        if running.0 == number {
            if let Some(mut r) = running.1.take() {
                let _ = r.child.kill();
                let _ = r.child.wait();
                drop(running);
                let why = "The page engine stopped.".into();
                self.comes(0, News::Ended(why), 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One that says whatever it hears.
    fn echo(greeting: Vec<Msg>) -> (Engine, Receiver<()>) {
        let (woken, wakes) = channel();
        let woken = Mutex::new(woken);
        let start = Start {
            program: "/bin/cat".into(),
            arguments: Vec::new(),
            greeting,
        };
        let engine = Engine::new(start, move || _ = held(&woken).send(()));
        (engine, wakes)
    }
    fn heard(e: &Engine, wakes: &Receiver<()>) -> (u32, News) {
        loop {
            if let Some(news) = e.next() {
                return news;
            }
            let woken = wakes.recv_timeout(Duration::from_secs(20));
            woken.expect("it says something");
        }
    }
    fn kind(news: &News) -> u8 {
        match news {
            News::Says(m) => m.kind,
            News::Tile(_) => b'i',
            News::Ended(_) => 0,
        }
    }

    #[test]
    fn what_it_says_comes_in_the_order_it_was_said() {
        let (e, wakes) = echo(vec![Msg::new(b'b', 0).num(1)]);
        e.always(Msg::new(b'b', 0).num(0));
        e.send(Msg::new(b'T', 4).with("name"));
        let tile = crate::plan::tests::tile([1, 3, 0, 0, 0, 2, 1], "rgb", &[9; 6]);
        e.send(tile);
        // One that makes no sense is left out.
        e.send(Msg::new(b'i', 4));
        e.send(Msg::new(b'L', 5));
        let (_, News::Says(first)) = heard(&e, &wakes) else {
            panic!("no words")
        };
        assert_eq!(first.text(0), "0");
        let rest: Vec<(u32, u8)> = (0..3)
            .map(|_| heard(&e, &wakes))
            .map(|(tab, news)| (tab, kind(&news)))
            .collect();
        assert_eq!(rest, [(4, b'T'), (1, b'i'), (5, b'L')]);
        assert_eq!(e.starts(), 1);
        e.ends();
        assert!(e.next().is_none());
    }
    #[test]
    fn one_that_has_ended_is_started_again_when_it_is_needed() {
        let (e, wakes) = echo(Vec::new());
        // No message is so long, so whoever reads it gives up.
        e.send(Msg::new(b'T', 1));
        assert_eq!(kind(&heard(&e, &wakes).1), b'T');
        let id = held(&e.0.running).1.as_ref().unwrap().child.id();
        Command::new("kill").arg(id.to_string()).status().unwrap();
        assert_eq!(kind(&heard(&e, &wakes).1), 0);
        e.send(Msg::new(b'L', 1));
        assert_eq!(kind(&heard(&e, &wakes).1), b'L');
        assert_eq!(e.starts(), 2);
        e.ends();
    }
    #[test]
    fn a_window_that_is_behind_has_the_engine_wait_and_still_hears_everything() {
        let (e, wakes) = echo(Vec::new());
        let n = 5 * BEHIND / (64 << 20);
        for at in 0..n {
            e.send(Msg::new(b'F', at as u32).with(vec![7; 64 << 20]));
        }
        thread::sleep(Duration::from_millis(500));
        assert!(held(&e.0.inbox).size <= BEHIND);
        for at in 0..n {
            assert_eq!(heard(&e, &wakes).0, at as u32);
        }
        // To leave meanwhile takes no longer.
        for _ in 0..n {
            e.send(Msg::new(b'F', 1).with(vec![7; 64 << 20]));
        }
        thread::sleep(Duration::from_millis(300));
        e.ends();
        e.send(Msg::new(b'x', 1));
        assert!(held(&e.0.running).1.is_none());
    }
    #[test]
    fn one_that_is_not_there_is_missed_and_not_waited_for() {
        let start = Start {
            program: "/nowhere/browse-engine".into(),
            arguments: Vec::new(),
            greeting: Vec::new(),
        };
        let e = Engine::new(start, || ());
        e.send(Msg::new(b'L', 1));
        assert!(matches!(e.next(), Some((0, News::Ended(_)))));
        e.ends();
    }
}
