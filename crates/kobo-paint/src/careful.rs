//! What is done with files that strangers have made.

use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};

thread_local! {
    static AT_WORK: Cell<bool> = const { Cell::new(false) };
}

/// Does something with a picture of which nobody knows who made it. One that
/// its decoder stumbles over is a broken picture, as is one that it refuses,
/// and what else is on the page is still there.
///
/// That holds only for a program that is built to unwind. Any other ends at the
/// first panic, whatever is said here.
///
/// Nothing that `make` was in the middle of may be used after it. What it is
/// given here are files, and what it makes of them is its own until it is done.
pub fn or_none<T>(make: impl FnOnce() -> Option<T>) -> Option<T> {
    let was = AT_WORK.replace(true);
    let made = catch_unwind(AssertUnwindSafe(make));
    AT_WORK.set(was);
    made.unwrap_or(None)
}
/// Whether this thread is in [`or_none`] now. A program that wants to end at
/// every other panic can ask this when it hears of one.
pub fn is_at_work() -> bool {
    AT_WORK.get()
}

#[cfg(test)]
mod tests {
    use super::{is_at_work, or_none};

    #[test]
    fn a_picture_that_breaks_its_decoder_is_none_and_the_next_one_is_made() {
        let broken: Vec<u8> = Vec::new();
        assert_eq!(or_none(|| Some(broken[3])), None);
        assert_eq!(or_none(|| None::<u8>), None);
        assert_eq!(or_none(|| Some(7)), Some(7));
    }

    #[test]
    fn it_is_known_when_a_panic_is_only_about_a_picture() {
        assert!(!is_at_work());
        // One within another ends before the one around it.
        let within = or_none(|| {
            or_none(|| -> Option<()> { panic!("a broken file") });
            Some(is_at_work())
        });
        assert_eq!((within, is_at_work()), (Some(true), false));
    }
}
