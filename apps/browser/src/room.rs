//! How much more memory Browse may take.
//!
//! An app that maps more than 256 MB, or 384 MB on a reader with swap, is ended
//! where it stands, and the owner is back at the launcher. Scripts, nodes and
//! pictures each have a limit of their own, but a page may come close to all of
//! them at once, and what the allocator holds between them is in none. So
//! Browse asks for the room itself now and then, and a page makes do with less
//! before there is none.
//!
//! Between two of those times a page may still take all that is left: one step
//! of it can lay out a long page or read a large file. For that something is
//! held back, see [`kobo_spare`].

use std::time::{Duration, Instant};

/// What is held back. The largest answer there is takes 16 MB, and one step of
/// a page seldom takes more.
#[cfg(any(target_env = "musl", test))]
pub(crate) const SPARE: usize = 24 << 20;
/// With less than this left beside that, a page lets go of what it can fetch or
/// make again.
const LITTLE: usize = 40 << 20;
/// With less than this left even then, its scripts end.
const NONE: usize = 8 << 20;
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
        let is_held = is_held();
        if is_held && self.asked.is_some_and(|at| at.elapsed() < OFTEN) {
            return Room::Enough;
        }
        self.asked = Some(Instant::now());
        // Once all was gone there is garbage enough to look for, even if some
        // of it is back by now.
        if is_held && is_there(LITTLE) {
            return Room::Enough;
        }
        if self.gave_back.is_none_or(|at| at.elapsed() > AGAIN) {
            self.gave_back = Some(Instant::now());
            // Asked at once after that, as it may not have been enough.
            self.asked = None;
            return Room::Little;
        }
        if hold() && is_there(NONE) {
            Room::Enough
        } else {
            Room::None
        }
    }
}

/// Whether there is enough for something that is only nice to have.
pub(crate) fn is_ample() -> bool {
    is_held() && is_there(2 * LITTLE)
}

/// Whether a script had better stop where it is, as there is hardly any memory
/// for it. Asked while it runs.
pub(crate) fn is_tight() -> bool {
    !is_held() || !is_there(NONE)
}

/// Sets aside what is held back, unless it is. False when there is no room.
pub(crate) fn hold() -> bool {
    #[cfg(test)]
    if let Some(left) = LEFT.get() {
        let has = SPARE <= left;
        IS_HELD.set(has);
        return has;
    }
    #[cfg(target_env = "musl")]
    return crate::MEMORY.hold();
    #[cfg(not(target_env = "musl"))]
    true
}
fn is_held() -> bool {
    #[cfg(test)]
    if LEFT.get().is_some() {
        return IS_HELD.get();
    }
    #[cfg(target_env = "musl")]
    return crate::MEMORY.is_held();
    #[cfg(not(target_env = "musl"))]
    true
}

/// Whether so much could be had in one piece. Nothing is written to it, so it
/// takes address space for a moment, which is what is limited, and no memory.
pub(crate) fn is_there(bytes: usize) -> bool {
    #[cfg(test)]
    if let Some(left) = LEFT.get() {
        return bytes <= left;
    }
    #[cfg(target_env = "musl")]
    return crate::MEMORY.has(bytes);
    #[cfg(not(target_env = "musl"))]
    {
        let mut room: Vec<u8> = Vec::new();
        let has = room.try_reserve_exact(bytes).is_ok();
        // Otherwise a compiler may see that nobody uses it and leave it out.
        std::hint::black_box(&room);
        has
    }
}

#[cfg(test)]
thread_local! {
    /// What a test says is left.
    pub(crate) static LEFT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Whether something is held back then.
    pub(crate) static IS_HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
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
        LEFT.set(Some(30 << 20));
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
