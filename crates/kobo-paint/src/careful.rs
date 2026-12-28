//! What is done with files that strangers have made.

use std::panic::{catch_unwind, AssertUnwindSafe};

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
    catch_unwind(AssertUnwindSafe(make)).unwrap_or(None)
}

#[cfg(test)]
mod tests {
    use super::or_none;

    #[test]
    fn a_picture_that_breaks_its_decoder_is_none_and_the_next_one_is_made() {
        let broken: Vec<u8> = Vec::new();
        assert_eq!(or_none(|| Some(broken[3])), None);
        assert_eq!(or_none(|| None::<u8>), None);
        assert_eq!(or_none(|| Some(7)), Some(7));
    }
}
