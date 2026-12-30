//! When a page that is changing under its reader is read again.
//!
//! Somebody types in it, an answer is being written out in it a word at a
//! time, a clock in it goes round. Each of those is a change to what the page
//! says, and following every one would have the reader's screen redrawn
//! several times a second. So a page is left until it has been still for a
//! moment. One that is never still is read now and then, and less often the
//! longer that goes on.

/// How long a page has to have been still, in seconds. Longer than a clock is
/// between two seconds, which would otherwise be still at each.
pub const STILL: f64 = 1.5;
/// How long one that is not still waits at first, and at most.
pub const FIRST: f64 = 6.0;
pub const MOST: f64 = 60.0;

#[derive(Clone, Copy, Debug, Default)]
pub struct Stirring {
    /// The moment of the last change that has not been read, in seconds on
    /// whatever clock the caller goes by.
    last: Option<f64>,
    /// Times in a row it was read without having been still.
    restless: u8,
}

impl Stirring {
    /// Something changed that has not been read.
    #[must_use]
    pub fn is_unread(&self) -> bool {
        self.last.is_some()
    }

    pub fn heard(&mut self, moment: f64) {
        self.last = Some(moment);
    }

    /// Another page is up, and whatever was changing went with the last one.
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    /// Whether to read the page now, when it was last read at `before`. Counted
    /// as read when so, and asked about again before long when not.
    pub fn is_time(&mut self, now: f64, before: f64, least: f64) -> bool {
        let Some(stirred) = self.last.filter(|_| now - before > least) else {
            return false;
        };
        if now - stirred >= STILL {
            self.restless = 0;
        } else if now - before >= (FIRST * f64::from(1_u16 << self.restless)).min(MOST) {
            self.restless = (self.restless + 1).min(8);
        } else {
            return false;
        }
        self.last = None;
        true
    }
}
