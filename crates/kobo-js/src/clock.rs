//! What time it is, for all that a script can notice and all that limits it.
//!
//! A device that is many times slower than the machine a page is tried on shows
//! faults that are not seen there: timers come due while one script runs, and
//! limits are reached that are far away otherwise. A tool may put in a clock of
//! its own, by which that happens here too.

use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

static OTHER: OnceLock<fn() -> Instant> = OnceLock::new();

pub fn now() -> Instant {
    OTHER.get().map_or_else(Instant::now, |now| now())
}
/// Lets this say the time from now on, in the whole program. To be called
/// before there is any page, and only the first call counts.
pub fn replace(now: fn() -> Instant) {
    let _ = OTHER.set(now);
}
/// Milliseconds since 1970, as `Date.now()` counts them.
pub fn date() -> f64 {
    let real = SystemTime::now().duration_since(UNIX_EPOCH);
    let ahead = OTHER.get().map(|now| now() - Instant::now());
    let since = real.unwrap_or_default() + ahead.unwrap_or_default();
    since.as_millis() as f64
}
