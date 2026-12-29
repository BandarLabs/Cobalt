//! What waits in a window whose page is put aside, and goes on when the page
//! is shown again.

use super::{Line, Run, Tasks, Timer, What};
use kobo_js::{Marker, RealmId, Value};
use std::collections::VecDeque;
use std::time::Instant;

/// All that waited for one window when its page was put aside.
pub struct Paused {
    line: Line,
    frames: Vec<(u32, Value, RealmId)>,
    idle: Vec<(u32, Value, RealmId)>,
    /// When that was. As long as the page is not shown, no time passes for its
    /// timers.
    since: Instant,
}
impl Paused {
    pub fn trace(&self, m: &mut Marker) {
        self.values(|v| m.value(v));
    }
    /// Gives everything that is kept for scripts.
    pub fn values(&self, mut give: impl FnMut(Value)) {
        self.line.ready.iter().for_each(|t| give(t.1));
        for t in self.line.timers.values() {
            match &t.what {
                What::Native(_, v) => give(*v),
                What::Script { code, args, .. } => {
                    give(*code);
                    args.iter().for_each(|&v| give(v));
                }
            }
        }
        let frames = self.frames.iter().chain(&self.idle);
        frames.for_each(|f| give(f.1));
    }
}
impl Tasks {
    /// Takes out what waits for a window of the page, which is not to go on for
    /// now.
    pub fn pause(&mut self, r: RealmId) -> Paused {
        let since = self.now();
        let mut line = Line::default();
        let all = std::mem::take(&mut self.page.ready);
        let is_own = |t: &(Run, Value, u64, RealmId)| t.3 == r;
        let (own, others): (VecDeque<_>, VecDeque<_>) = all.into_iter().partition(is_own);
        (line.ready, self.page.ready) = (own, others);
        self.page.round = self.page.round.min(self.page.ready.len());
        let timers = &mut self.page.timers;
        let of_window = |t: &(&(Instant, u64), &Timer)| t.1.realm == r;
        let own: Vec<(Instant, u64)> = timers.iter().filter(of_window).map(|t| *t.0).collect();
        for at in own {
            if let Some(t) = timers.remove(&at) {
                self.timer_places.remove(&t.id);
                line.timers.insert(at, t);
            }
        }
        let is_own = |f: &(u32, Value, RealmId)| f.2 == r;
        let mut frames: Vec<_> = self.drawing.iter().copied().filter(is_own).collect();
        frames.extend(self.frames.iter().copied().filter(is_own));
        let mut idle: Vec<_> = self.resting.iter().copied().filter(is_own).collect();
        idle.extend(self.idle.iter().copied().filter(is_own));
        self.drawing.retain(|f| f.2 != r);
        self.frames.retain(|f| f.2 != r);
        self.resting.retain(|f| f.2 != r);
        self.idle.retain(|f| f.2 != r);
        Paused {
            line,
            frames,
            idle,
            since,
        }
    }
    /// Puts back what was taken out. Timers have as long to go as they had
    /// then.
    pub fn resume(&mut self, mut paused: Paused) {
        let passed = self.now().saturating_duration_since(paused.since);
        self.page.ready.append(&mut paused.line.ready);
        for ((at, turn), t) in paused.line.timers {
            let at = (at + passed, turn);
            self.timer_places.insert(t.id, at);
            self.page.timers.insert(at, t);
        }
        self.frames.append(&mut paused.frames);
        self.idle.append(&mut paused.idle);
        self.draw = true;
    }
}

#[cfg(test)]
mod tests {
    use super::Tasks;
    use crate::task::{Timer, What};
    use kobo_js::{Res, Value, Vm};
    use std::time::Duration;

    fn nothing(_: &mut Vm, _: Value) -> Res<()> {
        Ok(())
    }

    #[test]
    fn a_window_that_is_put_aside_keeps_what_waits_for_it_until_it_is_shown() {
        let mut all = Tasks::default();
        all.add(3, nothing, Value::ZERO);
        all.add(4, nothing, Value::ZERO);
        let at = (all.now() + Duration::from_secs(5), 7);
        let timer = Timer {
            id: 9,
            nesting: 0,
            realm: 3,
            what: What::Native(nothing, Value::ZERO),
        };
        all.page.timers.insert(at, timer);
        all.timer_places.insert(9, at);
        let paused = all.pause(3);
        assert_eq!(all.page.ready.len(), 1);
        assert!(!all.is_set(9));
        assert!(all.next_timer().is_none());
        let mut kept = 0;
        paused.values(|_| kept += 1);
        assert_eq!(kept, 2);
        all.skip_to(all.now() + Duration::from_secs(60));
        all.resume(paused);
        assert_eq!(all.page.ready.len(), 2);
        assert!(all.is_set(9));
        assert!(all.next_timer().is_some_and(|t| t > all.now()));
    }
}
