//! What the owner has read on this reader, and for how long.
//!
//! A day is a count of seconds and a count of pages, and a book is finished on
//! the day its last page was reached. Nothing here is read from another
//! application's database and nothing leaves the reader: the numbers come from
//! the time a book was open on the panel, which is the only thing Books knows
//! first-hand.
//!
//! # Why a day is a day number rather than a date
//!
//! The day a sitting belongs to is the owner's own local day, so a session
//! that runs past midnight belongs to the day it started and the day's totals
//! turn over when the reader's clock does, not when Greenwich's does. That
//! number is the count of days since 1970 in the reader's own offset, which
//! needs no calendar, no month lengths and no leap years to add up, and which
//! sorts. A date is written out only when the panel has to say one.
//!
//! # Why the record is bounded
//!
//! An application's store is small and shared with the covers, the places and
//! the articles. A year and a bit of days is what a reader's own year view
//! needs and it is a few kilobytes; past that the oldest days go. Finished
//! books are kept longer than days are, because "twelve books finished" is
//! the number an owner quotes and a day's minutes are not.
//!
//! # What is not counted
//!
//! A gap with no page turned in it is not reading. The panel sleeps, the
//! owner puts the reader down, and a book left open overnight is not a night
//! of reading. A sitting counts the time up to the last page turned and then
//! stops until the next one, so the record says what happened rather than how
//! long a file was open.

use std::collections::BTreeMap;

use kobo_sdk::StoreResult;

/// Where the record is kept.
pub const RECORD: &str = "reading-log-v1";

/// How many days of minutes are kept. A little over a year, so a year view is
/// whole and a reader who comes back after a fortnight still sees the year.
const KEEP_DAYS: u64 = 400;

/// How many finished books are kept.
const KEEP_FINISHED: usize = 240;

/// The most a sitting can add to one day.
///
/// Not a limit on reading, a limit on what a clock that jumped can do to the
/// record: a reader whose time was set years forward and then back would
/// otherwise carry a day nobody could have read.
const MAX_DAY_SECONDS: u32 = 24 * 60 * 60;

/// One day of reading.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Day {
    /// Seconds spent reading, counted to the last page turned.
    pub seconds: u32,
    /// Pages turned, which is not the same as pages read: a page turned back
    /// and forward again is two.
    pub pages: u32,
}

impl Day {
    /// Whether anything was read at all.
    #[must_use]
    pub fn any(self) -> bool {
        self.seconds > 0 || self.pages > 0
    }
}

/// A book read to its end, and the day it was.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Finished {
    pub day: u64,
    pub id: String,
}

/// Everything this reader remembers about how much it has been read.
#[derive(Clone, Debug, Default)]
pub struct Log {
    days: BTreeMap<u64, Day>,
    finished: Vec<Finished>,
    loaded: bool,
}

impl Log {
    /// Takes the store's answer. Returns whether anything changed on the
    /// panel, which is only ever true on the first answer.
    pub fn load(&mut self, result: StoreResult) -> bool {
        if self.loaded {
            return false;
        }
        if let StoreResult::Loaded { value, .. } = result {
            let bytes = value.unwrap_or_default();
            let read = decode(&bytes);
            // Days counted before the store answered are the reader's own, and
            // the store's are the history it kept, so the two are added
            // together rather than one replacing the other: a save may never
            // throw away a day that was read.
            let counted = std::mem::take(&mut self.days);
            let finished = std::mem::take(&mut self.finished);
            self.days = read.days;
            self.finished = read.finished;
            for (day, read) in counted {
                self.add(day, read.seconds, read.pages);
            }
            for book in finished {
                self.finish(book.day, &book.id);
            }
            self.loaded = true;
        }
        // A refused or failed read leaves the record empty and unloaded, so
        // the first sitting still counts in memory and the next read fills in
        // what the store has.
        self.loaded
    }

    /// Whether the store has said what it already holds.
    ///
    /// Nothing may be written back before it has: the answer is the history a
    /// save made on an empty record would replace.
    #[must_use]
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// Adds a sitting's seconds and pages to `day`.
    ///
    /// Days older than the record keeps are dropped here rather than in a
    /// pass of their own, because this is the only place a new day arrives.
    pub fn add(&mut self, day: u64, seconds: u32, pages: u32) {
        if seconds == 0 && pages == 0 {
            return;
        }
        let entry = self.days.entry(day).or_default();
        entry.seconds = entry.seconds.saturating_add(seconds).min(MAX_DAY_SECONDS);
        entry.pages = entry.pages.saturating_add(pages);
        self.prune(day);
    }

    /// Notes a book read to its end. The same book finished twice is one
    /// book, on the day it was finished the first time.
    pub fn finish(&mut self, day: u64, id: &str) {
        if id.is_empty() || self.finished.iter().any(|book| book.id == id) {
            return;
        }
        self.finished.push(Finished {
            day,
            id: id.to_owned(),
        });
        if self.finished.len() > KEEP_FINISHED {
            self.finished.remove(0);
        }
        self.prune(day);
    }

    fn prune(&mut self, today: u64) {
        let oldest = today.saturating_sub(KEEP_DAYS);
        self.days = self.days.split_off(&oldest);
    }

    /// What was read on `day`.
    #[must_use]
    pub fn day(&self, day: u64) -> Day {
        self.days.get(&day).copied().unwrap_or_default()
    }

    /// Seconds and pages over the days `from..=to`, which may be in either
    /// order.
    #[must_use]
    pub fn between(&self, from: u64, to: u64) -> Day {
        let (from, to) = if from <= to { (from, to) } else { (to, from) };
        self.days
            .range(from..=to)
            .fold(Day::default(), |total, (_, day)| Day {
                seconds: total.seconds.saturating_add(day.seconds),
                pages: total.pages.saturating_add(day.pages),
            })
    }

    /// The seven days up to and including `today`.
    #[must_use]
    pub fn week(&self, today: u64) -> Day {
        self.between(today.saturating_sub(6), today)
    }

    /// The thirty days up to and including `today`.
    #[must_use]
    pub fn month(&self, today: u64) -> Day {
        self.between(today.saturating_sub(29), today)
    }

    /// Every day that has been read on, in order.
    #[must_use]
    pub fn total(&self) -> Day {
        self.days.values().fold(Day::default(), |total, day| Day {
            seconds: total.seconds.saturating_add(day.seconds),
            pages: total.pages.saturating_add(day.pages),
        })
    }

    /// How many days in a row have been read on, ending today.
    ///
    /// A streak that ended yesterday is still a streak today: a reader is not
    /// told at breakfast that a run of forty days ended because they have not
    /// read yet this morning. It breaks when a whole day goes by unread.
    #[must_use]
    pub fn streak(&self, today: u64) -> u32 {
        let mut day = if self.day(today).any() {
            today
        } else {
            today.saturating_sub(1)
        };
        let mut count = 0_u32;
        while self.day(day).any() {
            count = count.saturating_add(1);
            if day == 0 {
                break;
            }
            day -= 1;
        }
        count
    }

    /// The first day on record that anything was read on.
    #[must_use]
    pub fn first_day(&self) -> Option<u64> {
        self.days
            .iter()
            .find(|(_, day)| day.any())
            .map(|(day, _)| *day)
    }

    /// How many days anything was read on.
    #[must_use]
    pub fn days_read(&self) -> usize {
        self.days.values().filter(|day| day.any()).count()
    }

    /// The best day on record, and which day it was.
    #[must_use]
    pub fn best(&self) -> Option<(u64, Day)> {
        self.days
            .iter()
            .filter(|(_, day)| day.seconds > 0)
            .max_by_key(|(_, day)| day.seconds)
            .map(|(day, read)| (*day, *read))
    }

    /// How many books have been finished, and how many of those on `day`.
    #[must_use]
    pub fn finished_count(&self) -> usize {
        self.finished.len()
    }

    #[must_use]
    pub fn finished_on(&self, day: u64) -> usize {
        self.finished.iter().filter(|book| book.day == day).count()
    }

    /// Seconds per page, over everything on record, or `None` until there is
    /// enough to mean anything.
    ///
    /// A minute of reading is not a pace, and a hundred pages read in a
    /// hundred and ten minutes is. Below both of those the estimate is left
    /// out rather than made up.
    #[must_use]
    pub fn pace(&self) -> Option<u32> {
        let total = self.total();
        (total.pages >= 20 && total.seconds >= 300).then(|| total.seconds / total.pages)
    }

    /// The last `count` days, oldest first, with the days nothing was read on
    /// standing as zero so a week is always seven rows.
    #[must_use]
    pub fn recent(&self, today: u64, count: usize) -> Vec<(u64, Day)> {
        let count = u64::try_from(count).unwrap_or(0);
        (0..count)
            .rev()
            .map(|back| {
                let day = today.saturating_sub(back);
                (day, self.day(day))
            })
            .collect()
    }

    /// The record as bytes.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = String::from("v1\n");
        for (day, read) in &self.days {
            out.push_str(&format!("d\t{day}\t{}\t{}\n", read.seconds, read.pages));
        }
        for book in &self.finished {
            out.push_str(&format!("f\t{}\t{}\n", book.day, book.id));
        }
        out.into_bytes()
    }
}

/// Reads back what [`Log::encode`] wrote.
///
/// A line this build does not understand is skipped rather than taken as the
/// end of the record: a later version of Books may keep more here, and an
/// older one should still show the days it does know.
#[must_use]
pub fn decode(bytes: &[u8]) -> Log {
    let mut log = Log::default();
    for line in String::from_utf8_lossy(bytes).lines() {
        let mut fields = line.split('\t');
        match fields.next() {
            Some("d") => {
                let (Some(day), Some(seconds), Some(pages)) =
                    (fields.next(), fields.next(), fields.next())
                else {
                    continue;
                };
                let (Ok(day), Ok(seconds), Ok(pages)) = (
                    day.parse::<u64>(),
                    seconds.parse::<u32>(),
                    pages.parse::<u32>(),
                ) else {
                    continue;
                };
                log.days.insert(
                    day,
                    Day {
                        seconds: seconds.min(MAX_DAY_SECONDS),
                        pages,
                    },
                );
            }
            Some("f") => {
                let (Some(day), Some(id)) = (fields.next(), fields.next()) else {
                    continue;
                };
                let Ok(day) = day.parse::<u64>() else {
                    continue;
                };
                if id.is_empty() || log.finished.iter().any(|book| book.id == id) {
                    continue;
                }
                log.finished.push(Finished {
                    day,
                    id: id.to_owned(),
                });
            }
            _ => {}
        }
    }
    log.finished.sort_by_key(|book| book.day);
    log.finished.truncate(KEEP_FINISHED);
    log
}

#[cfg(test)]
mod tests {
    use super::{decode, Day, Log};
    use kobo_sdk::StoreResult;

    const DAY: u64 = 20_000;

    fn log(days: &[(u64, u32, u32)]) -> Log {
        let mut log = Log::default();
        for (day, seconds, pages) in days {
            log.add(*day, *seconds, *pages);
        }
        log
    }

    #[test]
    fn a_day_adds_up_and_the_record_survives_the_store() {
        let mut log = log(&[(DAY, 600, 9), (DAY, 300, 4), (DAY - 1, 60, 1)]);
        log.finish(DAY, "1/books/river.epub");
        assert_eq!(
            log.day(DAY),
            Day {
                seconds: 900,
                pages: 13
            }
        );
        let read = decode(&log.encode());
        assert_eq!(
            read.day(DAY),
            Day {
                seconds: 900,
                pages: 13
            }
        );
        assert_eq!(
            read.day(DAY - 1),
            Day {
                seconds: 60,
                pages: 1
            }
        );
        assert_eq!(read.finished_count(), 1);
        assert_eq!(read.finished_on(DAY), 1);
    }

    #[test]
    fn a_book_finished_twice_is_one_book() {
        let mut log = Log::default();
        log.finish(DAY, "1/books/river.epub");
        log.finish(DAY + 3, "1/books/river.epub");
        assert_eq!(log.finished_count(), 1);
        assert_eq!(log.finished_on(DAY + 3), 0);
    }

    #[test]
    fn a_streak_runs_through_today_and_survives_an_unread_morning() {
        let log = log(&[(DAY, 600, 5), (DAY - 1, 600, 5), (DAY - 2, 60, 1)]);
        assert_eq!(log.streak(DAY), 3);
        // Today is not read yet, so the run stands on yesterday rather than
        // being reported as broken.
        assert_eq!(log.streak(DAY + 1), 3);
        // A whole day unread does break it.
        assert_eq!(log.streak(DAY + 2), 0);
    }

    #[test]
    fn the_week_is_seven_days_and_missing_days_are_zero() {
        let log = log(&[(DAY, 600, 5), (DAY - 6, 60, 1), (DAY - 7, 900, 9)]);
        assert_eq!(
            log.week(DAY),
            Day {
                seconds: 660,
                pages: 6
            }
        );
        let recent = log.recent(DAY, 7);
        assert_eq!(recent.len(), 7);
        assert_eq!(recent.first().map(|(day, _)| *day), Some(DAY - 6));
        assert_eq!(recent.last().map(|(day, _)| *day), Some(DAY));
        assert_eq!(recent[3].1, Day::default());
    }

    #[test]
    fn the_first_day_is_the_oldest_one_with_reading_on_it() {
        let mut log = log(&[(DAY, 600, 5)]);
        log.add(DAY - 9, 60, 1);
        log.add(DAY - 12, 0, 2);
        assert_eq!(log.first_day(), Some(DAY - 12));
        assert_eq!(Log::default().first_day(), None);
    }

    #[test]
    fn days_read_counts_only_days_something_was_read_on() {
        let mut log = log(&[(DAY, 600, 5), (DAY - 1, 0, 0)]);
        log.add(DAY - 2, 0, 3);
        assert_eq!(log.days_read(), 2);
    }

    #[test]
    fn the_best_day_is_the_longest_one() {
        let log = log(&[(DAY, 600, 5), (DAY - 1, 1800, 30)]);
        assert_eq!(
            log.best(),
            Some((
                DAY - 1,
                Day {
                    seconds: 1800,
                    pages: 30
                }
            ))
        );
        assert_eq!(Log::default().best(), None);
    }

    #[test]
    fn a_pace_needs_more_than_a_minute_and_a_page() {
        assert_eq!(log(&[(DAY, 600, 5)]).pace(), None);
        assert_eq!(log(&[(DAY, 900, 30)]).pace(), Some(30));
    }

    #[test]
    fn old_days_fall_off_the_end_and_the_newest_day_stays() {
        let mut log = Log::default();
        log.add(DAY - 500, 600, 5);
        log.add(DAY, 600, 5);
        assert_eq!(log.day(DAY - 500), Day::default());
        assert_eq!(log.day(DAY).seconds, 600);
    }

    #[test]
    fn a_line_this_build_does_not_know_is_skipped() {
        let read = decode(b"v1\nd\t20000\t600\t5\nx\tlater\tthing\nf\t20000\tbook\nd\tbad\n");
        assert_eq!(
            read.day(20_000),
            Day {
                seconds: 600,
                pages: 5
            }
        );
        assert_eq!(read.finished_count(), 1);
    }

    #[test]
    fn a_save_waits_for_a_load_and_the_days_counted_meanwhile_are_kept() {
        let mut record = Log::default();
        assert!(!record.is_loaded(), "a fresh record is not loaded");
        // A refused read leaves the record unloaded, so nothing may be saved.
        assert!(!record.load(StoreResult::Denied(kobo_sdk::StoreError::Unwritable)));
        assert!(!record.is_loaded());
        // The sitting counted in the meantime stands in memory.
        record.add(DAY, 600, 5);
        assert_eq!(record.day(DAY).seconds, 600);
        // The store answers on the second ask, and the day read before it
        // answered is added to what it held rather than replacing it.
        let kept = log(&[(DAY - 1, 900, 9)]).encode();
        assert!(record.load(StoreResult::Loaded {
            key: super::RECORD.to_owned(),
            value: Some(kept),
        }));
        assert!(record.is_loaded());
        assert_eq!(
            record.day(DAY).seconds,
            600,
            "the day counted in memory went"
        );
        assert_eq!(record.day(DAY - 1).seconds, 900, "the store's day went");
        assert_eq!(record.days_read(), 2);
    }

    #[test]
    fn a_book_finished_before_the_load_answers_is_kept_too() {
        let mut record = Log::default();
        record.finish(DAY, "1/books/river.epub");
        let kept = log(&[(DAY - 1, 900, 9)]).encode();
        assert!(record.load(StoreResult::Loaded {
            key: super::RECORD.to_owned(),
            value: Some(kept),
        }));
        assert_eq!(record.finished_count(), 1);
        assert_eq!(record.finished_on(DAY), 1);
        assert_eq!(record.day(DAY - 1).seconds, 900);
    }

    #[test]
    fn a_refused_read_leaves_the_record_usable() {
        let mut log = Log::default();
        assert!(!log.load(StoreResult::Denied(kobo_sdk::StoreError::Unwritable)));
        log.add(DAY, 600, 5);
        assert_eq!(log.day(DAY).seconds, 600);
    }
}
