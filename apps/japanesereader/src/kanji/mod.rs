//! The thousand commonest kanji: what is known of each, and the day's work
//! of learning them.

pub mod data;
pub mod draw;
pub mod learned;
pub mod schedule;
mod screens;
#[cfg(test)]
mod tests;

use data::Book;
use kobo_sdk::clock::{Clock, Snapshot, SystemClock};
use kobo_sdk::prelude::*;
use learned::{Learned, NEW};
use schedule::{Memory, Task, MOST_REVIEWS};

/// The most new kanji in a day, however many have been asked for. A story can
/// give thirty in an evening, and thirty new ones are not learned in a day.
const MOST_NEW: usize = NEW[NEW.len() - 1];

/// Whether a letter is a kanji, taught here or not.
pub const fn is_kanji(letter: char) -> bool {
    matches!(letter, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}')
}

/// How a kanji stands with the person learning.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Standing {
    /// Not begun, and not among the next.
    Untouched,
    /// Among today's new kanji because its turn has come.
    Today,
    /// Asked for by name, and whether there is room for it today.
    Chosen { today: bool },
    /// Begun, with the days until it is asked again.
    Begun(i64),
}

#[derive(Default)]
pub struct Study {
    pub saved: Learned,
    pub book: Book,
    /// Whether the answer to the question is shown, and which page of it.
    pub shown: bool,
    pub page: usize,
    /// The day a test runs on, in place of the reader's clock.
    pub fixed_day: Option<i64>,
}

impl Study {
    /// The day on the reader's calendar. A reader whose clock cannot be read
    /// stays on the day it was last used, where nothing new falls due.
    fn today(&self) -> i64 {
        self.fixed_day.unwrap_or_else(|| {
            SystemClock::reader()
                .now()
                .ok()
                .and_then(Snapshot::local_day)
                .unwrap_or(self.saved.day)
        })
    }

    /// Puts yesterday's work away.
    pub fn turn_day(&mut self) {
        let today = self.today();
        if self.saved.day != today {
            self.saved.day = today;
            self.saved.asked = 0;
            self.saved.met = 0;
            self.saved.queue.clear();
        }
        if self.saved.queue.is_empty() {
            self.saved.studying = false;
        }
    }

    /// The kanji not begun that come next, as many as are left for today:
    /// those asked for, and then the next in the order of the thousand.
    fn fresh(&self) -> Vec<usize> {
        let room = MOST_NEW.saturating_sub(self.saved.met);
        let mut next: Vec<usize> = self
            .saved
            .chosen
            .iter()
            .filter_map(|letter| self.book.place(*letter))
            .filter(|at| !self.is_known(*at))
            .take(room)
            .collect();
        let left = self
            .saved
            .new_a_day
            .saturating_sub(self.saved.met + next.len());
        let usual: Vec<usize> = (0..self.book.kanji.len())
            .filter(|at| !self.is_known(*at) && !next.contains(at))
            .take(left)
            .collect();
        next.extend(usual);
        next
    }

    pub fn is_known(&self, at: usize) -> bool {
        self.saved.known.contains_key(&self.book.kanji[at].letter)
    }

    /// The day's work: what is left of it, or all of it when it has not been
    /// begun.
    pub fn work(&self) -> Vec<(Task, usize)> {
        if !self.saved.queue.is_empty() {
            return self
                .saved
                .queue
                .iter()
                .filter_map(|(task, letter)| Some((*task, self.book.place(*letter)?)))
                .collect();
        }
        let due = self
            .saved
            .known
            .iter()
            .filter_map(|(letter, memory)| Some((self.book.place(*letter)?, *memory)));
        schedule::day(due, self.saved.day, self.saved.asked, &self.fresh())
    }

    /// Days until anything falls due, when nothing is left for today.
    pub fn next_review(&self) -> Option<i64> {
        self.saved
            .known
            .values()
            .map(|memory| (memory.due - self.saved.day).max(1))
            .min()
    }

    pub fn standing(&self, at: usize) -> Standing {
        let letter = self.book.kanji[at].letter;
        if let Some(memory) = self.saved.known.get(&letter) {
            return Standing::Begun((memory.due - self.saved.day).max(0));
        }
        let today = self.work().contains(&(Task::Try, at));
        if self.saved.chosen.contains(&letter) {
            Standing::Chosen { today }
        } else if today {
            Standing::Today
        } else {
            Standing::Untouched
        }
    }

    /// Asks for a kanji before its turn. Work that has been begun takes it in
    /// while the day has room for it; work that has not is counted afresh.
    pub fn choose(&mut self, at: usize) {
        let letter = self.book.kanji[at].letter;
        if self.is_known(at) || self.saved.chosen.contains(&letter) {
            return;
        }
        self.saved.chosen.push(letter);
        let queue = &mut self.saved.queue;
        let new = queue.iter().filter(|(task, _)| *task == Task::Try).count();
        let waits = queue.iter().any(|(_, queued)| *queued == letter);
        if !queue.is_empty() && !waits && new + self.saved.met < MOST_NEW {
            queue.push((Task::Meet, letter));
            queue.push((Task::Try, letter));
        }
    }

    /// Takes back what `choose` did, for a kanji that has not been begun.
    pub fn leave(&mut self, at: usize) {
        let letter = self.book.kanji[at].letter;
        self.saved.chosen.retain(|chosen| *chosen != letter);
        self.saved.queue.retain(|(_, queued)| *queued != letter);
    }

    pub fn begin(&mut self) {
        self.saved.queue = self
            .work()
            .into_iter()
            .map(|(task, at)| (task, self.book.kanji[at].letter))
            .collect();
        self.saved.studying = !self.saved.queue.is_empty();
        self.shown = false;
        self.page = 0;
    }

    pub fn break_off(&mut self) {
        self.saved.studying = false;
        self.shown = false;
    }

    /// Moves on from the first thing in the queue.
    fn answered(&mut self, knew: bool) {
        if self.saved.queue.is_empty() {
            return;
        }
        let (task, letter) = self.saved.queue.remove(0);
        let today = self.saved.day;
        match task {
            // Knowing it a minute after reading the answer earns no rest.
            Task::Meet | Task::Again => {}
            Task::Try => {
                self.saved.met += 1;
                self.saved.known.insert(letter, Memory::new(today));
                self.saved.chosen.retain(|chosen| *chosen != letter);
            }
            Task::Review => {
                self.saved.asked = (self.saved.asked + 1).min(MOST_REVIEWS);
                let memory = self.saved.known.entry(letter).or_default();
                *memory = if knew {
                    memory.knew(today)
                } else {
                    memory.forgot(today)
                };
            }
        }
        if !knew && task != Task::Meet {
            self.saved.queue.push((Task::Again, letter));
        }
        self.shown = false;
        self.page = 0;
        self.saved.studying = !self.saved.queue.is_empty();
    }

    /// Answers a tap while the day's work is open. True when there is
    /// something new to save.
    pub fn act(&mut self, action: ActionId) -> bool {
        let asking = matches!(self.saved.queue.first(), Some((task, _)) if *task != Task::Meet);
        let knew = self.shown && action == action_id("knew");
        if knew || (!asking && action == action_id("met")) {
            self.answered(true);
        } else if self.shown && action == action_id("forgot") {
            self.answered(false);
        } else {
            if action == action_id("show") && asking {
                self.shown = true;
                self.page = 0;
            }
            return false;
        }
        true
    }

    /// Answers a tap on one of the two choices of the Learn tab. True when
    /// it was one.
    pub fn set(&mut self, action: ActionId) -> bool {
        if action == action_id("ask-kanji") || action == action_id("ask-meaning") {
            self.saved.meaning_first = action == action_id("ask-meaning");
            return true;
        }
        let count = NEW
            .iter()
            .find(|count| action == action_id(&format!("new-{count}")));
        if let Some(count) = count {
            self.saved.new_a_day = *count;
            // Counted again from what is due. Nothing answered is lost by
            // it: a kanji forgotten today is due tomorrow all the same.
            self.saved.queue.clear();
        }
        count.is_some()
    }
}
