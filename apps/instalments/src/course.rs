//! One novel being read in parts: what has been read, what is next and when.
//!
//! Only the parts already read are written down. The parts to come are worked
//! out from the place the next one starts, so a new length or new days take
//! hold from there and nothing already read changes. Dates are worked out
//! from today for the same reason: a day missed moves every later date along
//! by itself, and two parts are never due at once.

use crate::days::Days;
use kobo_classics::{minutes, Map, WORDS_A_MINUTE};

/// A part that is behind the reader.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Past {
    /// Where it starts and ends in the text.
    pub from: u32,
    pub to: u32,
    /// The day it was read, when the reader knew what day it was.
    pub day: Option<i64>,
    /// Passed over by going on to a later part, and not read since.
    pub left_out: bool,
}

/// A novel being read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Course {
    /// The novel's number at Project Gutenberg.
    pub id: u32,
    /// How long a part should be.
    pub minutes: u16,
    pub days: Days,
    /// Where the next part starts.
    pub from: u32,
    /// The day the last part was finished in its turn. Reading an old part
    /// again does not count.
    pub last: Option<i64>,
    pub finished: bool,
    pub past: Vec<Past>,
}

/// What the day has for the reader.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Standing {
    /// There is a part to read today.
    Due,
    /// Today's part has been read.
    ReadToday,
    /// This is not one of the days chosen.
    DayOff,
    /// There are no parts left.
    Finished,
}

/// Where a part stands among the others.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Turn {
    Read(Option<i64>),
    LeftOut,
    Next(Option<i64>),
    Later(Option<i64>),
}

/// One part as a list or a page shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Part {
    /// Counted from one.
    pub number: usize,
    pub from: u32,
    pub to: u32,
    pub words: u32,
    /// The chapter it starts in, and whether it starts there too.
    pub chapter: String,
    pub starts_chapter: bool,
    pub turn: Turn,
}

impl Part {
    pub fn minutes(&self) -> u32 {
        minutes(self.words)
    }

    /// The chapter it starts in, marked when the chapter began before it.
    pub fn starts_in(&self) -> String {
        if self.starts_chapter {
            self.chapter.clone()
        } else {
            format!("{}, continued", self.chapter)
        }
    }
}

impl Course {
    pub const fn new(id: u32, minutes: u16, days: Days) -> Self {
        Self {
            id,
            minutes,
            days,
            from: 0,
            last: None,
            finished: false,
            past: Vec::new(),
        }
    }

    /// How long a part should be, in words.
    fn target(&self) -> u32 {
        u32::from(self.minutes) * WORDS_A_MINUTE
    }

    pub fn standing(&self, today: Option<i64>) -> Standing {
        if self.finished {
            return Standing::Finished;
        }
        let Some(today) = today else {
            // With no date to go by, the next part is always there to read.
            return Standing::Due;
        };
        if self.last == Some(today) {
            Standing::ReadToday
        } else if self.days.has_day(today) {
            Standing::Due
        } else {
            Standing::DayOff
        }
    }

    /// The day the next part is for.
    pub fn next_day(&self, today: Option<i64>) -> Option<i64> {
        let today = today?;
        let first = if self.last == Some(today) {
            today + 1
        } else {
            today
        };
        Some(self.days.on_or_after(first))
    }

    /// Every part from the first to the last.
    pub fn parts(&self, map: &Map, today: Option<i64>) -> Vec<Part> {
        let mut parts: Vec<Part> = self
            .past
            .iter()
            .enumerate()
            .map(|(at, past)| {
                let turn = if past.left_out {
                    Turn::LeftOut
                } else {
                    Turn::Read(past.day)
                };
                part(map, at + 1, past.from, past.to, turn)
            })
            .collect();
        if self.finished {
            return parts;
        }
        let plan = map.plan(self.target());
        let mut day = self.next_day(today);
        for (from, to) in plan.readings(map.joint_at(self.from)) {
            let turn = if parts.len() == self.past.len() {
                Turn::Next(day)
            } else {
                Turn::Later(day)
            };
            let joints = map.joints();
            let (from, to) = (joints[from].at, joints[to].at);
            parts.push(part(map, parts.len() + 1, from, to, turn));
            day = day.map(|day| self.days.on_or_after(day + 1));
        }
        parts
    }

    /// Puts the next part behind the reader.
    pub fn finish(&mut self, part: &Part, map: &Map, today: Option<i64>) {
        self.past.push(Past {
            from: part.from,
            to: part.to,
            day: today,
            left_out: false,
        });
        self.last = today;
        self.go_on_from(part.to, map);
    }

    /// Marks a part that was left out as read after all.
    pub fn catch_up(&mut self, from: u32, today: Option<i64>) {
        if let Some(past) = self
            .past
            .iter_mut()
            .find(|past| past.from == from && past.left_out)
        {
            past.left_out = false;
            past.day = today;
        }
    }

    /// Goes on to a later part and leaves out those before it.
    pub fn jump_to(&mut self, number: usize, map: &Map) {
        let between: Vec<Part> = self
            .parts(map, None)
            .into_iter()
            .filter(|part| {
                part.number < number && matches!(part.turn, Turn::Next(_) | Turn::Later(_))
            })
            .collect();
        for part in &between {
            self.past.push(Past {
                from: part.from,
                to: part.to,
                day: None,
                left_out: true,
            });
        }
        if let Some(last) = between.last() {
            self.go_on_from(last.to, map);
        }
    }

    fn go_on_from(&mut self, at: u32, map: &Map) {
        self.from = at;
        self.finished = at >= map.length();
    }

    /// Fits what was written down to a text that may have been fetched again
    /// and changed length since.
    pub fn settle(&mut self, map: &Map) {
        let length = map.length();
        self.past.retain(|past| past.from < length);
        for past in &mut self.past {
            past.to = past.to.min(length);
        }
        if self.finished {
            self.from = length;
        } else {
            // Never the end itself: that would be a part with no words in it.
            let joints = map.joints();
            let last = joints.len().saturating_sub(2);
            self.from = joints[map.joint_at(self.from).min(last)].at;
        }
    }

    /// The first and the last day a part was read.
    pub fn span(&self) -> Option<(i64, i64)> {
        let mut days = self.past.iter().filter_map(|past| past.day);
        let first = days.next()?;
        Some(days.fold((first, first), |(low, high), day| {
            (low.min(day), high.max(day))
        }))
    }
}

fn part(map: &Map, number: usize, from: u32, to: u32, turn: Turn) -> Part {
    let joints = map.joints();
    let (start, end) = (map.joint_at(from), map.joint_at(to));
    let (chapter, starts_chapter) = map
        .chapter_at(start)
        .map_or((String::new(), true), |(name, starts)| {
            (name.to_owned(), starts)
        });
    Part {
        number,
        from,
        to,
        words: joints[end].words.saturating_sub(joints[start].words),
        chapter,
        starts_chapter,
        turn,
    }
}

#[cfg(test)]
mod tests {
    use super::{Course, Standing, Turn};
    use crate::days::Days;
    use kobo_classics::cut::MapBuilder;
    use kobo_classics::{Kind, Map};

    /// Friday 25 December 2026.
    const FRIDAY: i64 = 20_812;

    /// Twelve chapters of 2,400 words, which is ten minutes each.
    fn book() -> Map {
        let mut map = MapBuilder::default();
        for chapter in 1..=12 {
            let heading = format!("Chapter {chapter}");
            map.push(Kind::Division, &heading, heading.len() + 2);
            let paragraph = "word ".repeat(238);
            for at in 0..10 {
                let kind = if at == 0 {
                    Kind::First
                } else {
                    Kind::Paragraph
                };
                map.push(kind, paragraph.trim_end(), paragraph.len() + 1);
            }
        }
        map.finish()
    }

    fn course(minutes: u16) -> Course {
        Course::new(1, minutes, Days::EVERY)
    }

    #[test]
    fn parts_end_at_chapters_and_carry_the_days_they_are_for() {
        let parts = course(20).parts(&book(), Some(FRIDAY));
        assert_eq!(parts.len(), 6);
        assert_eq!(parts[0].turn, Turn::Next(Some(FRIDAY)));
        assert_eq!(parts[5].turn, Turn::Later(Some(FRIDAY + 5)));
        assert_eq!(parts[1].chapter, "Chapter 3");
        assert!(parts.iter().all(|part| part.starts_chapter));
        assert!(parts.iter().all(|part| part.minutes() == 20));
        assert_eq!(parts[5].to, book().length());
    }

    #[test]
    fn finishing_a_part_ends_the_day_and_the_next_is_for_the_next_day() {
        let map = book();
        let mut course = course(20);
        assert_eq!(course.standing(Some(FRIDAY)), Standing::Due);
        let first = course.parts(&map, Some(FRIDAY)).swap_remove(0);
        course.finish(&first, &map, Some(FRIDAY));
        assert_eq!(course.standing(Some(FRIDAY)), Standing::ReadToday);
        assert_eq!(course.next_day(Some(FRIDAY)), Some(FRIDAY + 1));
        let parts = course.parts(&map, Some(FRIDAY));
        assert_eq!(parts.len(), 6);
        assert_eq!(parts[0].turn, Turn::Read(Some(FRIDAY)));
        assert_eq!(parts[1].turn, Turn::Next(Some(FRIDAY + 1)));
        assert_eq!(course.standing(Some(FRIDAY + 1)), Standing::Due);
    }

    #[test]
    fn days_missed_move_the_dates_and_do_not_pile_up() {
        let map = book();
        let mut course = course(20);
        let first = course.parts(&map, Some(FRIDAY)).swap_remove(0);
        course.finish(&first, &map, Some(FRIDAY));
        // Ten days later there is one part to read, and not ten.
        let parts = course.parts(&map, Some(FRIDAY + 10));
        assert_eq!(parts[1].turn, Turn::Next(Some(FRIDAY + 10)));
        assert_eq!(parts[2].turn, Turn::Later(Some(FRIDAY + 11)));
    }

    #[test]
    fn only_the_days_chosen_have_a_part() {
        let mut course = course(20);
        course.days = Days::from_bits(0b001_1111).unwrap();
        assert_eq!(course.standing(Some(FRIDAY)), Standing::Due);
        assert_eq!(course.standing(Some(FRIDAY + 1)), Standing::DayOff);
        assert_eq!(course.next_day(Some(FRIDAY + 1)), Some(FRIDAY + 3));
        let parts = course.parts(&book(), Some(FRIDAY));
        assert_eq!(parts[1].turn, Turn::Later(Some(FRIDAY + 3)));
    }

    #[test]
    fn a_new_length_changes_only_the_parts_to_come() {
        let map = book();
        let mut course = course(20);
        let first = course.parts(&map, None).swap_remove(0);
        course.finish(&first, &map, None);
        course.minutes = 10;
        let parts = course.parts(&map, None);
        assert_eq!(parts.len(), 1 + 10);
        assert_eq!(parts[0].minutes(), 20);
        assert_eq!(parts[1].minutes(), 10);
        assert_eq!(parts[1].from, first.to);
    }

    #[test]
    fn a_part_passed_over_can_still_be_read() {
        let map = book();
        let mut course = course(20);
        course.jump_to(4, &map);
        let parts = course.parts(&map, Some(FRIDAY));
        assert_eq!(parts.len(), 6);
        assert!(parts[..3].iter().all(|part| part.turn == Turn::LeftOut));
        assert_eq!(parts[3].turn, Turn::Next(Some(FRIDAY)));
        course.catch_up(parts[1].from, Some(FRIDAY));
        let parts = course.parts(&map, Some(FRIDAY));
        assert_eq!(parts[1].turn, Turn::Read(Some(FRIDAY)));
        // The day still has its own part.
        assert_eq!(course.standing(Some(FRIDAY)), Standing::Due);
    }

    #[test]
    fn the_last_part_finishes_the_novel() {
        let map = book();
        let mut course = course(30);
        for day in 0.. {
            let today = Some(FRIDAY + day);
            let Some(next) = course
                .parts(&map, today)
                .into_iter()
                .find(|part| matches!(part.turn, Turn::Next(_)))
            else {
                break;
            };
            course.finish(&next, &map, today);
        }
        assert!(course.finished);
        assert_eq!(course.standing(Some(FRIDAY)), Standing::Finished);
        assert_eq!(course.past.len(), 4);
        assert_eq!(course.span(), Some((FRIDAY, FRIDAY + 3)));
        assert_eq!(course.parts(&map, None).len(), 4);
    }

    #[test]
    fn a_reader_that_does_not_know_the_date_still_has_a_part() {
        let map = book();
        let mut course = course(20);
        let first = course.parts(&map, None).swap_remove(0);
        assert_eq!(first.turn, Turn::Next(None));
        course.finish(&first, &map, None);
        assert_eq!(course.standing(None), Standing::Due);
        assert_eq!(course.next_day(None), None);
    }

    #[test]
    fn a_place_past_the_end_of_a_shorter_text_is_brought_back_into_it() {
        let map = book();
        let mut course = course(20);
        course.from = map.length() + 500;
        course.settle(&map);
        assert!(course.from < map.length());
        assert_eq!(course.parts(&map, None).len(), 1);
    }
}
