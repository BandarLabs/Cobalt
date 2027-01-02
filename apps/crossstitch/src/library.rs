//! The list of charts, and the small picture of each that the list shows.

use crate::chart::Chart;
use crate::draw::{self, Look};
use crate::progress::Progress;
use std::fmt::Write as _;

/// Two store records a chart, out of the 256 an application may hold.
pub const MOST_CHARTS: usize = 80;
const HEADER: &str = "crossstitch 1";
/// The chart that comes with the app.
pub const SAMPLE: &str = "dillmont-288";
pub const SAMPLE_FILE: &[u8] = include_bytes!("../data/dillmont-288.oxs");

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Entry {
    /// Sixteen digits of the sent file's digest, so the same chart sent
    /// twice is one chart and its progress is kept.
    pub id: String,
    pub title: String,
    pub width: u16,
    pub height: u16,
    pub threads: usize,
    pub stitches: usize,
    pub done: usize,
}

impl Entry {
    pub fn new(id: &str, chart: &Chart, done: usize) -> Self {
        Self {
            id: id.to_owned(),
            title: chart.title.clone(),
            width: chart.width,
            height: chart.height,
            threads: chart.threads.len(),
            stitches: chart.stitches(),
            done,
        }
    }

    pub fn file(&self) -> String {
        format!("chart-{}", self.id)
    }

    pub fn progress_key(&self) -> String {
        format!("done-{}", self.id)
    }

    pub fn look_key(&self) -> String {
        format!("look-{}", self.id)
    }
}

/// How much is sewn, in words, never rounded up to finished.
pub fn share(done: usize, stitches: usize) -> String {
    if stitches > 0 && done >= stitches {
        return "Finished".to_owned();
    }
    if done == 0 {
        return "Not started".to_owned();
    }
    let percent = (done * 100 / stitches.max(1)).min(99);
    if percent == 0 {
        "Under 1% sewn".to_owned()
    } else {
        format!("{percent}% sewn")
    }
}

/// A number with commas, the way the counts on a chart are printed.
pub fn count(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// `1 stitch`, `2,880 stitches`.
pub fn stitches(number: usize) -> String {
    if number == 1 {
        "1 stitch".to_owned()
    } else {
        format!("{} stitches", count(number))
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Library {
    pub charts: Vec<Entry>,
    /// Charts taken off the list whose files are still to be deleted. Kept
    /// so that a removal can be undone, and written down so that the files
    /// go even if the reader is switched off before then.
    pub gone: Vec<Entry>,
}

impl Library {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = format!("{HEADER}\n");
        for (word, entries) in [("chart", &self.charts), ("gone", &self.gone)] {
            for entry in entries {
                let title: String = entry
                    .title
                    .chars()
                    .map(|character| {
                        if character.is_control() {
                            ' '
                        } else {
                            character
                        }
                    })
                    .collect();
                let _ = writeln!(
                    out,
                    "{word}\t{}\t{}\t{}\t{}\t{}\t{}\t{title}",
                    entry.id, entry.width, entry.height, entry.threads, entry.stitches, entry.done
                );
            }
        }
        out.into_bytes()
    }

    /// Reads the list back. A line this version does not know, or cannot
    /// read, is passed over, so one bad line never hides the rest.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut lines = text.lines();
        if !lines.next()?.starts_with("crossstitch ") {
            return None;
        }
        let mut library = Self::default();
        for line in lines {
            let Some((word, entry)) = line.split_once('\t') else {
                continue;
            };
            let Some(entry) = read_entry(entry) else {
                continue;
            };
            match word {
                "chart" if library.charts.len() < MOST_CHARTS => library.charts.push(entry),
                "gone" => library.gone.push(entry),
                _ => {}
            }
        }
        Some(library)
    }
}

fn read_entry(line: &str) -> Option<Entry> {
    let mut parts = line.splitn(7, '\t');
    let id = parts.next()?;
    let valid = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    if id.is_empty() || id.len() > 32 || !id.bytes().all(valid) {
        return None;
    }
    Some(Entry {
        id: id.to_owned(),
        width: parts.next()?.parse().ok()?,
        height: parts.next()?.parse().ok()?,
        threads: parts.next()?.parse().ok()?,
        stitches: parts.next()?.parse().ok()?,
        done: parts.next()?.parse().ok()?,
        title: parts.next()?.to_owned(),
    })
}

/// The finished chart small enough to stand at the start of a row.
pub fn thumbnail(chart: &Chart, side: u16) -> Vec<u8> {
    let progress = Progress::default();
    let look = Look {
        chart,
        progress: &progress,
        chosen: None,
    };
    let small = usize::from(side);
    let mut out = vec![255; small * small];
    let full = draw::shades(&look);
    // The middle square of the chart, so that a long border fills its
    // place instead of becoming a line across it.
    let (width, height) = (usize::from(chart.width), usize::from(chart.height));
    let cut = width.min(height);
    let (left, top) = ((width - cut) / 2, (height - cut) / 2);
    for row in 0..small {
        for column in 0..small {
            // Averaged over the stitches that fall in the pixel, or the one
            // it falls in when the chart is smaller than the picture.
            let from = |at: usize| at * cut / small;
            let to = |at: usize| ((at + 1) * cut).div_ceil(small).max(from(at) + 1);
            let (mut sum, mut seen) = (0_usize, 0_usize);
            for y in from(row)..to(row).min(cut) {
                for x in from(column)..to(column).min(cut) {
                    sum += usize::from(full[(top + y) * width + left + x]);
                    seen += 1;
                }
            }
            if let Some(grey) = sum.checked_div(seen) {
                out[row * small + column] = u8::try_from(grey).unwrap_or(255);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::tests::sample;

    #[test]
    fn the_list_reads_back_as_it_was_written() {
        let entry = Entry::new("0123456789abcdef", &sample(), 2);
        let library = Library {
            charts: vec![entry.clone(), Entry::new(SAMPLE, &sample(), 0)],
            gone: vec![entry],
        };
        assert_eq!(Library::decode(&library.encode()), Some(library));
    }

    #[test]
    fn a_list_with_lines_from_another_version_keeps_the_ones_it_knows() {
        let text = "crossstitch 3\nchart\tabc\t10\t12\t2\t90\t4\tRobin\ncolour\tabc\tred\n\
                    chart\tABC\t10\t12\t2\t90\t4\tBad id\nchart\tabd\tten\n\n";
        let library = Library::decode(text.as_bytes()).expect("a list");
        assert_eq!(library.charts.len(), 1);
        assert_eq!(library.charts[0].title, "Robin");
        assert_eq!(Library::decode(b"something else"), None);
        assert_eq!(Library::decode(&[0xff, 0xfe]), None);
    }

    #[test]
    fn a_chart_is_finished_only_when_every_stitch_is() {
        assert_eq!(share(0, 2880), "Not started");
        assert_eq!(share(1, 2880), "Under 1% sewn");
        assert_eq!(share(1500, 2880), "52% sewn");
        assert_eq!(share(2879, 2880), "99% sewn");
        assert_eq!(share(2880, 2880), "Finished");
        assert_eq!(count(1_234_567), "1,234,567");
        assert_eq!(stitches(1), "1 stitch");
        assert_eq!(stitches(1204), "1,204 stitches");
    }

    #[test]
    fn a_thumbnail_is_square_whatever_the_shape_of_the_chart() {
        for side in [40, 118] {
            assert_eq!(
                thumbnail(&sample(), side).len(),
                usize::from(side) * usize::from(side)
            );
        }
    }
}
