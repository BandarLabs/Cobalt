//! What was read on each day, for the Reading stats page.
//!
//! How much and never what: a day is a number of pages and a number of
//! articles, with no title, site or name of anything. Kept apart from the
//! reading places, whose record an older Books would refuse with a line in
//! it that it does not know.

use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Store key for the record.
pub const KEY: &str = "days-v1";
/// Two years of days: this year's page, and the last to look back on.
const MOST_DAYS: usize = 732;
/// Pages turned before the record is kept again in the middle of a book. A
/// reader that runs flat loses fewer than these.
const KEEP_EVERY: u32 = 10;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Day {
    pub pages: u32,
    pub articles: u32,
}

#[derive(Debug, Default)]
pub struct Log {
    /// Whether the store has answered. Until it has, what is here is only
    /// what was read since Books opened, and is not written over the rest.
    loaded: bool,
    days: BTreeMap<i64, Day>,
    /// Pages of books read, on every day there has been.
    pub pages: u64,
    /// Articles read that are no longer on the card, and their words.
    pub gone: u32,
    pub gone_words: u64,
    unsaved: u32,
}

impl Log {
    /// Counts what was turned today. A book opened and not turned is still a
    /// day it was read on.
    pub fn read(&mut self, today: i64, pages: u32, book: bool) {
        self.unsaved = self.unsaved.saturating_add(pages);
        let day = self.days.entry(today).or_default();
        day.pages = day.pages.saturating_add(pages);
        if book {
            self.pages = self.pages.saturating_add(u64::from(pages));
        }
        while self.days.len() > MOST_DAYS {
            self.days.pop_first();
        }
    }

    pub fn finished_article(&mut self, today: i64) {
        let day = self.days.entry(today).or_default();
        day.articles = day.articles.saturating_add(1);
        self.unsaved = self.unsaved.saturating_add(1);
    }

    /// An article that was read has left the card. What it added stands.
    pub fn article_gone(&mut self, words: u32) {
        self.gone = self.gone.saturating_add(1);
        self.gone_words = self.gone_words.saturating_add(u64::from(words));
        self.unsaved = self.unsaved.saturating_add(1);
    }

    /// The record as the store had it, joined to what was read before it
    /// answered. With none kept yet, it begins from the pages each recent
    /// book is open at.
    ///
    /// The days of the streak are days that were read on either way: before
    /// there was a record nobody counted how much, and since then the power
    /// may have gone before the first few pages of a day were kept.
    pub fn loaded(&mut self, kept: Option<&[u8]>, pages: u64, streak: Option<(i64, u32)>) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        match kept {
            Some(kept) => self.join(kept),
            None => self.pages = self.pages.saturating_add(pages),
        }
        if let Some((last, count)) = streak {
            for back in 0..i64::from(count).min(366) {
                self.days.entry(last - back).or_default();
            }
        }
    }

    fn join(&mut self, kept: &[u8]) {
        let text = String::from_utf8_lossy(kept);
        let mut lines = text.lines();
        let mut totals = lines
            .next()
            .unwrap_or_default()
            .split('\t')
            .map(|n| n.parse::<u64>().unwrap_or(0));
        let mut total = || totals.next().unwrap_or(0);
        self.pages = self.pages.saturating_add(total());
        self.gone = self
            .gone
            .saturating_add(u32::try_from(total()).unwrap_or(u32::MAX));
        self.gone_words = self.gone_words.saturating_add(total());
        for line in lines {
            let mut fields = line.split('\t');
            let (Some(Ok(day)), Some(Ok(pages)), Some(Ok(articles))) = (
                fields.next().map(str::parse::<i64>),
                fields.next().map(str::parse::<u32>),
                fields.next().map(str::parse::<u32>),
            ) else {
                continue;
            };
            let known = self.days.entry(day).or_default();
            known.pages = known.pages.saturating_add(pages);
            known.articles = known.articles.saturating_add(articles);
        }
    }

    /// The record to keep, when there is something new in it. `leaving` asks
    /// for the least of it; otherwise a few pages wait for the next.
    pub fn record_due(&mut self, leaving: bool) -> Option<Vec<u8>> {
        if !self.loaded || self.unsaved == 0 || (!leaving && self.unsaved < KEEP_EVERY) {
            return None;
        }
        self.unsaved = 0;
        let mut record = format!("{}\t{}\t{}\n", self.pages, self.gone, self.gone_words);
        for (day, read) in &self.days {
            let _ = writeln!(record, "{day}\t{}\t{}", read.pages, read.articles);
        }
        Some(record.into_bytes())
    }

    /// Whether what is here is all there is, and not only what was read since
    /// Books opened.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// How dark a day is drawn, of four, and 0 for one nothing was read on.
    ///
    /// Fixed steps, not shares of the busiest day: one long Sunday would
    /// otherwise turn every other day of the year pale.
    pub fn level(&self, day: i64) -> u8 {
        let Some(read) = self.days.get(&day) else {
            return 0;
        };
        match read.pages.saturating_add(read.articles.saturating_mul(4)) {
            0..=9 => 1,
            10..=24 => 2,
            25..=49 => 3,
            _ => 4,
        }
    }
}

/// How many words are in an article: runs of letters between spaces, and
/// each character of a script that puts no spaces between them.
pub fn words(document: &kobo_doc::Document) -> u32 {
    let mut count = 0_usize;
    for text in document.blocks.iter().filter_map(kobo_doc::Block::text) {
        for word in text.split_whitespace() {
            let unspaced = word
                .chars()
                .filter(|c| {
                    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
                })
                .count();
            count += if unspaced > 0 {
                unspaced
            } else {
                usize::from(word.chars().any(char::is_alphanumeric))
            };
        }
    }
    u32::try_from(count).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_read_comes_back_from_the_store_as_it_was() {
        let mut log = Log::default();
        log.loaded(None, 283, Some((100, 3)));
        assert_eq!((log.pages, log.days.len()), (283, 3));
        log.read(101, 12, true);
        log.read(101, 5, false);
        log.finished_article(101);
        log.article_gone(900);
        let kept = log.record_due(true).expect("something new");
        assert_eq!(log.record_due(true), None, "nothing since");
        let mut again = Log::default();
        again.loaded(Some(&kept), 9999, None);
        assert_eq!(again.days, log.days);
        assert_eq!((again.pages, again.gone, again.gone_words), (295, 1, 900));
    }

    #[test]
    fn nothing_is_written_over_a_record_that_has_not_been_read() {
        let mut log = Log::default();
        log.read(7, 30, true);
        assert_eq!(log.record_due(true), None);
        log.loaded(Some(b"100\t0\t0\n7\t10\t0\n"), 0, None);
        assert_eq!(log.pages, 130);
        assert_eq!(log.level(7), 3, "both halves of the day are counted");
    }

    #[test]
    fn a_page_turn_waits_for_the_next_few_before_it_is_kept() {
        let mut log = Log::default();
        log.loaded(Some(b"0\t0\t0\n7\t1\t0\n"), 0, None);
        log.read(7, 1, true);
        assert_eq!(log.record_due(false), None);
        log.read(7, 9, true);
        assert!(log.record_due(false).is_some());
        log.read(8, 1, true);
        assert!(log.record_due(true).is_some(), "leaving keeps the rest");
    }

    #[test]
    fn a_day_the_power_went_on_is_still_known_from_the_streak() {
        let mut log = Log::default();
        log.loaded(Some(b"40\t0\t0\n7\t40\t0\n"), 0, Some((8, 2)));
        assert_eq!((log.level(7), log.level(8)), (3, 1));
        assert_eq!(log.pages, 40);
    }

    #[test]
    fn a_day_a_book_was_only_opened_on_is_still_a_day_of_reading() {
        let mut log = Log::default();
        log.read(7, 0, true);
        assert_eq!((log.level(7), log.level(8)), (1, 0));
        log.read(7, 60, true);
        assert_eq!(log.level(7), 4);
    }
}
