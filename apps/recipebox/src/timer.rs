//! One kitchen timer, kept by the clock and not by counting, so that it is
//! right again after the reader has slept.

use kobo_sdk::{Context, Task, TaskId};
use std::time::{Duration, SystemTime};

/// A length of time as it is said: "20 min", "1 h 20 min".
pub fn length(minutes: u64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

pub struct Timer {
    minutes: u32,
    /// The step it was set on, from nought.
    step: usize,
    ends: SystemTime,
    tick: Option<TaskId>,
}

impl Timer {
    pub fn new(minutes: u32, step: usize, now: SystemTime) -> Self {
        Self {
            minutes,
            step,
            ends: now + Duration::from_secs(u64::from(minutes) * 60),
            tick: None,
        }
    }

    fn left(&self, now: SystemTime) -> Duration {
        self.ends.duration_since(now).unwrap_or_default()
    }

    /// Whether the time is up.
    pub fn is_over(&self, now: SystemTime) -> bool {
        self.left(now).is_zero()
    }

    /// Asks to be called when the number of minutes left next changes.
    pub fn arm(&mut self, context: &mut Context, now: SystemTime) {
        if self.tick.is_some() || self.is_over(now) {
            return;
        }
        let left = u32::try_from(self.left(now).as_secs()).unwrap_or(u32::MAX);
        self.tick = context.spawn(Task::Sleep {
            seconds: left.saturating_sub(1) % 60 + 1,
        });
    }

    /// Whether this task was the one asked for. The next has then to be
    /// asked for in its turn.
    pub fn ticked(&mut self, task: TaskId) -> bool {
        let own = self.tick == Some(task);
        if own {
            self.tick = None;
        }
        own
    }

    /// "12 min left", for a line that already says what is being cooked.
    pub fn short(&self, now: SystemTime) -> String {
        if self.is_over(now) {
            return "time is up".to_owned();
        }
        match self.left(now).as_secs().div_ceil(60) {
            0 | 1 => "under 1 min left".to_owned(),
            minutes => format!("{} left", length(minutes)),
        }
    }

    pub fn banner(&self, now: SystemTime) -> String {
        let step = self.step + 1;
        if !self.is_over(now) {
            return format!("Timer from step {step}: {}", self.short(now));
        }
        let late = now.duration_since(self.ends).unwrap_or_default().as_secs() / 60;
        let ago = if late < 2 {
            String::new()
        } else {
            format!(" {} ago", length(late))
        };
        format!(
            "Time was up{ago}: {} from step {step}",
            length(u64::from(self.minutes))
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_follow_the_clock_even_after_a_sleep() {
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let after = |seconds: u64| start + Duration::from_secs(seconds);
        let timer = Timer::new(20, 2, start);
        assert_eq!(timer.banner(start), "Timer from step 3: 20 min left");
        assert_eq!(
            Timer::new(180, 0, start).short(after(5_400)),
            "1 h 30 min left"
        );
        assert_eq!(timer.short(after(61)), "19 min left");
        assert_eq!(timer.short(after(1_170)), "under 1 min left");
        assert!(!timer.is_over(after(1_199)));
        assert!(timer.is_over(after(1_200)));
        assert_eq!(
            timer.banner(after(1_210)),
            "Time was up: 20 min from step 3"
        );
        assert_eq!(
            timer.banner(after(1_200 + 600)),
            "Time was up 10 min ago: 20 min from step 3"
        );
    }
}
