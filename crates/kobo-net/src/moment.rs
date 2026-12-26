//! When something happened, by two clocks.

use std::time::{Duration, Instant, SystemTime};

/// The moment something was last known to be good.
///
/// The clock that never goes back stands still while the reader sleeps, and a
/// connection or an address from before a night looked as if it had been used
/// a second ago. The clock on the wall knows about the night, but can be set.
/// So both are kept, and the one that says more time has passed is believed.
#[derive(Clone, Copy)]
pub struct Moment {
    since: Instant,
    noted: SystemTime,
}

impl Moment {
    pub fn now() -> Self {
        Self {
            since: Instant::now(),
            noted: SystemTime::now(),
        }
    }

    pub fn age(self) -> Duration {
        // A clock that was set back says nothing. The other one still counts.
        let by_the_wall = self.noted.elapsed().unwrap_or_default();
        self.since.elapsed().max(by_the_wall)
    }

    /// The same moment, had the reader slept for `night` since.
    #[cfg(test)]
    pub fn slept(self, night: Duration) -> Self {
        Self {
            noted: self.noted - night,
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, Moment, SystemTime};

    #[test]
    fn a_night_asleep_counts_and_a_clock_set_back_does_not() {
        let night = Duration::from_secs(8 * 3600);
        assert!(Moment::now().age() < Duration::from_secs(5));
        assert!(Moment::now().slept(night).age() >= night);
        let set_back = Moment {
            noted: SystemTime::now() + night,
            ..Moment::now()
        };
        assert!(set_back.age() < Duration::from_secs(5));
    }
}
