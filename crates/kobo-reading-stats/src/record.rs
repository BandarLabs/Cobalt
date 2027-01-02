//! The numbers of the picture as Books keeps them for a computer to fetch.
//!
//! Its own record, apart from the reading places and the days, because each
//! of those is read by Books alone and an older Books refuses a line it does
//! not know. This one is written by Books and never read by it, so what a
//! computer needs can change without touching either.
//!
//! Lines of a word and its numbers. A line with a word this version does not
//! know is passed over, so a later one can add to the record. One that
//! changes what a line means raises [`VERSION`], and is refused by name.

use crate::{calendar, Stats, Year};
use std::fmt::Write as _;

/// The key Books keeps the record under.
pub const KEY: &str = "stats-card";

/// The most bytes a record is read to. One is about six hundred.
pub const MOST_BYTES: usize = 16 * 1024;

const NAME: &str = "cobalt-reading-stats";
const VERSION: u32 = 1;

/// Why a record cannot be drawn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unread {
    /// It is not a record of this kind, or not all of one.
    Damaged,
    /// A later version of Cobalt wrote it.
    Newer,
}

impl Stats {
    /// The record. It has totals and days in it, and no title, site or name
    /// of a file: [`Stats::sites`] stays on the reader.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = format!("{NAME} {VERSION}\n");
        let _ = writeln!(
            out,
            "books {} {} {}",
            self.books, self.opened, self.finished
        );
        let _ = writeln!(
            out,
            "marks {} {} {}",
            self.bookmarks, self.highlights, self.notes
        );
        let _ = writeln!(out, "pages {}", self.pages);
        let _ = writeln!(
            out,
            "articles {} {} {}",
            self.articles_read, self.unread, self.words
        );
        if let Some(year) = &self.year {
            let _ = write!(out, "year {} ", year.year);
            out.extend(
                year.levels
                    .iter()
                    .map(|level| char::from(b'0' + level.min(&4))),
            );
            out.push('\n');
        }
        if let Some((day, count)) = self.streak {
            let _ = writeln!(out, "streak {day} {count}");
        }
        let _ = writeln!(out, "clock {}", self.offset_minutes);
        out.into_bytes()
    }

    /// The numbers in a record. [`Stats::at`] says what day it is.
    ///
    /// # Errors
    ///
    /// Refuses a record a later version wrote, and anything that is not a
    /// whole record of this one.
    pub fn decode(bytes: &[u8]) -> Result<Self, Unread> {
        let text = std::str::from_utf8(bytes).map_err(|_| Unread::Damaged)?;
        // A file cut short ends in the middle of a line, and half of a number
        // is a number too.
        let text = text.strip_suffix('\n').ok_or(Unread::Damaged)?;
        let mut lines = text.split('\n');
        let version = lines
            .next()
            .and_then(|line| line.strip_prefix(NAME)?.strip_prefix(' '))
            .and_then(|version| version.parse::<u32>().ok())
            .ok_or(Unread::Damaged)?;
        if version > VERSION {
            return Err(Unread::Newer);
        }
        let mut stats = Self::default();
        let mut seen = 0;
        for line in lines {
            let (word, rest) = line.split_once(' ').ok_or(Unread::Damaged)?;
            match word {
                "books" => [stats.books, stats.opened, stats.finished] = numbers(rest)?,
                "marks" => [stats.bookmarks, stats.highlights, stats.notes] = numbers(rest)?,
                "pages" => [stats.pages] = numbers(rest)?,
                "articles" => {
                    let [read, unread, words] = numbers::<u64, 3>(rest)?;
                    stats.articles_read = usize::try_from(read).map_err(|_| Unread::Damaged)?;
                    stats.unread = usize::try_from(unread).map_err(|_| Unread::Damaged)?;
                    stats.words = words;
                }
                "year" => stats.year = Some(year(rest)?),
                "streak" => {
                    let [day, count] = numbers::<i64, 2>(rest)?;
                    stats.streak = Some((day, u32::try_from(count).map_err(|_| Unread::Damaged)?));
                }
                "clock" => {
                    let [minutes] = numbers::<i16, 1>(rest)?;
                    if !(-840..=840).contains(&minutes) {
                        return Err(Unread::Damaged);
                    }
                    stats.offset_minutes = minutes;
                }
                _ => continue,
            }
            // A reader with no clock writes no year, and one nothing was read
            // on no streak. The rest is in every record.
            seen += usize::from(!matches!(word, "year" | "streak"));
        }
        if seen == 5 {
            Ok(stats)
        } else {
            Err(Unread::Damaged)
        }
    }
}

fn numbers<T: std::str::FromStr + Copy + Default, const N: usize>(
    text: &str,
) -> Result<[T; N], Unread> {
    let mut found = [T::default(); N];
    let mut fields = text.split(' ');
    for place in &mut found {
        *place = fields
            .next()
            .and_then(|field| field.parse().ok())
            .ok_or(Unread::Damaged)?;
    }
    if fields.next().is_some() {
        return Err(Unread::Damaged);
    }
    Ok(found)
}

fn year(text: &str) -> Result<Year, Unread> {
    let (year, days) = text.split_once(' ').ok_or(Unread::Damaged)?;
    let year = year
        .parse::<u16>()
        .ok()
        .filter(|year| (1970..=9998).contains(year))
        .ok_or(Unread::Damaged)?;
    let levels: Vec<u8> = days.bytes().map(|day| day.wrapping_sub(b'0')).collect();
    let length: usize = calendar::months(year).into_iter().map(usize::from).sum();
    if levels.len() != length || levels.iter().any(|level| *level > 4) {
        return Err(Unread::Damaged);
    }
    Ok(Year { year, levels })
}
