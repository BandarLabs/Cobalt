//! When a kanji is asked again.
//!
//! A kanji that was known is asked after a longer rest each time, and one
//! that was forgotten goes half way back and is asked the next day. The rests
//! are few and written out below, so that what the app does can be told in a
//! sentence and checked by hand.

/// Days until the next question after knowing it once, twice and so on.
pub const RESTS: [i64; 9] = [1, 3, 7, 16, 35, 75, 150, 300, 365];

/// The most asked in one day. After a month away three hundred may be due,
/// and a queue of that length is a reason not to begin.
pub const MOST_REVIEWS: usize = 30;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Memory {
    /// How many rests it has earned.
    pub step: usize,
    /// The day it is due, counted from 1 January 1970.
    pub due: i64,
}

impl Memory {
    /// A kanji just learned: asked again tomorrow.
    pub fn new(today: i64) -> Self {
        Self {
            step: 0,
            due: today + RESTS[0],
        }
    }

    pub fn knew(self, today: i64) -> Self {
        let step = (self.step + 1).min(RESTS.len() - 1);
        Self {
            step,
            due: today + RESTS[step],
        }
    }

    pub fn forgot(self, today: i64) -> Self {
        Self {
            step: self.step / 2,
            due: today + RESTS[0],
        }
    }
}

/// What is to be done with a kanji in a session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Task {
    /// Look at it for the first time.
    Meet,
    /// Say what it means, for the first time after meeting it.
    Try,
    /// Say what it means, after a rest.
    Review,
    /// Say it again, having forgotten it in this session. This does not
    /// count towards a longer rest.
    Again,
}

/// The day's work: what is due, the longest overdue first, then the new
/// kanji, first to look at and then to be asked.
pub fn day(
    due: impl Iterator<Item = (usize, Memory)>,
    today: i64,
    asked: usize,
    fresh: &[usize],
) -> Vec<(Task, usize)> {
    let mut due: Vec<(i64, usize)> = due
        .filter(|(_, memory)| memory.due <= today)
        .map(|(kanji, memory)| (memory.due, kanji))
        .collect();
    due.sort_unstable();
    due.truncate(MOST_REVIEWS.saturating_sub(asked));
    let mut queue: Vec<(Task, usize)> = due
        .into_iter()
        .map(|(_, kanji)| (Task::Review, kanji))
        .collect();
    queue.extend(fresh.iter().map(|kanji| (Task::Meet, *kanji)));
    queue.extend(fresh.iter().map(|kanji| (Task::Try, *kanji)));
    queue
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knowing_a_kanji_each_time_makes_every_rest_longer() {
        let mut today = 20_000;
        let mut memory = Memory::new(today);
        let mut rests = vec![memory.due - today];
        for _ in 0..RESTS.len() - 1 {
            today = memory.due;
            memory = memory.knew(today);
            rests.push(memory.due - today);
        }
        assert_eq!(rests, RESTS);
        assert_eq!(memory.knew(memory.due).due - memory.due, 365);
    }

    #[test]
    fn forgetting_goes_half_way_back_and_asks_tomorrow() {
        let memory = Memory { step: 5, due: 100 };
        let forgot = memory.forgot(100);
        assert_eq!(forgot, Memory { step: 2, due: 101 });
        assert_eq!(forgot.knew(101).due, 101 + RESTS[3]);
        assert_eq!(Memory { step: 0, due: 5 }.forgot(9).step, 0);
    }

    #[test]
    fn the_day_begins_with_what_has_waited_longest() {
        let memory = |due: i64| Memory { step: 1, due };
        let all = [(7, memory(10)), (3, memory(8)), (9, memory(12))];
        let queue = day(all.into_iter(), 10, 0, &[20, 21]);
        assert_eq!(
            queue,
            [
                (Task::Review, 3),
                (Task::Review, 7),
                (Task::Meet, 20),
                (Task::Meet, 21),
                (Task::Try, 20),
                (Task::Try, 21),
            ]
        );
    }

    #[test]
    fn a_long_time_away_does_not_make_a_long_day() {
        let all = (0..300).map(|kanji| (kanji, Memory { step: 1, due: 1 }));
        assert_eq!(day(all.clone(), 90, 0, &[]).len(), MOST_REVIEWS);
        assert_eq!(day(all.clone(), 90, 25, &[]).len(), 5);
        assert!(day(all, 90, MOST_REVIEWS, &[]).is_empty());
    }
}
