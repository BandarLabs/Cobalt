//! What a page says goes out on a thread of its own.
//!
//! A pipe takes a few thousand bytes at a time, and the pixels of a screen are
//! millions. Whoever writes them waits for the reader again and again, and the
//! scripts of the page would wait as well.

use crate::wire::Msg;
use std::io::{stdout, Write};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

/// More bytes than this are not kept for a reader who is slower than the page.
const MOST: usize = 32 << 20;

/// How many bytes have not been taken yet.
struct Owed {
    bytes: Mutex<usize>,
    less: Condvar,
}
static OWED: Owed = Owed {
    bytes: Mutex::new(0),
    less: Condvar::new(),
};
impl Owed {
    fn now(&self) -> MutexGuard<'_, usize> {
        self.bytes.lock().unwrap_or_else(PoisonError::into_inner)
    }
    /// Waits until there is not more than this left.
    fn down_to(&self, most: usize) -> MutexGuard<'_, usize> {
        let owed = self.less.wait_while(self.now(), |o| *o > most);
        owed.unwrap_or_else(PoisonError::into_inner)
    }
}

/// Sends a message after all that were sent before. One that finds nobody ends
/// the program, as nobody wants this page any more.
pub fn say(m: &Msg) {
    static MOUTH: OnceLock<Option<Sender<Vec<u8>>>> = OnceLock::new();
    let mut bytes = Vec::with_capacity(m.fields.iter().map(|f| f.len() + 4).sum::<usize>() + 9);
    if m.send(&mut bytes).is_err() {
        return;
    }
    let Some(mouth) = MOUTH.get_or_init(open) else {
        return write(&bytes);
    };
    *OWED.down_to(MOST) += bytes.len();
    if mouth.send(bytes).is_err() {
        std::process::exit(0);
    }
}
fn open() -> Option<Sender<Vec<u8>>> {
    let (to, from) = channel::<Vec<u8>>();
    let mouth = std::thread::Builder::new().name("mouth".into());
    let speaks = move || {
        for bytes in from {
            write(&bytes);
            *OWED.now() -= bytes.len();
            OWED.less.notify_all();
        }
    };
    mouth.spawn(speaks).ok().map(|_| to)
}
fn write(bytes: &[u8]) {
    let mut out = stdout().lock();
    if out.write_all(bytes).and_then(|()| out.flush()).is_err() {
        std::process::exit(0);
    }
}
/// Waits until all of it has gone out, before the program ends.
pub fn is_heard() {
    drop(OWED.down_to(0));
}
