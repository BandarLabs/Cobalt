//! What has been read, as numbers, and the picture made of them.
//!
//! Books counts, on the reader. The picture of the counts is drawn in two
//! places: by Books, when its owner chooses Export PNG, and by the `kobo`
//! command and the windows over it, which fetch the counts and draw the same
//! picture with no tap on the reader. Two drawings would drift apart, and the
//! picture is something people keep and compare, so both draw it from here.
//!
//! What crosses from one to the other is [`Stats::encode`]: totals, and how
//! much was read on each day of the year. It names nothing that was read.

pub mod calendar;
mod card;
mod record;

pub use card::{HEIGHT, TITLE, WIDTH};
pub use record::{Unread, KEY, MOST_BYTES};

/// The numbers on the Reading stats page.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Stats {
    /// Books that open on the reader, and of those how many were opened and
    /// how many were read to the last page.
    pub books: usize,
    pub opened: usize,
    pub finished: usize,
    pub bookmarks: usize,
    pub highlights: usize,
    pub notes: usize,
    /// Pages of books read, on every day there has been.
    pub pages: u64,
    pub articles_read: usize,
    pub unread: usize,
    /// Words in the articles that were read.
    pub words: u64,
    /// Where the most articles that were read came from, and how many. For
    /// the page on the reader only: the picture and the record leave it out.
    pub sites: Vec<(String, usize)>,
    /// This year, or `None` on a reader that cannot say what day it is.
    pub year: Option<Year>,
    /// The last day that was read on, and how many days in a row it ended.
    pub streak: Option<(i64, u32)>,
    /// Today, in days since 1970 by the reader's own calendar.
    pub today: i64,
    /// The reader's clock, in minutes east of Greenwich, so that whoever
    /// draws the picture later turns the day over when the reader does.
    pub offset_minutes: i16,
}

/// A year, and how dark each of its days is drawn, from 0 for one that
/// nothing was read on to 4.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Year {
    pub year: u16,
    pub levels: Vec<u8>,
}

impl Year {
    /// How many of its days were read on.
    #[must_use]
    pub fn days_read(&self) -> usize {
        self.levels.iter().filter(|level| **level > 0).count()
    }
}

impl Stats {
    /// How many days in a row were read on, up to today or yesterday. A
    /// streak that ended before that is over, and is not mentioned.
    #[must_use]
    pub fn in_a_row(&self) -> u32 {
        self.streak
            .filter(|(day, _)| *day + 1 >= self.today)
            .map_or(0, |(_, count)| count)
    }

    /// The same numbers, drawn at `unix` seconds since 1970 rather than on
    /// the day they were counted.
    #[must_use]
    pub fn at(mut self, unix: i64) -> Self {
        self.today = (unix + i64::from(self.offset_minutes) * 60).div_euclid(86_400);
        self
    }
}

/// A count with a comma between its thousands.
#[must_use]
pub fn grouped(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (place, digit) in digits.chars().enumerate() {
        if place > 0 && (digits.len() - place) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests;
