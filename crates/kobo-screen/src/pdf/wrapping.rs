//! Lays words cut from a painted page out again across another width.
//!
//! A paragraph with fractions in it cannot be said in a line of letters. It
//! can be cut into words where the paper is white and wrapped again, in the
//! type it was set in.

#![allow(clippy::range_plus_one)]

use super::layout::SetLine;
use crate::lighten::Greys;
use std::ops::Range;

/// A word's place on the painted page, in dots, and the bottom of the line it
/// was set on.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub across: Range<usize>,
    pub down: Range<usize>,
    pub line: usize,
    /// The first half of a word whose second half is next.
    pub joins: bool,
}

/// Each word with where its left and its line's bottom go.
#[derive(Clone, Debug, Default)]
pub struct Laid {
    pub words: Vec<(Word, usize, usize)>,
    pub height: usize,
}

#[must_use]
pub fn lay(words: &[Word], width: usize, space: usize, pitch: usize) -> Laid {
    let mut rows: Vec<Vec<(&Word, usize)>> = vec![Vec::new()];
    let mut x = 0;
    let mut is_joined = false;
    for (index, word) in words.iter().enumerate() {
        // Both halves of a word go on the same line.
        let next = words.get(index + 1).filter(|_| word.joins);
        let rest = next.map_or(0, |next| next.across.len());
        let wide = word.across.len();
        if x > 0 && !is_joined && x + space + wide + rest > width {
            rows.push(Vec::new());
            x = 0;
        }
        if x > 0 && !is_joined {
            x += space;
        }
        if let Some(row) = rows.last_mut() {
            row.push((word, x));
        }
        x += wide;
        is_joined = word.joins;
    }
    let mut laid = Laid::default();
    let (mut line, mut below) = (0, 0);
    for row in rows.into_iter().filter(|row| !row.is_empty()) {
        let over = |word: &Word| word.line.saturating_sub(word.down.start);
        let under = |word: &Word| word.down.end.saturating_sub(word.line);
        let above = row.iter().map(|(word, _)| over(word)).max().unwrap_or(0);
        // Lines keep their step unless something in one needs more room.
        line = if laid.words.is_empty() {
            above
        } else {
            (line + pitch).max(line + below + above + 4)
        };
        below = row.iter().map(|(word, _)| under(word)).max().unwrap_or(0);
        laid.words
            .extend(row.into_iter().map(|(word, x)| (word.clone(), x, line)));
    }
    if !laid.words.is_empty() {
        laid.height = line + below + 2;
    }
    laid
}

/// The lines from the top down, pieces beside each other made one.
#[must_use]
pub fn rows(lines: &[SetLine]) -> Vec<SetLine> {
    let mut lines = lines.to_vec();
    lines.sort_by(|one, other| one.base.total_cmp(&other.base));
    let mut rows: Vec<SetLine> = Vec::new();
    for line in lines {
        match rows.last_mut() {
            Some(last) if line.base - last.base < last.frame.height * 0.55 => {
                // The longer of the two is the line and the other hangs off it.
                if line.frame.width > last.frame.width {
                    last.base = line.base;
                }
                last.frame = last.frame.with(&line.frame);
                last.is_broken |= line.is_broken;
            }
            _ => rows.push(line),
        }
    }
    rows
}

/// Where there is anything on a painted page.
pub struct Ink<'a>(pub &'a Greys);

impl Ink<'_> {
    fn grey(&self, x: usize, y: usize) -> u8 {
        self.0.bytes[y * self.0.width + x]
    }

    fn is_dark(&self, x: usize, y: usize) -> bool {
        self.grey(x, y) < 190
    }

    fn has_dark(&self, x: usize, band: &Range<usize>) -> bool {
        band.clone().any(|y| self.is_dark(x, y))
    }

    /// The row with the least on it between two, the nearest to the middle
    /// when several have as little.
    #[must_use]
    pub fn emptiest(&self, from: usize, to: usize) -> usize {
        let near = (from + to) / 2;
        let end = to.min(self.0.height).max(from + 1);
        (from..end)
            .filter(|row| *row < self.0.height)
            .min_by_key(|row| {
                let dark = (0..self.0.width).filter(|x| self.is_dark(*x, *row)).count();
                (dark, row.abs_diff(near))
            })
            .unwrap_or(near.min(self.0.height))
    }

    /// Spans across a band with no gap in them as wide as `apart`.
    #[must_use]
    pub fn words(&self, band: &Range<usize>, apart: usize) -> Vec<Range<usize>> {
        let mut spans: Vec<Range<usize>> = Vec::new();
        for x in (0..self.0.width).filter(|x| self.has_dark(*x, band)) {
            match spans.last_mut() {
                Some(last) if x - last.end < apart => last.end = x + 1,
                _ => spans.push(x..x + 1),
            }
        }
        // A dot of room, for the soft edge of a letter.
        spans
            .into_iter()
            .map(|span| span.start.saturating_sub(1)..(span.end + 1).min(self.0.width))
            .collect()
    }

    /// The rows of a band a span has anything on.
    #[must_use]
    pub fn tall(&self, span: &Range<usize>, band: &Range<usize>) -> Range<usize> {
        let mut rows = band
            .clone()
            .filter(|y| span.clone().any(|x| self.grey(x, *y) < 250));
        let first = rows.next();
        first.map_or(band.clone(), |first| {
            first..rows.last().unwrap_or(first) + 1
        })
    }

    /// A word without the short stroke it ends in.
    #[must_use]
    pub fn without_hyphen(
        &self,
        span: &Range<usize>,
        band: &Range<usize>,
        thin: usize,
    ) -> Range<usize> {
        let empty = |mut x: usize| {
            while x > span.start && !self.has_dark(x, band) {
                x -= 1;
            }
            x
        };
        let mut x = empty(span.end.saturating_sub(1));
        let end = x;
        // The stroke is thin and level. The letter before may touch it.
        let (mut top, mut bottom) = (usize::MAX, 0);
        while x > span.start {
            let mut on = band.clone().filter(|y| self.is_dark(x, *y));
            let Some(first) = on.next() else { break };
            let last = on.last().unwrap_or(first);
            if bottom.max(last) - top.min(first) > thin {
                break;
            }
            top = top.min(first);
            bottom = bottom.max(last);
            x -= 1;
        }
        if end - x <= thin {
            return span.clone();
        }
        span.start..(empty(x) + 2).min(span.end)
    }

    #[must_use]
    pub fn lay(&self, laid: &Laid, across: usize) -> Greys {
        let ends = laid.words.iter().map(|(word, x, _)| x + word.across.len());
        let width = ends.max().unwrap_or(0).max(across);
        let mut out = Greys {
            bytes: vec![255; width * laid.height],
            width,
            height: laid.height,
        };
        for (word, x, line) in &laid.words {
            for y in word.down.clone() {
                let Some(to) = (line + y).checked_sub(word.line) else {
                    continue;
                };
                if to >= laid.height {
                    continue;
                }
                for (step, from) in word.across.clone().enumerate() {
                    let at = to * width + x + step;
                    out.bytes[at] = out.bytes[at].min(self.grey(from, y));
                }
            }
        }
        out
    }
}
