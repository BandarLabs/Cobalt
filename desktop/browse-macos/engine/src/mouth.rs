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

/// The last field of a frame can be many megabytes. Move its storage to
/// the writer with the header, keeping one queue entry for the whole frame.
struct Packet {
    head: Vec<u8>,
    pixels: Vec<u8>,
    /// A tile without its pixels, as the window may have memory for those.
    tile: Option<Msg>,
}

impl Packet {
    fn new(m: &Msg, pixels: Option<Vec<u8>>) -> Self {
        let tail = pixels.as_ref().map(Vec::len);
        let mut head = Vec::with_capacity(
            m.fields.iter().map(|f| f.len() + 4).sum::<usize>()
                + 9
                + usize::from(tail.is_some()) * 4,
        );
        m.prefix(&mut head, tail).expect("writing to a vector");
        Self {
            head,
            tile: (tail.is_some() && m.kind == b'i').then(|| m.clone()),
            pixels: pixels.unwrap_or_default(),
        }
    }

    fn len(&self) -> usize {
        self.head.len() + self.pixels.len()
    }

    fn send(&self, out: &mut impl Write) -> std::io::Result<()> {
        if let Some(tile) = &self.tile {
            if let Some(place) = crate::board::put(&self.pixels) {
                return tile.clone().with("").with(place).send(out);
            }
        }
        out.write_all(&self.head)?;
        out.write_all(&self.pixels)?;
        out.flush()
    }
}

pub fn say(m: &Msg) {
    queue(Packet::new(m, None));
}

pub fn frame(m: &Msg, pixels: Vec<u8>) {
    queue(Packet::new(m, Some(pixels)));
}

/// Sends a message after all that were sent before. One that finds nobody ends
/// the program, as nobody wants this page any more.
fn queue(bytes: Packet) {
    static MOUTH: OnceLock<Option<Sender<Packet>>> = OnceLock::new();
    let Some(mouth) = MOUTH.get_or_init(open) else {
        return write(&bytes);
    };
    *OWED.down_to(MOST) += bytes.len();
    if mouth.send(bytes).is_err() {
        std::process::exit(0);
    }
}
fn open() -> Option<Sender<Packet>> {
    let (to, from) = channel::<Packet>();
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
fn write(bytes: &Packet) {
    if bytes.send(&mut stdout().lock()).is_err() {
        std::process::exit(0);
    }
}
/// Waits until all of it has gone out, before the program ends.
pub fn is_heard() {
    drop(OWED.down_to(0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_keep_their_storage_and_wire_boundaries() {
        let mut stream = Vec::new();
        let mut expected = Vec::new();
        for data in [None, Some(Vec::new()), Some(vec![0x0a; 128 * 1024])] {
            let m = Msg::new(b'i', 37).with("rgb").num(128);
            let payload = data.as_ref().map(Vec::as_ptr);
            let original = match &data {
                Some(v) => m.clone().with(v.clone()),
                None => m.clone(),
            };
            let packet = Packet::new(&m, data);
            if let Some(ptr) = payload {
                assert_eq!(ptr, packet.pixels.as_ptr());
            }
            let before = stream.len();
            packet.send(&mut stream).unwrap();
            assert_eq!(stream.len() - before, packet.len());
            original.send(&mut expected).unwrap();
            assert_eq!(stream, expected);
        }
        let mut input = stream.as_slice();
        for size in [None, Some(0), Some(128 * 1024)] {
            let m = Msg::read(&mut input).unwrap();
            assert_eq!((m.kind, m.tab), (b'i', 37));
            assert_eq!(m.fields.get(2).map(Vec::len), size);
        }
        assert!(input.is_empty());
    }
}
