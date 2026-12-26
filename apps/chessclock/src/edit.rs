//! Making a clock of one's own out of any other.

use crate::keep::MOST_TIME;
use crate::presets::Clock;
use crate::timing::{Method, Player, Stage};

const SECOND: u64 = 1_000;
const MINUTE: u64 = 60 * SECOND;

/// The ways of timing in the order they are offered.
pub const METHODS: [&str; 6] = [
    "Increment",
    "Delay",
    "Bronstein",
    "Hourglass",
    "Byo-yomi",
    "Canadian",
];

#[derive(Clone, Debug)]
pub struct Draft {
    pub clock: Clock,
    /// The place of the clock this takes the place of, among the owner's own.
    pub replaces: Option<usize>,
    pub tab: usize,
    /// White and Black have times of their own.
    pub odds: bool,
    /// There was no room to keep it.
    pub full: bool,
}

/// The next value along a line whose steps grow with it: each entry is where
/// a step begins to be used, and the step.
fn along(value: u64, up: bool, steps: &[(u64, u64)], (least, most): (u64, u64)) -> u64 {
    let below = if up { value } else { value.saturating_sub(1) };
    let step = steps
        .iter()
        .rev()
        .find(|(from, _)| below >= *from)
        .map_or(SECOND, |(_, step)| *step);
    let next = if up {
        (value / step + 1) * step
    } else {
        below / step * step
    };
    next.clamp(least, most)
}

pub fn main_time(value: u64, up: bool) -> u64 {
    let steps = [
        (0, 30 * SECOND),
        (2 * MINUTE, MINUTE),
        (20 * MINUTE, 5 * MINUTE),
        (60 * MINUTE, 10 * MINUTE),
        (180 * MINUTE, 30 * MINUTE),
    ];
    along(value, up, &steps, (30 * SECOND, MOST_TIME))
}

/// Time given for one move, down to none.
pub fn move_time(value: u64, up: bool, least: u64) -> u64 {
    let steps = [
        (0, SECOND),
        (15 * SECOND, 5 * SECOND),
        (60 * SECOND, 30 * SECOND),
        (5 * MINUTE, MINUTE),
    ];
    along(value, up, &steps, (least, 30 * MINUTE))
}

pub const fn method_place(method: Method) -> usize {
    match method {
        Method::Increment(_) => 0,
        Method::Delay(_) => 1,
        Method::Bronstein(_) => 2,
        Method::Hourglass => 3,
        Method::Byoyomi { .. } => 4,
        Method::Canadian { .. } => 5,
    }
}

impl Draft {
    pub fn of(clock: Clock, replaces: Option<usize>) -> Self {
        Self {
            odds: clock.control.time[0] != clock.control.time[1],
            clock,
            replaces,
            tab: 0,
            full: false,
        }
    }

    pub fn toggle_odds(&mut self) {
        self.odds = !self.odds;
        let time = &mut self.clock.control.time;
        if self.odds {
            // Half the time for Black is where talk of odds usually begins.
            time[1] = main_time(time[0] / 2 + 1, false);
        } else {
            time[1] = time[0];
        }
    }

    /// Changes how the clock is timed, and keeps the seconds a player gets
    /// where the new way has them too.
    pub fn set_method(&mut self, place: usize) {
        if place == method_place(self.clock.control.method) {
            return;
        }
        // The two ways that belong to Go bring its order of play with them,
        // and take it away again.
        let was_go = method_place(self.clock.control.method) >= 4;
        if was_go != (place >= 4) {
            self.clock.first = if place >= 4 {
                Player::Black
            } else {
                Player::White
            };
        }
        let each = match self.clock.control.method {
            Method::Increment(ms) | Method::Delay(ms) | Method::Bronstein(ms) if ms > 0 => ms,
            _ => 5 * SECOND,
        };
        self.clock.control.method = match place {
            0 => Method::Increment(each),
            1 => Method::Delay(each),
            2 => Method::Bronstein(each),
            3 => Method::Hourglass,
            4 => Method::Byoyomi {
                periods: 3,
                period: 30 * SECOND,
            },
            _ => Method::Canadian {
                stones: 15,
                time: 5 * MINUTE,
            },
        };
        if place == 3 {
            self.clock.control.stages.clear();
        }
    }

    pub fn step_time(&mut self, player: Option<Player>, up: bool) {
        let time = &mut self.clock.control.time;
        match player {
            Some(player) => {
                let slot = &mut time[player.index()];
                *slot = main_time(*slot, up);
            }
            None => *time = [main_time(time[0], up); 2],
        }
    }

    pub fn step_each(&mut self, up: bool) {
        self.clock.control.method = match self.clock.control.method {
            Method::Increment(ms) => Method::Increment(move_time(ms, up, 0)),
            Method::Delay(ms) => Method::Delay(move_time(ms, up, SECOND)),
            Method::Bronstein(ms) => Method::Bronstein(move_time(ms, up, SECOND)),
            Method::Byoyomi { periods, period } => Method::Byoyomi {
                periods,
                period: move_time(period, up, 5 * SECOND),
            },
            Method::Canadian { stones, time } => Method::Canadian {
                stones,
                time: move_time(time, up, 30 * SECOND),
            },
            Method::Hourglass => Method::Hourglass,
        };
    }

    pub fn step_many(&mut self, up: bool) {
        let step = |many: u32, by: u32, most: u32| {
            if up {
                (many + by).min(most)
            } else {
                many.saturating_sub(by).max(1)
            }
        };
        match &mut self.clock.control.method {
            Method::Byoyomi { periods, .. } => *periods = step(*periods, 1, 20),
            // Stones go by fives, from one: 1, 5, 10.
            Method::Canadian { stones, .. } => {
                *stones = if *stones == 1 && up {
                    5
                } else {
                    step(*stones, 5, 50)
                };
            }
            _ => {}
        }
    }

    pub fn toggle_stage(&mut self) {
        let stages = &mut self.clock.control.stages;
        if stages.is_empty() {
            stages.push(Stage {
                after: 40,
                add: 30 * MINUTE,
            });
        } else {
            stages.clear();
        }
    }

    pub fn step_stage(&mut self, moves: bool, up: bool) {
        let Some(stage) = self.clock.control.stages.first_mut() else {
            return;
        };
        if moves {
            stage.after = if up {
                (stage.after + 5).min(100)
            } else {
                stage.after.saturating_sub(5).max(5)
            };
        } else {
            stage.add = main_time(stage.add, up);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stepping_up_and_down_a_line_of_times_visits_the_same_places() {
        let mut up = vec![30 * SECOND];
        while let Some(&last) = up.last().filter(|last| **last < MOST_TIME) {
            up.push(main_time(last, true));
        }
        let mut down = vec![MOST_TIME];
        while let Some(&last) = down.last().filter(|last| **last > 30 * SECOND) {
            down.push(main_time(last, false));
        }
        down.reverse();
        assert_eq!(up, down);
        for wanted in [3, 5, 10, 15, 25, 60, 90, 120] {
            assert!(up.contains(&(wanted * MINUTE)), "{wanted} minutes");
        }
    }

    #[test]
    fn black_moves_first_only_while_the_way_of_timing_is_one_of_go() {
        let mut draft = Draft::of(crate::presets::chess().swap_remove(0), None);
        for (place, first) in [(4, Player::Black), (5, Player::Black), (0, Player::White)] {
            draft.set_method(place);
            assert_eq!(draft.clock.first, first);
        }
    }

    #[test]
    fn the_time_for_a_move_goes_down_to_none() {
        assert_eq!(move_time(SECOND, false, 0), 0);
        assert_eq!(move_time(0, false, 0), 0);
        assert_eq!(move_time(15 * SECOND, true, 0), 20 * SECOND);
        assert_eq!(move_time(20 * SECOND, false, 0), 15 * SECOND);
        assert_eq!(move_time(15 * SECOND, false, 0), 14 * SECOND);
    }
}
