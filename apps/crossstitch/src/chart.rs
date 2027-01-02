//! A chart in memory, and the one compact file it is kept in.
//!
//! The file that was sent spells every stitch out in words, forty bytes each.
//! Kept that way, a large chart would take seconds to open each evening, so
//! it is read once and stored as one byte a stitch.

/// The largest chart kept. A stitch past this is not refused for its memory
/// but for its arithmetic: at 500 across, the whole chart is still at least
/// two pixels a stitch on every panel this runs on, except the smallest.
pub const WIDEST: u16 = 500;
/// One sign each, and no more signs than can be told apart.
pub const MOST_THREADS: usize = 100;
const MARK: &[u8; 8] = b"stitch1\n";

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Thread {
    /// The maker and number as the chart gives them, such as `DMC 311`.
    pub number: String,
    pub name: String,
    pub shade: [u8; 3],
    /// How many strands to sew with, when the chart says.
    pub strands: u8,
}

impl Thread {
    /// What to look for on the thread, said once.
    pub fn label(&self) -> String {
        let (number, name) = (self.number.trim(), self.name.trim());
        if number.is_empty() && name.is_empty() {
            "Unnamed thread".to_owned()
        } else if number.is_empty() || name.eq_ignore_ascii_case(number) {
            name.to_owned()
        } else if name.is_empty() {
            number.to_owned()
        } else {
            format!("{number} {name}")
        }
    }

    /// How dark the thread is, 0 to 255, weighted as the eye weighs it.
    pub fn grey(&self) -> u8 {
        let [red, green, blue] = self.shade.map(u32::from);
        u8::try_from((red * 299 + green * 587 + blue * 114) / 1000).unwrap_or(255)
    }
}

/// A square shared by two threads, or sewn only in part. The square itself
/// is counted under its first thread.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Part {
    pub at: u32,
    /// Whether the dividing line runs from the top left to the bottom right.
    pub falling: bool,
    /// Thread numbers counted from 1, with 0 for bare cloth.
    pub first: u8,
    pub second: u8,
}

/// A backstitch, between points in tenths of a stitch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Line {
    pub from: (u16, u16),
    pub to: (u16, u16),
    pub thread: u8,
}

/// A knot or a bead, at a point in tenths of a stitch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Knot {
    pub at: (u16, u16),
    pub thread: u8,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Chart {
    pub title: String,
    /// Who designed it and any rights notice, as the chart gives them.
    pub credit: String,
    /// What the designer wrote for whoever sews it.
    pub notes: String,
    pub width: u16,
    pub height: u16,
    pub threads: Vec<Thread>,
    /// Row by row from the top, 0 for bare cloth and otherwise the thread's
    /// place counted from 1.
    pub squares: Vec<u8>,
    /// In the order of their squares.
    pub parts: Vec<Part>,
    pub lines: Vec<Line>,
    pub knots: Vec<Knot>,
}

impl Chart {
    pub fn square(&self, column: u16, row: u16) -> u8 {
        if column >= self.width || row >= self.height {
            return 0;
        }
        self.squares
            .get(self.place(column, row))
            .copied()
            .unwrap_or(0)
    }

    pub fn place(&self, column: u16, row: u16) -> usize {
        usize::from(row) * usize::from(self.width) + usize::from(column)
    }

    /// Squares to sew, counting one sewn in part as one.
    pub fn stitches(&self) -> usize {
        self.squares.iter().filter(|square| **square != 0).count()
    }

    /// How many blocks of ten across and down.
    pub fn blocks(&self) -> (u16, u16) {
        (self.width.div_ceil(10), self.height.div_ceil(10))
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.squares.len() + 4096);
        out.extend_from_slice(MARK);
        put_text(&mut out, &self.title);
        put_text(&mut out, &self.credit);
        put_text(&mut out, &self.notes);
        put_number(&mut out, self.width);
        put_number(&mut out, self.height);
        put_number(&mut out, short(self.threads.len()));
        for thread in &self.threads {
            put_text(&mut out, &thread.number);
            put_text(&mut out, &thread.name);
            out.extend_from_slice(&thread.shade);
            out.push(thread.strands);
        }
        out.extend_from_slice(&self.squares);
        put_number(&mut out, short(self.parts.len()));
        for part in &self.parts {
            out.extend_from_slice(&part.at.to_le_bytes());
            out.extend_from_slice(&[u8::from(part.falling), part.first, part.second]);
        }
        put_number(&mut out, short(self.lines.len()));
        for line in &self.lines {
            for number in [line.from.0, line.from.1, line.to.0, line.to.1] {
                put_number(&mut out, number);
            }
            out.push(line.thread);
        }
        put_number(&mut out, short(self.knots.len()));
        for knot in &self.knots {
            put_number(&mut out, knot.at.0);
            put_number(&mut out, knot.at.1);
            out.push(knot.thread);
        }
        out
    }

    /// Reads a kept chart back, or `None` for anything [`Chart::encode`]
    /// could not have written.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut rest = bytes.strip_prefix(MARK.as_slice())?;
        let from = &mut rest;
        let title = take_text(from)?;
        let credit = take_text(from)?;
        let notes = take_text(from)?;
        let (width, height) = (take_number(from)?, take_number(from)?);
        let count = usize::from(take_number(from)?);
        if width == 0
            || height == 0
            || width > WIDEST
            || height > WIDEST
            || !(1..=MOST_THREADS).contains(&count)
        {
            return None;
        }
        let mut threads = Vec::with_capacity(count);
        for _ in 0..count {
            let number = take_text(from)?;
            let name = take_text(from)?;
            let rest = take(from, 4)?;
            threads.push(Thread {
                number,
                name,
                shade: [rest[0], rest[1], rest[2]],
                strands: rest[3],
            });
        }
        let known = |thread: u8| usize::from(thread) <= count;
        let squares = take(from, usize::from(width) * usize::from(height))?.to_vec();
        let mut parts = Vec::new();
        for _ in 0..take_number(from)? {
            let part = take(from, 7)?;
            let at = u32::from_le_bytes([part[0], part[1], part[2], part[3]]);
            if usize::try_from(at).ok()? >= squares.len() || !known(part[5]) || !known(part[6]) {
                return None;
            }
            parts.push(Part {
                at,
                falling: part[4] != 0,
                first: part[5],
                second: part[6],
            });
        }
        let mut lines = Vec::new();
        for _ in 0..take_number(from)? {
            let from_point = (take_number(from)?, take_number(from)?);
            let to = (take_number(from)?, take_number(from)?);
            lines.push(Line {
                from: from_point,
                to,
                thread: take(from, 1)?[0],
            });
        }
        let mut knots = Vec::new();
        for _ in 0..take_number(from)? {
            let at = (take_number(from)?, take_number(from)?);
            knots.push(Knot {
                at,
                thread: take(from, 1)?[0],
            });
        }
        if !from.is_empty()
            || !squares.iter().all(|square| known(*square))
            || !lines
                .iter()
                .all(|line| line.thread > 0 && known(line.thread))
            || !knots
                .iter()
                .all(|knot| knot.thread > 0 && known(knot.thread))
        {
            return None;
        }
        Some(Self {
            title,
            credit,
            notes,
            width,
            height,
            threads,
            squares,
            parts,
            lines,
            knots,
        })
    }
}

fn short(length: usize) -> u16 {
    u16::try_from(length).unwrap_or(u16::MAX)
}

fn put_number(out: &mut Vec<u8>, number: u16) {
    out.extend_from_slice(&number.to_le_bytes());
}

fn put_text(out: &mut Vec<u8>, text: &str) {
    let mut end = text.len().min(4000);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    put_number(out, short(end));
    out.extend_from_slice(&text.as_bytes()[..end]);
}

fn take<'a>(from: &mut &'a [u8], length: usize) -> Option<&'a [u8]> {
    if from.len() < length {
        return None;
    }
    let (taken, rest) = from.split_at(length);
    *from = rest;
    Some(taken)
}

fn take_number(from: &mut &[u8]) -> Option<u16> {
    take(from, 2).map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn take_text(from: &mut &[u8]) -> Option<String> {
    let length = usize::from(take_number(from)?);
    String::from_utf8(take(from, length)?.to_vec()).ok()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A small chart with one of everything in it.
    pub fn sample() -> Chart {
        let mut squares = vec![0; 23 * 12];
        squares[0] = 1;
        squares[24] = 2;
        squares[23 * 12 - 1] = 1;
        Chart {
            title: "Robin".to_owned(),
            credit: "A designer".to_owned(),
            notes: "Two strands throughout.".to_owned(),
            width: 23,
            height: 12,
            threads: vec![
                Thread {
                    number: "DMC 321".to_owned(),
                    name: "Red".to_owned(),
                    shade: [190, 20, 40],
                    strands: 2,
                },
                Thread {
                    name: "Dark brown".to_owned(),
                    shade: [60, 40, 20],
                    ..Thread::default()
                },
            ],
            squares,
            parts: vec![Part {
                at: 24,
                falling: true,
                first: 2,
                second: 1,
            }],
            lines: vec![Line {
                from: (10, 10),
                to: (25, 40),
                thread: 2,
            }],
            knots: vec![Knot {
                at: (35, 45),
                thread: 1,
            }],
        }
    }

    #[test]
    fn a_chart_reads_back_as_it_was_written() {
        let chart = sample();
        assert_eq!(Chart::decode(&chart.encode()), Some(chart));
    }

    #[test]
    fn a_chart_cut_short_anywhere_is_refused_and_never_panics() {
        let bytes = sample().encode();
        for end in 0..bytes.len() {
            assert_eq!(Chart::decode(&bytes[..end]), None, "{end} bytes");
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert_eq!(Chart::decode(&longer), None);
        // Every byte spoiled in turn: it may still be a chart, with another
        // letter in its title, but it may not stop the application.
        for at in 0..bytes.len() {
            let mut spoiled = bytes.clone();
            spoiled[at] ^= 0xff;
            let _ = Chart::decode(&spoiled);
        }
    }

    #[test]
    fn a_thread_is_named_once() {
        let thread = |number: &str, name: &str| {
            Thread {
                number: number.to_owned(),
                name: name.to_owned(),
                ..Thread::default()
            }
            .label()
        };
        assert_eq!(thread("DMC 311", "Navy"), "DMC 311 Navy");
        assert_eq!(thread("", "Navy"), "Navy");
        assert_eq!(thread("DMC 311", ""), "DMC 311");
        assert_eq!(thread("Navy", "navy"), "navy");
        assert_eq!(thread("", ""), "Unnamed thread");
    }

    #[test]
    fn a_chart_that_does_not_end_on_a_ten_still_has_its_last_block() {
        assert_eq!(sample().blocks(), (3, 2));
        assert_eq!(sample().square(23, 0), 0);
        assert_eq!(sample().square(22, 11), 1);
    }
}
