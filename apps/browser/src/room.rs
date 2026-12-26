//! How much more memory Browse may take.
//!
//! An app that maps more than 256 MB is ended where it stands, and the owner
//! is back at the launcher. Scripts, nodes and pictures each have a limit of
//! their own, but a page may come close to all of them at once, and what the
//! allocator holds between them is in none. So Browse asks for the room itself
//! now and then, and a page makes do with less before there is none.

use std::time::{Duration, Instant};

/// With less than this left, a page lets go of what it can fetch or make again.
/// The largest answer there is takes 16 MB, and twice that while it is read.
const LITTLE: usize = 64 << 20;
/// With less than this left even then, its scripts end.
const NONE: usize = 32 << 20;
/// Asking costs two calls into the system, and a step of a page may be over in
/// microseconds.
const OFTEN: Duration = Duration::from_millis(10);
/// To look for what can go takes a while, and there is no more of it at once.
const AGAIN: Duration = Duration::from_secs(3);

/// What a page has to do about its memory.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Room {
    Enough,
    Little,
    None,
}

#[derive(Default)]
pub(crate) struct Watch {
    asked: Option<Instant>,
    gave_back: Option<Instant>,
}

impl Watch {
    pub(crate) fn look(&mut self) -> Room {
        if self.asked.is_some_and(|at| at.elapsed() < OFTEN) {
            return Room::Enough;
        }
        self.asked = Some(Instant::now());
        if is_there(LITTLE) {
            return Room::Enough;
        }
        if self.gave_back.is_none_or(|at| at.elapsed() > AGAIN) {
            self.gave_back = Some(Instant::now());
            // Asked at once after that, as it may not have been enough.
            self.asked = None;
            return Room::Little;
        }
        if is_there(NONE) {
            Room::Enough
        } else {
            Room::None
        }
    }
}

/// Whether so much could be had in one piece. Nothing is written to it, so it
/// takes address space for a moment, which is what is limited, and no memory.
pub(crate) fn is_there(bytes: usize) -> bool {
    #[cfg(test)]
    if let Some(left) = LEFT.get() {
        return bytes <= left;
    }
    let mut room: Vec<u8> = Vec::new();
    let has = room.try_reserve_exact(bytes).is_ok();
    // Otherwise a compiler may see that nobody uses it and leave it out.
    std::hint::black_box(&room);
    has
}

#[cfg(test)]
thread_local! {
    /// What a test says is left.
    pub(crate) static LEFT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_gives_back_first_and_ends_its_scripts_only_when_that_did_not_help() {
        let mut watch = Watch::default();
        LEFT.set(Some(100 << 20));
        assert_eq!(watch.look(), Room::Enough);
        std::thread::sleep(OFTEN);
        LEFT.set(Some(50 << 20));
        assert_eq!(watch.look(), Room::Little);
        // It gave nothing, but what is left will do.
        assert_eq!(watch.look(), Room::Enough);
        LEFT.set(Some(20 << 20));
        std::thread::sleep(OFTEN);
        assert_eq!(watch.look(), Room::None);
    }

    #[test]
    fn asking_for_more_than_any_reader_has_is_refused_and_not_fatal() {
        assert!(is_there(1 << 20));
        assert!(!is_there(isize::MAX as usize));
    }
}
