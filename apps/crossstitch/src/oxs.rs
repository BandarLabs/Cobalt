//! Reading Open Cross Stitch (OXS) files, the XML that most chart programs
//! can save.
//!
//! A large chart is several megabytes, and the reader stops an application
//! that keeps it waiting. So a file is read a slice at a time: call
//! [`Reader::step`] until it answers with a chart, and give the reader a turn
//! in between.

use crate::chart::{Chart, Knot, Line, Part, Thread, MOST_THREADS, WIDEST};
use kobo_xml::Event;
use std::collections::BTreeMap;

/// Small enough to read well inside one turn on the slowest reader.
const SLICE: usize = 96 * 1024;
/// The longest single element looked for before giving the file up.
const LONGEST: usize = 512 * 1024;
const MOST_PALETTE: usize = 2000;

pub struct Imported {
    pub chart: Chart,
    /// The squares the file says are sewn already.
    pub done: Vec<u32>,
}

pub enum Step {
    /// More to read, with how far it has got out of a hundred.
    More(u8),
    Finished(Box<Imported>),
    Refused(String),
}

pub struct Reader {
    bytes: Vec<u8>,
    read: usize,
    seen_chart: bool,
    size: Option<(u16, u16)>,
    title: String,
    credit: Vec<String>,
    notes: String,
    palette: Vec<(u32, Thread)>,
    /// The palette places used so far, and the number each has for now.
    used: BTreeMap<u32, u8>,
    /// One wider and taller than the chart. Some programs count squares from
    /// 0 and some from 1, and which one this is shows only at the end.
    squares: Vec<u8>,
    done: Vec<(u16, u16)>,
    parts: Vec<((u16, u16), bool, u8, u8)>,
    lines: Vec<Line>,
    knots: Vec<Knot>,
    /// Whether any square sits past the edge, which only a chart counted
    /// from 1 has, or in the first row or column, which it cannot have.
    past_edge: bool,
    at_nought: bool,
    refusal: Option<String>,
}

impl Reader {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            read: 0,
            seen_chart: false,
            size: None,
            title: String::new(),
            credit: Vec::new(),
            notes: String::new(),
            palette: Vec::new(),
            used: BTreeMap::new(),
            squares: Vec::new(),
            done: Vec::new(),
            parts: Vec::new(),
            lines: Vec::new(),
            knots: Vec::new(),
            past_edge: false,
            at_nought: false,
            refusal: None,
        }
    }

    /// Reads one slice more.
    pub fn step(&mut self) -> Step {
        if self.read == 0 && self.bytes.starts_with(&[0xff, 0xfe]) {
            return Step::Refused(
                "This chart is saved as UTF-16. Save it as UTF-8 and send it again.".to_owned(),
            );
        }
        if self.read < self.bytes.len() {
            let Some(end) = self.cut() else {
                return Step::Refused(DAMAGED.to_owned());
            };
            let bytes = std::mem::take(&mut self.bytes);
            let text = String::from_utf8_lossy(&bytes[self.read..end]);
            let mut decoded = Vec::new();
            kobo_xml::scan(&text, &mut decoded, |event| self.take(&event));
            drop(text);
            self.bytes = bytes;
            self.read = end;
            if let Some(refusal) = self.refusal.take() {
                return Step::Refused(refusal);
            }
        }
        if self.read < self.bytes.len() {
            let percent = self.read * 100 / self.bytes.len();
            return Step::More(u8::try_from(percent).unwrap_or(99));
        }
        match self.finish() {
            Ok(imported) => Step::Finished(Box::new(imported)),
            Err(refusal) => Step::Refused(refusal),
        }
    }

    /// Where the next slice ends: after an element, never inside one and
    /// never inside a comment, which may hold anything.
    fn cut(&self) -> Option<usize> {
        let rest = &self.bytes[self.read..];
        if rest.len() <= SLICE {
            return Some(self.bytes.len());
        }
        let mut length = SLICE;
        loop {
            let slice = &rest[..length.min(rest.len())];
            if let Some(close) = slice.iter().rposition(|byte| *byte == b'>') {
                let slice = &slice[..=close];
                let opened = find_last(slice, b"<!--");
                let open = opened.is_some_and(|at| find_last(&slice[at..], b"-->").is_none());
                match opened {
                    Some(at) if open && at > 0 => return Some(self.read + at),
                    _ if !open => return Some(self.read + close + 1),
                    _ => {}
                }
            }
            if length >= rest.len() {
                return Some(self.bytes.len());
            }
            if length >= LONGEST {
                return None;
            }
            length *= 2;
        }
    }

    fn take(&mut self, event: &Event<'_>) {
        if self.refusal.is_some() {
            return;
        }
        let Event::Open { name, .. } = event else {
            return;
        };
        match *name {
            "chart" => self.seen_chart = true,
            "properties" => self.properties(event),
            "palette_item" => self.palette_item(event),
            "stitch" => self.stitch(event),
            "partstitch" => self.part(event),
            "backstitch" => self.line(event),
            "object" => self.object(event),
            _ => {}
        }
    }

    fn properties(&mut self, event: &Event<'_>) {
        if self.size.is_some() {
            return;
        }
        let side = |name: &str| number(event, name).and_then(|side| u32::try_from(side).ok());
        let (Some(width), Some(height)) = (side("chartwidth"), side("chartheight")) else {
            self.refusal = Some("This chart does not say how large it is.".to_owned());
            return;
        };
        let widest = u32::from(WIDEST);
        if width == 0 || height == 0 || width > widest || height > widest {
            self.refusal = Some(format!(
                "This chart is {width} by {height} stitches. A chart can be up to {WIDEST} each \
                 way, so save it in parts and send those."
            ));
            return;
        }
        let (width, height) = (
            u16::try_from(width).unwrap_or(WIDEST),
            u16::try_from(height).unwrap_or(WIDEST),
        );
        self.size = Some((width, height));
        self.squares = vec![0; (usize::from(width) + 1) * (usize::from(height) + 1)];
        self.title = words(event, "charttitle", 120);
        self.notes = words(event, "instructions", 2000);
        for name in ["author", "copyright"] {
            let words = words(event, name, 200);
            if !words.is_empty() && !self.credit.contains(&words) {
                self.credit.push(words);
            }
        }
    }

    fn palette_item(&mut self, event: &Event<'_>) {
        let Some(index) = number(event, "index").and_then(|index| u32::try_from(index).ok()) else {
            return;
        };
        if index == 0 || self.palette.len() >= MOST_PALETTE {
            return;
        }
        self.palette.push((
            index,
            Thread {
                number: words(event, "number", 40),
                name: words(event, "name", 60),
                shade: event
                    .attribute("color")
                    .and_then(|colour| shade(&colour))
                    .unwrap_or([128; 3]),
                strands: number(event, "strands")
                    .and_then(|strands| u8::try_from(strands).ok())
                    .filter(|strands| *strands <= 12)
                    .unwrap_or(0),
            },
        ));
    }

    /// The thread an element names, as a number of our own from 1. `None`
    /// for bare cloth.
    fn thread(&mut self, event: &Event<'_>, name: &str) -> Option<u8> {
        let index = u32::try_from(number(event, name)?).ok()?;
        if index == 0 {
            return None;
        }
        if let Some(thread) = self.used.get(&index) {
            return Some(*thread);
        }
        if self.used.len() >= MOST_THREADS {
            self.refusal = Some(format!(
                "This chart uses more than {MOST_THREADS} threads, more than there are signs for. \
                 Reduce its colours and send it again."
            ));
            return None;
        }
        let thread = u8::try_from(self.used.len() + 1).ok()?;
        self.used.insert(index, thread);
        Some(thread)
    }

    /// A square inside the chart, or just past it, by the names of its
    /// attributes.
    fn at(&mut self, event: &Event<'_>, across: &str, down: &str) -> Option<(u16, u16)> {
        let (width, height) = self.size?;
        let column = u16::try_from(number(event, across)?).ok()?;
        let row = u16::try_from(number(event, down)?).ok()?;
        if column > width || row > height {
            return None;
        }
        self.past_edge |= column == width || row == height;
        self.at_nought |= column == 0 || row == 0;
        Some((column, row))
    }

    fn put(&mut self, (column, row): (u16, u16), thread: u8) {
        let Some((width, _)) = self.size else { return };
        let place = usize::from(row) * (usize::from(width) + 1) + usize::from(column);
        if let Some(square) = self.squares.get_mut(place) {
            *square = thread;
        }
    }

    fn stitch(&mut self, event: &Event<'_>) {
        let Some(at) = self.at(event, "x", "y") else {
            return;
        };
        let Some(thread) = self.thread(event, "palindex") else {
            return;
        };
        self.put(at, thread);
        if event
            .attribute("marked")
            .is_some_and(|marked| marked.eq_ignore_ascii_case("true"))
        {
            self.done.push(at);
        }
    }

    fn part(&mut self, event: &Event<'_>) {
        let Some(at) = self.at(event, "x", "y") else {
            return;
        };
        let first = self.thread(event, "palindex1");
        let second = self.thread(event, "palindex2");
        let Some(own) = first.or(second) else { return };
        let falling = matches!(number(event, "direction"), Some(2 | 4));
        self.share(at, own, falling, first.unwrap_or(0), second.unwrap_or(0));
    }

    fn share(&mut self, at: (u16, u16), own: u8, falling: bool, first: u8, second: u8) {
        self.put(at, own);
        if self.parts.len() < usize::from(u16::MAX) {
            self.parts.push((at, falling, first, second));
        }
    }

    fn line(&mut self, event: &Event<'_>) {
        let (Some((from, to)), Some(thread)) = (ends(event), self.thread(event, "palindex")) else {
            return;
        };
        if self.lines.len() < usize::from(u16::MAX) {
            self.lines.push(Line { from, to, thread });
        }
    }

    /// Everything else that is sewn at a point. Beads and knots are drawn as
    /// a dot, and any smaller stitch as a square sewn in part.
    fn object(&mut self, event: &Event<'_>) {
        let kind = event
            .attribute("objecttype")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let Some(thread) = self.thread(event, "palindex") else {
            return;
        };
        if kind.contains("knot") || kind.contains("bead") {
            if let (Some(across), Some(down)) = (tenths(event, "x1"), tenths(event, "y1")) {
                if self.knots.len() < usize::from(u16::MAX) {
                    self.knots.push(Knot {
                        at: (across, down),
                        thread,
                    });
                }
            }
        } else if let Some(at) = self.at(event, "x1", "y1") {
            self.share(at, thread, false, thread, 0);
        }
    }

    /// The threads in use, and for each number they went by while reading,
    /// the one they have now.
    fn ordered(&self) -> (Vec<Thread>, Vec<u8>) {
        // Threads in the order the chart lists them, not the order they
        // happen to be sewn in, so the key matches a printed one.
        let mut order: Vec<(usize, u32, u8)> = self
            .used
            .iter()
            .map(|(index, thread)| {
                let listed = self.palette.iter().position(|(own, _)| own == index);
                (listed.unwrap_or(usize::MAX), *index, *thread)
            })
            .collect();
        order.sort_unstable();
        let mut renamed = vec![0_u8; order.len() + 1];
        let mut threads = Vec::with_capacity(order.len());
        for (place, (listed, index, thread)) in order.iter().enumerate() {
            renamed[usize::from(*thread)] = u8::try_from(place + 1).unwrap_or(0);
            threads.push(self.palette.get(*listed).map_or_else(
                || Thread {
                    name: format!("Thread {index}"),
                    shade: [128; 3],
                    ..Thread::default()
                },
                |(_, thread)| thread.clone(),
            ));
        }
        (threads, renamed)
    }

    fn finish(&mut self) -> Result<Imported, String> {
        if !self.seen_chart {
            return Err(
                "This is not an OXS chart. Save the chart as OXS in your chart program.".to_owned(),
            );
        }
        let (width, height) = self
            .size
            .ok_or_else(|| "This chart does not say how large it is.".to_owned())?;
        if self.used.is_empty() {
            return Err("This chart has no stitches in it.".to_owned());
        }
        let base = u16::from(self.past_edge && !self.at_nought);

        let (threads, renamed) = self.ordered();
        let mut squares = Vec::with_capacity(usize::from(width) * usize::from(height));
        for row in 0..height {
            let start = usize::from(row + base) * (usize::from(width) + 1) + usize::from(base);
            squares.extend(
                self.squares[start..start + usize::from(width)]
                    .iter()
                    .map(|thread| renamed[usize::from(*thread)]),
            );
        }
        self.squares = Vec::new();
        let place = |(column, row): (u16, u16)| {
            let (column, row) = (column.checked_sub(base)?, row.checked_sub(base)?);
            (column < width && row < height)
                .then(|| u32::from(row) * u32::from(width) + u32::from(column))
        };
        let done = self.done.iter().filter_map(|at| place(*at)).collect();
        let mut parts: Vec<Part> = self
            .parts
            .iter()
            .filter_map(|(at, falling, first, second)| {
                Some(Part {
                    at: place(*at)?,
                    falling: *falling,
                    first: renamed[usize::from(*first)],
                    second: renamed[usize::from(*second)],
                })
            })
            .collect();
        // Drawing looks parts up by their square.
        parts.sort_by_key(|part| part.at);

        // Lines run between corners. A chart counted from 1 may still give
        // its corners from 0, and only the corners themselves tell.
        let corners_from_nought = self
            .lines
            .iter()
            .flat_map(|line| [line.from, line.to])
            .chain(self.knots.iter().map(|knot| knot.at))
            .any(|(across, down)| across < 10 || down < 10);
        let back = if corners_from_nought { 0 } else { base * 10 };
        let corner = |(across, down): (u16, u16)| {
            (
                across.saturating_sub(back).min(width * 10),
                down.saturating_sub(back).min(height * 10),
            )
        };
        Ok(Imported {
            done,
            chart: Chart {
                title: std::mem::take(&mut self.title),
                credit: self.credit.join(". "),
                notes: std::mem::take(&mut self.notes),
                width,
                height,
                threads,
                squares,
                parts,
                lines: self
                    .lines
                    .iter()
                    .map(|line| Line {
                        from: corner(line.from),
                        to: corner(line.to),
                        thread: renamed[usize::from(line.thread)],
                    })
                    .collect(),
                knots: self
                    .knots
                    .iter()
                    .map(|knot| Knot {
                        at: corner(knot.at),
                        thread: renamed[usize::from(knot.thread)],
                    })
                    .collect(),
            },
        })
    }
}

const DAMAGED: &str = "This chart could not be read. Save it as OXS again and send that.";

fn find_last(within: &[u8], wanted: &[u8]) -> Option<usize> {
    within
        .windows(wanted.len())
        .rposition(|window| window == wanted)
}

/// A whole number, allowing for programs that write every number with a
/// decimal point.
fn number(event: &Event<'_>, name: &str) -> Option<i64> {
    let text = event.attribute(name)?;
    let text = text.trim();
    let whole = text.split_once(['.', ',']).map_or(text, |(whole, _)| whole);
    whole.parse().ok()
}

/// A place in tenths of a stitch.
fn tenths(event: &Event<'_>, name: &str) -> Option<u16> {
    let text = event.attribute(name)?;
    let text = text.trim();
    let (whole, fraction) = text.split_once(['.', ',']).unwrap_or((text, "0"));
    let whole: u16 = whole.parse().ok()?;
    let fraction = fraction
        .chars()
        .next()
        .and_then(|digit| digit.to_digit(10))
        .unwrap_or(0);
    whole
        .checked_mul(10)?
        .checked_add(u16::try_from(fraction).ok()?)
}

/// Both ends of a backstitch.
fn ends(event: &Event<'_>) -> Option<((u16, u16), (u16, u16))> {
    Some((
        (tenths(event, "x1")?, tenths(event, "y1")?),
        (tenths(event, "x2")?, tenths(event, "y2")?),
    ))
}

/// An attribute as one line of plain words, at most `most` characters long.
fn words(event: &Event<'_>, name: &str, most: usize) -> String {
    let text = event.attribute(name).unwrap_or_default();
    let mut words = String::new();
    for word in text.split(|character: char| character.is_whitespace() || character.is_control()) {
        if word.is_empty() {
            continue;
        }
        if !words.is_empty() {
            words.push(' ');
        }
        words.push_str(word);
    }
    if words.chars().count() > most {
        words = words.chars().take(most).collect();
    }
    words
}

fn shade(text: &str) -> Option<[u8; 3]> {
    let text = text.trim().trim_start_matches('#');
    if text.len() != 6 || !text.is_ascii() {
        return None;
    }
    let part = |at: usize| u8::from_str_radix(&text[at..at + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Imported, String> {
        read_bytes(text.as_bytes().to_vec())
    }

    fn read_bytes(bytes: Vec<u8>) -> Result<Imported, String> {
        let mut reader = Reader::new(bytes);
        for _ in 0..10_000 {
            match reader.step() {
                Step::More(_) => {}
                Step::Finished(imported) => return Ok(*imported),
                Step::Refused(said) => return Err(said),
            }
        }
        panic!("the reader never finished");
    }

    const SMALL: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<chart><properties chartwidth="4" chartheight="3" charttitle="Robin &amp; holly" author="A. Designer"
 copyright="2020" instructions="Two strands."/>
<palette><palette_item index="0" number="cloth" name="cloth" color="FFFFFF"/>
<palette_item index="1" number="DMC 321" name="Red" color="BE1428" strands="2"/>
<palette_item index="2" number="DMC 890" name="Green" color="0A3C1E"/>
<palette_item index="3" number="DMC 310" name="Black" color="000000"/></palette>
<fullstitches><stitch x="1" y="0" palindex="2"/><stitch x="0" y="0" palindex="1" marked="true"/>
<stitch x="3" y="2" palindex="1"/><stitch x="2" y="2" palindex="0"/></fullstitches>
<partstitches><partstitch x="2" y="1" palindex1="1" palindex2="2" direction="2"/></partstitches>
<backstitches><backstitch x1="0" y1="0" x2="1.5" y2="2" palindex="3"/></backstitches>
<ornaments_inc_knots_and_beads><object x1="2.5" y1="1.5" palindex="3" objecttype="knot"/>
</ornaments_inc_knots_and_beads></chart>"#;

    #[test]
    fn a_chart_with_one_of_everything_is_read() {
        let Imported { chart, done } = read(SMALL).expect("a chart");
        assert_eq!(chart.title, "Robin & holly");
        assert_eq!(chart.credit, "A. Designer. 2020");
        assert_eq!(chart.notes, "Two strands.");
        assert_eq!((chart.width, chart.height), (4, 3));
        let names: Vec<String> = chart.threads.iter().map(Thread::label).collect();
        assert_eq!(names, ["DMC 321 Red", "DMC 890 Green", "DMC 310 Black"]);
        assert_eq!(chart.threads[0].strands, 2);
        assert_eq!(chart.squares, [1, 2, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]);
        assert_eq!(done, [0]);
        assert_eq!(chart.parts.len(), 1);
        assert_eq!((chart.parts[0].at, chart.parts[0].falling), (6, true));
        assert_eq!(chart.lines[0].to, (15, 20));
        assert_eq!(chart.knots[0].at, (25, 15));
        assert_eq!(Chart::decode(&chart.encode()), Some(chart));
    }

    #[test]
    fn a_chart_counted_from_one_lands_in_the_same_place() {
        let from_one = r#"<chart><properties chartwidth="2" chartheight="2"/>
<palette><palette_item index="7" number="1" name="Red" color="ff0000"/></palette>
<fullstitches><stitch x="1" y="1" palindex="7"/><stitch x="2" y="2" palindex="7"/></fullstitches>
<backstitches><backstitch x1="1" y1="1" x2="3" y2="3" palindex="7"/></backstitches></chart>"#;
        let chart = read(from_one).expect("a chart").chart;
        assert_eq!(chart.squares, [1, 0, 0, 1]);
        assert_eq!((chart.lines[0].from, chart.lines[0].to), ((0, 0), (20, 20)));
    }

    #[test]
    fn a_large_chart_is_read_in_turns_and_loses_nothing_at_the_joins() {
        use std::fmt::Write as _;
        let mut text = String::from(
            "<chart><properties chartwidth=\"200\" chartheight=\"200\"/><palette>\
             <palette_item index=\"1\" name=\"Red\" color=\"FF0000\"/></palette><fullstitches>",
        );
        for row in 0..200 {
            for column in 0..200 {
                let _ = writeln!(text, "<stitch x=\"{column}\" y=\"{row}\" palindex=\"1\"/>");
            }
            text.push_str("<!-- a note > with a <stitch x=\"0\"/> in it -->");
        }
        text.push_str("</fullstitches></chart>");
        let mut reader = Reader::new(text.into_bytes());
        let mut turns = 0;
        let chart = loop {
            turns += 1;
            match reader.step() {
                Step::More(percent) => assert!(percent < 100),
                Step::Finished(imported) => break imported.chart,
                Step::Refused(said) => panic!("{said}"),
            }
        };
        assert!(turns > 5, "only {turns} turns");
        assert_eq!(chart.stitches(), 40_000);
    }

    #[test]
    fn files_that_are_not_charts_are_refused_in_plain_words() {
        for (text, wanted) in [
            ("", "not an OXS chart"),
            ("<html><body>No</body></html>", "not an OXS chart"),
            ("<chart></chart>", "how large"),
            ("<chart><properties/></chart>", "how large"),
            (
                "<chart><properties chartwidth=\"900\" chartheight=\"20\"/></chart>",
                "900 by 20",
            ),
            (
                "<chart><properties chartwidth=\"20\" chartheight=\"20\"/></chart>",
                "no stitches",
            ),
        ] {
            let said = read(text).err().expect("a refusal");
            assert!(said.contains(wanted), "{text}: {said}");
        }
        let utf16 = [0xff, 0xfe, b'<', 0, b'c', 0].to_vec();
        assert!(read_bytes(utf16)
            .err()
            .is_some_and(|said| said.contains("UTF-8")));
        let endless = vec![b'x'; 3 * 1024 * 1024];
        assert!(read_bytes(endless).is_err());
    }

    #[test]
    fn a_chart_cut_short_or_spoiled_never_panics() {
        for end in 0..SMALL.len() {
            if SMALL.is_char_boundary(end) {
                let _ = read(&SMALL[..end]);
            }
        }
        for at in 0..SMALL.len() {
            let mut bytes = SMALL.as_bytes().to_vec();
            bytes[at] = b'9';
            let _ = read_bytes(bytes);
        }
    }

    #[test]
    fn stitches_outside_the_chart_and_threads_it_never_lists_are_survived() {
        let odd = r#"<chart><properties chartwidth="3" chartheight="1"/>
<fullstitches><stitch x="90" y="0" palindex="1"/><stitch x="-1" y="0" palindex="1"/>
<stitch x="0" y="0" palindex="12"/></fullstitches></chart>"#;
        let chart = read(odd).expect("a chart").chart;
        assert_eq!(chart.squares, [1, 0, 0]);
        assert_eq!(chart.threads[0].label(), "Thread 12");
    }

    #[test]
    fn the_chart_that_comes_with_the_app_is_whole() {
        let bytes = include_bytes!("../data/dillmont-288.oxs").to_vec();
        let chart = read_bytes(bytes).expect("a chart").chart;
        assert_eq!((chart.width, chart.height), (72, 40));
        assert_eq!(chart.stitches(), 72 * 40);
        assert_eq!(chart.threads.len(), 8);
        let count = |wanted: &str| {
            let at = chart
                .threads
                .iter()
                .position(|thread| thread.number == wanted)
                .expect("the thread");
            chart
                .squares
                .iter()
                .filter(|square| usize::from(**square) == at + 1)
                .count()
        };
        // Four plain rows of 72 and eight starred ones, as printed.
        assert_eq!(count("DMC 322"), 288);
        assert_eq!(count("DMC 470"), 590);
        assert_eq!(count("DMC 311"), 754);
    }
}
