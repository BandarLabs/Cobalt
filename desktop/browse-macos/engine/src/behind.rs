//! A page that nobody looks at.
//!
//! It goes on with what its scripts do, as in any browser. What was only made
//! to be seen is given up after a moment: the tiles around the screen, the
//! pixels of its pictures, and what the painter keeps for the next time. The
//! screen itself stays, so whoever comes back finds it there at once.

use super::View;
use std::time::{Duration, Instant};

/// Who only passes a tab on the way to another one is back before that.
const PASSES: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Behind {
    since: Option<Instant>,
    rests: bool,
}
impl Behind {
    /// One that begins like that, if it does.
    pub fn from_the_start(yes: bool) -> Self {
        Behind {
            since: yes.then(Instant::now),
            rests: false,
        }
    }
    /// It is neither laid out nor painted until somebody looks at it again.
    pub fn rests(&self) -> bool {
        self.rests
    }
    /// Nobody looks at it now.
    pub fn is_one(&self) -> bool {
        self.since.is_some()
    }
    fn is_due(&self) -> bool {
        !self.rests && self.since.is_some_and(|s| s.elapsed() >= PASSES)
    }
}

impl View {
    /// Somebody looks at it now, or nobody does any more.
    pub(super) fn is_seen(&mut self, yes: bool) {
        if !yes {
            self.behind.since.get_or_insert_with(Instant::now);
            return;
        }
        self.behind.since = None;
        if std::mem::take(&mut self.behind.rests) {
            self.tiles.is_seen(true);
            self.photos.forget();
            // It may have become another one meanwhile.
            self.touched = true;
        }
    }
    /// Gives up what nobody will miss, once it has been behind for a moment.
    pub(super) fn looks_whether_it_rests(&mut self) {
        // Its scripts are held back until it has been drawn once.
        if !self.shown || !self.tiles.on || !self.behind.is_due() {
            return;
        }
        self.behind.rests = true;
        self.tiles.is_seen(false);
        // Only who is looked at has one.
        if let Some(m) = crate::board::goes() {
            super::say(&m);
        }
        self.gives_up_far_ones();
        self.photos = super::photos::Photos::default();
        self.painter = super::painter();
        self.p.vm.collect_garbage();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_that_is_passed_does_not_rest() {
        let mut b = Behind::from_the_start(false);
        assert!(!b.is_due());
        b = Behind::from_the_start(true);
        assert!(!b.is_due());
        b.since = Instant::now().checked_sub(PASSES);
        assert!(b.is_due());
        // It gives up what it has once and not again and again.
        b.rests = true;
        assert!(!b.is_due());
    }
}
