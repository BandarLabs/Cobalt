//! Where the reader is, said at the foot of the page.
//!
//! # Why the page says it at all
//!
//! The place used to be given only when the controls were opened: a reader
//! who wanted to know how much of a chapter was left tapped the middle of the
//! page, read one line, and tapped again to put the panel away. That is two
//! repaints of an E Ink panel to learn a number, and it is the number a
//! reader looks for most often: whether there is time to finish the chapter.
//!
//! # Why it is on a bare page too
//!
//! It used to belong to the bar and go with it, on the idea that a page given
//! the whole panel should be the words and nothing else. Readers asked for
//! the opposite: the stock reader and every other one keep a quiet line of
//! progress under a bare page, and that line is where the eye goes to decide
//! whether to read on. So it is drawn whatever the bar does, and a reader who
//! wants the words alone unticks every item, which gives the page the room
//! back.
//!
//! # Why it is measured before the book is
//!
//! The line takes room, and room taken from under a page that has already
//! been set is the last line of that page. The room is taken off the area
//! the book is broken into, once, where the bar's own height is taken off
//! it, so a page is as tall as what is left and the line is drawn in what was
//! kept back. It is one line on every page or it is not drawn: a line that
//! wrapped to two would need twice the room, and only on some pages.
//!
//! # Why a header and a footer
//!
//! The stock reader says where the reader is twice: the chapter over the
//! page and the book under it, each as pages, a percentage or the time left,
//! with a bar along the foot that fills as the book is read. A reader moving
//! between the two should find everything where they left it, so the
//! [`Progress`] chosen here is the stock reader's, down to its defaults.
//! It is set as written rather than in the stock reader's capitals, which
//! readers found shouted. Turning everything off gives the page the whole panel again.
//!
//! # Why time is measured in characters
//!
//! Time left is what is left to read at the pace this reader reads, and the
//! pace is learned from how long each page stayed up before it was turned.
//! A page holds more words at a smaller type size and fewer beside a
//! picture, so the pace is kept as characters a minute ([`Pace`]): the same
//! reader reads the same characters at the same speed whatever the book or
//! the type size, which a time per page would not survive.

use std::time::Instant;

use kobo_sdk::ScreenBuilder;
use kobo_ui::{DisplayMetrics, Face, FontSize, ProseArea};

use crate::Reader;

/// What a line at the head or the foot of the page counts: the pages, how
/// far in, or the time left, of the chapter at the head and of the book at
/// the foot, as the stock reader counts them.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum Measure {
    #[default]
    Pages,
    Percent,
    Time,
    Off,
}

impl Measure {
    /// Each choice, its action at the head and at the foot, and its name,
    /// in the order they are offered.
    pub const CHOICES: [(Self, &'static str, &'static str, &'static str); 4] = [
        (
            Self::Pages,
            "reader-head-pages",
            "reader-foot-pages",
            "Pages",
        ),
        (
            Self::Percent,
            "reader-head-percent",
            "reader-foot-percent",
            "Percent",
        ),
        (
            Self::Time,
            "reader-head-time",
            "reader-foot-time",
            "Time left",
        ),
        (Self::Off, "reader-head-off", "reader-foot-off", "Off"),
    ];

    const fn bits(self) -> u8 {
        match self {
            Self::Pages => 0,
            Self::Percent => 1,
            Self::Time => 2,
            Self::Off => 3,
        }
    }

    const fn from_bits(bits: u8) -> Self {
        match bits & 0b11 {
            0 => Self::Pages,
            1 => Self::Percent,
            2 => Self::Time,
            _ => Self::Off,
        }
    }

    /// What a tap on the line says next. Never off: a line tapped away
    /// would take the place to tap it back with it.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Pages => Self::Percent,
            Self::Percent => Self::Time,
            Self::Time | Self::Off => Self::Pages,
        }
    }
}

/// What a page says about where the reader is: the chapter on a line at its
/// head, the book on a line at its foot, and a bar under it that fills as
/// the book is read.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Progress {
    pub head: Measure,
    pub foot: Measure,
    pub bar: bool,
    /// The time of day at the end of the header.
    pub clock: bool,
}

impl Progress {
    /// A bare page: the words and nothing else.
    pub const NOTHING: Self = Self {
        head: Measure::Off,
        foot: Measure::Off,
        bar: false,
        clock: false,
    };

    /// Set in every byte this keeps, so a byte kept before there was a head
    /// is read as the default rather than as a choice nobody made.
    const KEPT: u8 = 0x80;

    /// The choice as one byte, for an application to keep.
    #[must_use]
    pub const fn bits(self) -> u8 {
        Self::KEPT
            | self.head.bits()
            | (self.foot.bits() << 2)
            | ((self.bar as u8) << 4)
            | ((self.clock as u8) << 5)
    }

    /// A choice kept with [`Self::bits`].
    #[must_use]
    pub const fn from_bits(bits: u8) -> Self {
        if bits & Self::KEPT == 0 {
            return Self::DEFAULT;
        }
        Self {
            head: Measure::from_bits(bits),
            foot: Measure::from_bits(bits >> 2),
            bar: bits & 0b1_0000 != 0,
            clock: bits & 0b10_0000 != 0,
        }
    }

    /// As the stock reader comes: the pages of the chapter over the page,
    /// the pages of the book under it, and the bar.
    const DEFAULT: Self = Self {
        head: Measure::Pages,
        foot: Measure::Pages,
        bar: true,
        clock: false,
    };
}

impl Default for Progress {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// How fast this reader reads, learned from how long pages stay up.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Pace {
    per_minute: u32,
    pages: u32,
}

impl Pace {
    /// Pages timed before the pace is trusted enough to say a time.
    const READY: u32 = 3;
    /// The pace answers to the last this many pages, so it follows a reader
    /// who speeds up through a thriller or slows down through a treatise.
    const MEMORY: u32 = 10;

    /// The pace as eight bytes, for an application to keep.
    #[must_use]
    pub fn encode(self) -> [u8; 8] {
        let mut bytes = [0; 8];
        bytes[..4].copy_from_slice(&self.per_minute.to_le_bytes());
        bytes[4..].copy_from_slice(&self.pages.to_le_bytes());
        bytes
    }

    /// A pace kept with [`Self::encode`], or none learned yet.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Self {
        let word = |at: usize| {
            bytes
                .get(at..at + 4)
                .and_then(|b| <[u8; 4]>::try_from(b).ok())
                .map_or(0, u32::from_le_bytes)
        };
        Self {
            per_minute: word(0),
            pages: word(4),
        }
    }

    /// Characters read a minute, once enough pages have been timed.
    #[must_use]
    pub const fn characters_a_minute(self) -> Option<u32> {
        if self.pages >= Self::READY && self.per_minute > 0 {
            Some(self.per_minute)
        } else {
            None
        }
    }

    /// Learns from a page of `characters` that was up for `millis` before
    /// it was turned. A page flicked past, one left up while the reader was
    /// elsewhere, and one with a line or two on it say nothing about how
    /// fast anybody reads, and are passed over.
    pub fn took(&mut self, characters: u32, millis: u64) {
        if characters < 100 || !(1_500..=600_000).contains(&millis) {
            return;
        }
        let rate = u64::from(characters) * 60_000 / millis;
        // Somewhere between a slow reader of a hard book (thirty words a
        // minute) and skimming (well past a thousand).
        if !(150..=6_000).contains(&rate) {
            return;
        }
        let rate = u32::try_from(rate).unwrap_or(u32::MAX);
        let weight = self.pages.min(Self::MEMORY - 1);
        self.per_minute = (self.per_minute * weight + rate) / (weight + 1);
        self.pages = self.pages.saturating_add(1);
    }
}

/// What the stats panel says, worked out from the pages and the pace.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Stats {
    pub chapter: Option<String>,
    /// How far into this chapter the page is, out of a hundred.
    pub chapter_read: u8,
    /// Minutes, once the pace is known.
    pub chapter_left: Option<u32>,
    pub next_chapter: Option<u32>,
    pub book_left: Option<u32>,
    pub chapters: usize,
    /// The chapters' lengths as chart columns, out of a hundred.
    pub bars: Vec<u8>,
    /// How many columns are read, the one the reader is in included.
    pub read: u16,
}

/// A time to read, in words: "Under 1 min", "12 min", "2 h 5 min".
#[must_use]
pub fn time_to_read(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, 0) => "Under 1 min".to_owned(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// The time of day on the reader's clock, as "10:42".
///
/// Read when the page is drawn, so it is as fresh as the last page turn:
/// the stock reader's header clock moves on the same beat.
#[must_use]
pub fn clock_now() -> Option<String> {
    use kobo_sdk::clock::Clock;
    let (hour, minute) = kobo_sdk::clock::SystemClock::reader()
        .now()
        .ok()?
        .hour_minute()?;
    Some(format!("{hour:02}:{minute:02}"))
}

/// `name · count` as written, on one line as `fits` judges it, the name cut
/// short with an ellipsis until it fits, and the count alone when not even a
/// letter of the name does: a header or footer as the stock reader sets it.
pub fn caption_line(name: &str, count: &str, fits: impl Fn(&str) -> bool) -> Option<String> {
    let name = name.trim();
    let line = |name: &str| format!("{name} \u{b7} {count}");
    let alone = count.to_owned();
    if name.is_empty() {
        return fits(&alone).then_some(alone);
    }
    let whole = line(name);
    if fits(&whole) {
        return Some(whole);
    }
    let letters: Vec<char> = name.chars().collect();
    let shortened = |keep: usize| {
        let kept: String = letters[..keep].iter().collect();
        line(&format!("{}\u{2026}", kept.trim_end()))
    };
    // The longest start of the name that fits, found by halving: the line is
    // wrapped to check it, and that is done on every page turn.
    let (mut fit, mut fails) = (0, letters.len());
    while fails - fit > 1 {
        let mid = (fit + fails) / 2;
        if fits(&shortened(mid)) {
            fit = mid;
        } else {
            fails = mid;
        }
    }
    if fit > 0 {
        return Some(shortened(fit));
    }
    fits(&alone).then_some(alone)
}

/// How many of the layout's gaps the line keeps round itself.
///
/// One above and one below. The layout leaves a gap after everything it
/// places, the line included, so the lowest the line can sit is one gap
/// above the foot of the page. Keeping back that gap as well as the one
/// between the words and the line means there is always room for both, and
/// the line then sits at the same height on a page that is full and on one
/// that ends early, instead of rising and falling by a millimetre as the
/// pages turn.
const GAPS: i32 = 2;

/// How tall the progress bar is laid out, as the layout sets every bar.
const BAR_TENTH_MM: i32 = 20;

impl Reader {
    /// The room the footer and the bar take from the foot of every page,
    /// which is none when neither is asked for.
    pub(crate) fn foot_room(&self, panel: &DisplayMetrics, area: ProseArea) -> i32 {
        let progress = self.progress;
        if progress.foot == Measure::Off && !progress.bar {
            return 0;
        }
        // At the size the interface is set at, not the size of the book. The
        // line is furniture, like the bar above the page, and making the
        // type of a novel larger must not make its page number larger too.
        let line = if progress.foot == Measure::Off {
            0
        } else {
            Self::caption_height(panel)
        };
        let bar = if progress.bar {
            panel.tenth_mm(BAR_TENTH_MM).saturating_add(area.gap)
        } else {
            0
        };
        line.saturating_add(area.gap.saturating_mul(GAPS))
            .saturating_add(bar)
    }

    /// The room the header takes from the top of every page: its line and
    /// the gap the layout leaves under it.
    pub(crate) fn head_room(&self, panel: &DisplayMetrics, area: ProseArea) -> i32 {
        if self.progress.head == Measure::Off {
            return 0;
        }
        Self::caption_height(panel).saturating_add(area.gap)
    }

    fn caption_height(panel: &DisplayMetrics) -> i32 {
        kobo_ui::with_text_scale(panel.text_scale, || FontSize::Note.line_height())
    }

    /// The pages a chapter starts on, in order.
    ///
    /// Worked out once for each time the book is broken into pages, because
    /// it is asked for on every page turn and a long book lists hundreds of
    /// chapters.
    pub(crate) fn chapter_pages(&self) -> Vec<usize> {
        let starts = crate::chapter_starts_of(&self.document);
        if starts.is_empty() {
            return Vec::new();
        }
        let mut found = std::collections::BTreeSet::new();
        let mut pages = Vec::new();
        for (number, page) in self.pages.iter().enumerate() {
            for piece in page {
                let block = usize::try_from(piece.block).unwrap_or(usize::MAX);
                if starts.contains(&block) && found.insert(block) && pages.last() != Some(&number) {
                    pages.push(number);
                }
            }
        }
        pages
    }

    /// What the header of this page says: where the reader is in the
    /// chapter, or in the book when the book names no chapters, which is
    /// what the stock reader falls back to as well.
    pub(crate) fn head_line(&self, title: &str) -> Option<String> {
        let measure = self.progress.head;
        match self.chapter_end() {
            Some(end) => {
                let start = self
                    .chapter_starts
                    .iter()
                    .copied()
                    .rfind(|start| *start <= self.page)
                    .unwrap_or(0);
                let name = self.chapter_title().unwrap_or(title);
                self.progress_line(measure, name, start, end, self.progress.clock)
            }
            None => self.progress_line(measure, title, 0, self.pages.len(), self.progress.clock),
        }
    }

    /// What the footer of this page says: where the reader is in the book.
    pub(crate) fn foot_line(&self, title: &str) -> Option<String> {
        self.progress_line(self.progress.foot, title, 0, self.pages.len(), false)
    }

    /// The chapter the top of this page is in, by the book's own contents.
    /// What the stats panel says: this chapter, the next and the book.
    pub(crate) fn stats(&self) -> Stats {
        let last = self.pages.len();
        let mut starts = self.chapter_starts.clone();
        if starts.first() != Some(&0) {
            starts.insert(0, 0);
        }
        let end_of = |index: usize| starts.get(index + 1).copied().unwrap_or(last);
        let current = starts
            .iter()
            .rposition(|start| *start <= self.page)
            .unwrap_or(0);
        let (start, end) = (starts[current], end_of(current).max(starts[current] + 1));
        let characters = |from: usize, to: usize| -> u32 {
            self.page_chars
                .get(from.min(to)..to.min(self.page_chars.len()))
                .map_or(0, |pages| pages.iter().sum())
        };
        let minutes = |count: u32| {
            self.pace
                .characters_a_minute()
                .map(|rate| count.div_ceil(rate.max(1)))
        };
        let lengths: Vec<u32> = (0..starts.len())
            .map(|index| characters(starts[index], end_of(index)))
            .collect();
        // A long book is summed into as many columns as the chart draws.
        let group = lengths.len().div_ceil(kobo_ui::MAX_CHART_BARS).max(1);
        let summed: Vec<u32> = lengths
            .chunks(group)
            .map(|chunk| chunk.iter().sum())
            .collect();
        let tallest = summed.iter().copied().max().unwrap_or(0).max(1);
        Stats {
            chapter: self.chapter_title().map(str::to_owned),
            chapter_read: u8::try_from(
                (self.page.saturating_sub(start) + 1).saturating_mul(100) / (end - start),
            )
            .unwrap_or(100)
            .min(100),
            chapter_left: minutes(characters(self.page, end)),
            next_chapter: (current + 1 < starts.len())
                .then(|| minutes(characters(end, end_of(current + 1))))
                .flatten(),
            book_left: minutes(characters(self.page, last)),
            chapters: starts.len(),
            bars: summed
                .iter()
                .map(|length| {
                    u8::try_from(u64::from(*length) * 100 / u64::from(tallest)).unwrap_or(100)
                })
                .collect(),
            read: u16::try_from(current / group + 1).unwrap_or(u16::MAX),
        }
    }

    pub(crate) fn chapter_title(&self) -> Option<&str> {
        let top = usize::try_from(self.top()).unwrap_or(usize::MAX);
        self.document
            .contents
            .iter()
            .rfind(|entry| entry.block <= top)
            .map(|entry| entry.title.as_str())
            .filter(|title| !title.trim().is_empty())
    }

    /// `name`, then where this page is in the pages from `start` up to
    /// `end`, counted as `measure` asks, and the time of day after it when
    /// `clock` asks. A document of one page has no place worth stating and
    /// states none.
    fn progress_line(
        &self,
        measure: Measure,
        name: &str,
        start: usize,
        end: usize,
        clock: bool,
    ) -> Option<String> {
        if self.page_count() <= 1 || end <= start {
            return None;
        }
        let at = self.page.saturating_sub(start) + 1;
        let of = end - start;
        let count = match measure {
            Measure::Off => return None,
            Measure::Pages => format!("{at} of {of}"),
            Measure::Percent => format!("{}%", at * 100 / of),
            Measure::Time => match self.pace.characters_a_minute() {
                Some(rate) => {
                    let characters: u32 = self.page_chars[self.page.min(end)..end].iter().sum();
                    format!("{} left", time_to_read(characters.div_ceil(rate.max(1))))
                }
                // Said rather than left out, so a reader who asked for a time
                // knows it is coming and why it is not here yet.
                None => "Timing your reading\u{2026}".to_owned(),
            },
        };
        let count = match clock.then(clock_now).flatten() {
            Some(time) => format!("{count} \u{b7} {time}"),
            None => count,
        };
        self.fitted(name.trim(), &count)
    }

    fn fitted(&self, name: &str, count: &str) -> Option<String> {
        caption_line(name, count, |line| self.fits_the_foot(line))
    }

    /// The page after the last of this chapter, when the book names its chapters.
    fn chapter_end(&self) -> Option<usize> {
        if self.chapter_starts.is_empty() {
            return None;
        }
        Some(
            self.chapter_starts
                .iter()
                .copied()
                .find(|start| *start > self.page)
                .unwrap_or(self.pages.len()),
        )
    }

    /// How many characters each page holds, for timing it and what is left.
    pub(crate) fn characters_by_page(&self) -> Vec<u32> {
        self.pages
            .iter()
            .map(|page| {
                page.iter()
                    .map(|piece| u32::try_from(piece.text.chars().count()).unwrap_or(u32::MAX))
                    .sum()
            })
            .collect()
    }

    /// A page was turned forward from `from`: how long it was up says how
    /// fast this reader reads. Only a page read from start to turn counts,
    /// so the clock starts when the page is shown on its own and stops
    /// while a panel or a list is over it.
    pub(crate) fn turned_from(&mut self, from: usize, now: Instant) {
        if let (Some(shown), Some(&characters)) = (self.shown_at, self.page_chars.get(from)) {
            let millis = u64::try_from(now.duration_since(shown).as_millis()).unwrap_or(u64::MAX);
            self.pace.took(characters, millis);
        }
        self.shown_at = Some(now);
    }

    /// Turns forward a page, timing the page turned from.
    pub(crate) fn forward_timed(&mut self) -> bool {
        let from = self.page;
        let moved = self.forward();
        if moved {
            self.turned_from(from, Instant::now());
        }
        moved
    }

    /// The screen that chooses what the header and footer say and whether
    /// the bar is drawn, laid out as the stock reader's Reading progress.
    pub(crate) fn progress_screen(&self, title: &str) -> kobo_sdk::Screen {
        let selected = |measure: Measure| {
            Measure::CHOICES
                .iter()
                .position(|choice| choice.0 == measure)
                .unwrap_or(0)
        };
        let mut screen = ScreenBuilder::new("reader-progress")
            .top_bar(kobo_ui::drawable_in(title, Face::Text))
            .heading("Reading progress")
            .section("Header")
            .toggle(
                crate::action::HEAD_SHOWN,
                "Show header",
                "Where you are in the chapter, over the page. A book that names no chapters shows the book instead.",
                self.progress.head != Measure::Off,
            );
        if self.progress.head != Measure::Off {
            screen = screen
                .segmented(
                    selected(self.progress.head),
                    Measure::CHOICES[..3]
                        .iter()
                        .map(|&(_, head, _, label)| (head, label)),
                )
                .toggle(crate::action::HEAD_CLOCK, "Clock", "", self.progress.clock);
        }
        screen = screen
            .section("Footer")
            .secondary("Where you are in the book. Tap the footer while reading to change it.")
            .segmented(
                selected(self.progress.foot),
                Measure::CHOICES
                    .iter()
                    .map(|&(_, _, foot, label)| (foot, label)),
            )
            .toggle(
                crate::action::PROGRESS_BAR,
                "Book progress bar",
                "A bar along the foot of the page that fills as you read.",
                self.progress.bar,
            );
        if self.pace.characters_a_minute().is_none() {
            screen = screen
                .secondary("Times appear after a few pages, once your reading speed is known.");
        }
        // Back is the way to the page.
        screen.build()
    }

    /// Whether `line` is drawn as a single line in the room kept for it.
    fn fits_the_foot(&self, line: &str) -> bool {
        kobo_ui::with_text_scale(self.panel.text_scale, || {
            kobo_ui::wrap_text_in(line, self.foot_width, FontSize::Note, Face::Text).len() == 1
        })
    }

    /// Sets the header at the top of a page being drawn.
    pub(crate) fn with_head(&self, screen: ScreenBuilder, title: &str) -> ScreenBuilder {
        match self.head_line(title) {
            Some(line) => screen.caption(line),
            None => screen,
        }
    }

    /// Sets the footer and the bar at the foot of a page being drawn.
    ///
    /// Pushed to the foot rather than left under the last paragraph, so it is
    /// in the same spot on the page a chapter ends on as on a page of solid
    /// prose, where an eye that has learned to find it will look.
    pub(crate) fn with_place(&self, screen: ScreenBuilder, title: &str) -> ScreenBuilder {
        let bar = self
            .place_in_book()
            .filter(|_| self.foot != 0 && self.progress.bar)
            .map(|(page, total)| {
                u8::try_from(u32::from(page) * 100 / u32::from(total)).unwrap_or(100)
            });
        match (bar, self.foot_line(title)) {
            (None, None) => screen,
            (bar, line) => {
                let mut screen = screen.fill();
                if let Some(line) = line {
                    screen = screen.caption(line);
                }
                match bar {
                    Some(read) => screen.progress(read),
                    None => screen,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{action, Chrome, Memory, Outcome};
    use kobo_doc::{Block, Contents, Document};
    use kobo_ui::Node;

    fn panel() -> DisplayMetrics {
        DisplayMetrics::default()
    }

    fn kept() -> Memory {
        Memory {
            full_page: false,
            ..Memory::default()
        }
    }

    fn prose(paragraphs: usize) -> Vec<Block> {
        (0..paragraphs)
            .map(|n| {
                Block::Paragraph(format!(
                    "Paragraph {n} of a letter that runs on for page after page about the river."
                ))
            })
            .collect()
    }

    /// Two chapters, each several pages long.
    fn chaptered() -> Document {
        let mut blocks = vec![Block::Heading {
            level: 1,
            text: "One".into(),
        }];
        blocks.extend(prose(60));
        let second = blocks.len();
        blocks.push(Block::Heading {
            level: 1,
            text: "Two".into(),
        });
        blocks.extend(prose(60));
        Document {
            contents: vec![
                Contents {
                    title: "One".into(),
                    block: 0,
                    depth: 0,
                },
                Contents {
                    title: "Two".into(),
                    block: second,
                    depth: 0,
                },
            ],
            blocks,
            ..Document::default()
        }
    }

    /// The header and the footer of the page, in order.
    fn captions(reader: &Reader) -> Vec<String> {
        reader
            .screen("A Book")
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::Caption { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_tap_on_the_footer_steps_its_count_and_the_bar_fills_as_the_book_is_read() {
        let mut reader = Reader::open(chaptered(), kept(), &panel());
        let screen = reader.screen("A Book");
        let turns = screen.page_turns.expect("a reading screen pages");
        assert_eq!(turns.foot, Some(kobo_sdk::action_id(action::FOOT_NEXT)));
        for wanted in [Measure::Percent, Measure::Time, Measure::Pages] {
            reader.act(action::FOOT_NEXT, &panel());
            assert_eq!(reader.progress().foot, wanted);
        }
        let pages = reader.page_count();
        let nodes = reader.screen("A Book").nodes;
        assert!(
            matches!(nodes.last(), Some(Node::Progress { value, .. }) if *value == kobo_ui::Percent::new(u8::try_from(100 / pages).unwrap())),
            "no bar at the foot: {:?}",
            nodes.last()
        );
        reader.set_progress(Progress::NOTHING, &panel());
        assert_eq!(
            reader.screen("A Book").page_turns.and_then(|t| t.foot),
            None
        );
    }

    #[test]
    fn the_stats_say_how_far_into_this_chapter_and_chart_every_chapter() {
        let mut reader = Reader::open(chaptered(), kept(), &panel());
        let stats = reader.stats();
        assert_eq!(stats.chapter.as_deref(), Some("One"));
        assert_eq!(stats.chapters, 2);
        assert_eq!(stats.bars.len(), 2);
        assert_eq!(stats.bars.iter().copied().max(), Some(100));
        assert_eq!(stats.read, 1);
        assert!(stats.chapter_read > 0 && stats.chapter_read < 100);
        // No pace yet, so no times are guessed.
        assert_eq!(stats.chapter_left, None);
        reader.act(action::CHAPTER_NEXT, &panel());
        let stats = reader.stats();
        assert_eq!((stats.chapter.as_deref(), stats.read), (Some("Two"), 2));
        assert_eq!(stats.next_chapter, None);
        reader.act(action::STATS, &panel());
        let screen = reader.screen("A Book");
        assert!(
            screen.validate(&panel()).is_empty(),
            "{:?}",
            screen.validate(&panel())
        );
        let overlay = screen.overlay.expect("the stats panel");
        assert!(overlay
            .nodes
            .iter()
            .any(|node| matches!(node, Node::Chart { read: 2, .. })));
        if std::env::var_os("RENDER_STATS").is_some() {
            let metrics = panel();
            let screen = reader.screen("Pride and Prejudice");
            let mut surface = kobo_ui::Surface::new(
                usize::try_from(metrics.width).unwrap(),
                usize::try_from(metrics.height).unwrap(),
            );
            kobo_ui::render_with(
                &screen,
                &metrics,
                &kobo_ui::Chrome::with_back(true),
                &mut surface,
                None,
            );
            let mut out = format!("P5\n{} {}\n255\n", surface.width, surface.height).into_bytes();
            out.extend_from_slice(&surface.pixels);
            std::fs::write("/Volumes/Backup/claude-tmp/claude-501/-Users-eliasruizmonserrat-Documents-local-projects-personalProjects-grimmory/bb8247fe-4200-4da4-b54d-2977cd81b62a/scratchpad/stats.pgm", out).unwrap();
        }
    }

    #[test]
    fn the_menu_steps_a_chapter_either_way_and_names_the_one_the_reader_is_in() {
        let mut reader = Reader::open(chaptered(), kept(), &panel());
        let second = reader.chapter_starts[1];
        reader.act(action::CONTROLS, &panel());
        let bar = format!("{:?}", reader.screen("A Book").nav_bar);
        assert!(
            bar.contains("\"One\""),
            "the contents is not named for the chapter: {bar}"
        );
        // Forward to the next chapter, keeping the menu open as the stock
        // reader does; on from the last one, nowhere.
        assert_eq!(reader.act(action::CHAPTER_NEXT, &panel()), Outcome::Save);
        assert_eq!(reader.page_number(), second + 1);
        assert_eq!(reader.chrome(), Chrome::Controls);
        assert_eq!(reader.act(action::CHAPTER_NEXT, &panel()), Outcome::Repaint);
        // Back from a page inside a chapter is to its start, and from its
        // start to the chapter before.
        reader.act(action::FORWARD, &panel());
        reader.act(action::CHAPTER_BACK, &panel());
        assert_eq!(reader.page_number(), second + 1);
        reader.act(action::CHAPTER_BACK, &panel());
        assert_eq!(reader.page_number(), reader.chapter_starts[0] + 1);
    }

    #[test]
    fn the_header_counts_the_pages_of_the_chapter_and_the_footer_those_of_the_book() {
        let mut reader = Reader::open(chaptered(), kept(), &panel());
        let pages = reader.page_count();
        let second = reader.chapter_starts[1];
        assert!(
            second > 2 && pages > second + 2,
            "chapters of several pages"
        );
        for page in 0..pages {
            let (start, end, name) = if page < second {
                (0, second, "One")
            } else {
                (second, pages, "Two")
            };
            assert_eq!(
                captions(&reader),
                [
                    format!("{name} \u{b7} {} of {}", page - start + 1, end - start),
                    format!("A Book \u{b7} {} of {pages}", page + 1),
                ]
            );
            reader.act(action::FORWARD, &panel());
        }
    }

    #[test]
    fn a_document_with_no_chapters_counts_the_book_at_the_head_as_well() {
        let document = Document {
            blocks: prose(80),
            ..Document::default()
        };
        let reader = Reader::open(document, kept(), &panel());
        let book = format!("A Book \u{b7} 1 of {}", reader.page_count());
        assert_eq!(captions(&reader), [book.clone(), book]);
    }

    #[test]
    fn one_page_has_no_place_worth_stating() {
        let document = Document {
            blocks: prose(2),
            ..Document::default()
        };
        let reader = Reader::open(document, kept(), &panel());
        assert_eq!(reader.page_count(), 1);
        assert!(captions(&reader).is_empty());
    }

    #[test]
    fn asking_for_nothing_keeps_no_room_and_a_bare_page_keeps_both_lines() {
        let mut bare = Reader::open(chaptered(), Memory::default(), &panel());
        assert!(bare.foot > 0 && bare.head > 0);
        assert_eq!(captions(&bare).len(), 2);
        let with_lines = bare.page_count();
        bare.set_progress(Progress::NOTHING, &panel());
        assert_eq!((bare.foot, bare.head), (0, 0));
        assert!(captions(&bare).is_empty());
        assert!(with_lines >= bare.page_count());
    }

    #[test]
    fn the_progress_screen_sets_the_header_the_footer_and_the_bar() {
        let mut reader = Reader::open(chaptered(), kept(), &panel());
        reader.act(action::FOOT, &panel());
        assert_eq!(reader.chrome(), crate::Chrome::Foot);
        reader.act("reader-head-percent", &panel());
        reader.act("reader-foot-off", &panel());
        reader.act(action::PROGRESS_BAR, &panel());
        assert_eq!(
            reader.progress(),
            Progress {
                head: Measure::Percent,
                foot: Measure::Off,
                bar: false,
                clock: false,
            }
        );
        assert_eq!(reader.foot, 0);
        reader.act(action::BOOK, &panel());
        let chapter = reader.chapter_starts[1];
        assert_eq!(
            captions(&reader),
            [format!("One \u{b7} {}%", 100 / chapter)]
        );
    }

    #[test]
    fn the_header_is_switched_off_and_on_and_says_the_time_when_asked() {
        let mut reader = Reader::open(chaptered(), kept(), &panel());
        reader.act(action::FOOT, &panel());
        let has = |reader: &Reader, name: &str| {
            reader
                .progress_screen("A Book")
                .nodes
                .iter()
                .any(|node| matches!(node, Node::Toggle { action, .. } if *action == kobo_sdk::action_id(name)))
        };
        assert!(has(&reader, action::HEAD_SHOWN) && has(&reader, action::HEAD_CLOCK));
        let with_header = reader.head;
        reader.act(action::HEAD_SHOWN, &panel());
        assert_eq!((reader.progress().head, reader.head), (Measure::Off, 0));
        assert!(
            !has(&reader, action::HEAD_CLOCK),
            "no clock without a header"
        );
        reader.act(action::BOOK, &panel());
        assert_eq!(captions(&reader).len(), 1);
        reader.act(action::FOOT, &panel());
        reader.act(action::HEAD_SHOWN, &panel());
        assert_eq!(
            (reader.progress().head, reader.head),
            (Measure::Pages, with_header)
        );
        reader.act(action::HEAD_CLOCK, &panel());
        assert!(reader.progress().clock);
        reader.act(action::BOOK, &panel());
        let head = captions(&reader).remove(0);
        let time = head.rsplit(" \u{b7} ").next().unwrap();
        assert!(
            head.starts_with("One \u{b7} 1 of ")
                && time.len() == 5
                && time.as_bytes()[2] == b':'
                && time.bytes().filter(u8::is_ascii_digit).count() == 4,
            "{head}"
        );
    }

    #[test]
    fn the_bar_sits_in_the_bottom_margin() {
        let reader = Reader::open(chaptered(), kept(), &panel());
        let screen = reader.screen("A Book");
        let bar = screen
            .nodes
            .iter()
            .find_map(|node| match node {
                Node::Progress { id, .. } => Some(*id),
                _ => None,
            })
            .expect("a bar");
        let metrics = panel();
        let chrome = kobo_ui::Chrome::for_screen(&screen, false, None);
        let rect = screen
            .layout_with(&metrics, &chrome)
            .nodes
            .into_iter()
            .find(|node| node.id == bar)
            .expect("the bar is laid out")
            .rect;
        let bottom = rect.y + rect.height;
        let margin = metrics.screen_margin();
        assert!(
            bottom > metrics.height - margin / 2 - metrics.space(kobo_ui::Space::Tight)
                && bottom <= metrics.height - margin / 4,
            "bar ends at {bottom} of {}",
            metrics.height
        );
    }

    #[test]
    fn on_a_bare_page_the_header_sits_up_in_the_top_margin() {
        let reader = Reader::open(chaptered(), Memory::default(), &panel());
        let screen = reader.screen("A Book");
        let head = screen
            .nodes
            .iter()
            .find_map(|node| match node {
                Node::Caption { id, .. } => Some(*id),
                _ => None,
            })
            .expect("a header");
        let metrics = panel();
        let chrome = kobo_ui::Chrome::for_screen(&screen, false, None);
        let top = screen
            .layout_with(&metrics, &chrome)
            .nodes
            .into_iter()
            .find(|node| node.id == head)
            .expect("the header is laid out")
            .rect
            .y;
        assert_eq!(top, metrics.screen_margin() - metrics.screen_margin() / 2);
    }

    #[test]
    fn what_is_chosen_is_kept_in_a_byte_and_a_byte_from_before_reads_as_the_default() {
        for progress in [
            Progress::default(),
            Progress::NOTHING,
            Progress {
                head: Measure::Time,
                foot: Measure::Percent,
                bar: false,
                clock: true,
            },
        ] {
            assert_eq!(Progress::from_bits(progress.bits()), progress);
        }
        assert_eq!(Progress::from_bits(0), Progress::default());
        assert_eq!(Progress::from_bits(0b101), Progress::default());
    }

    #[test]
    fn the_light_offers_warmth_only_when_told_where_it_is() {
        let mut reader = Reader::open(chaptered(), kept(), &panel());
        reader.act(action::WARMER, &panel());
        assert_eq!(reader.take_warmth_change(), None);
        reader.offer_warmth(Some(40));
        reader.act(action::WARMER, &panel());
        assert_eq!(reader.take_warmth_change(), Some(50));
        assert_eq!(reader.take_warmth_change(), None);
    }

    #[test]
    fn time_left_waits_for_a_pace_and_then_counts_what_is_left_at_it() {
        let mut reader = Reader::open(chaptered(), kept(), &panel());
        reader.set_progress(
            Progress {
                foot: Measure::Time,
                ..Progress::default()
            },
            &panel(),
        );
        let foot = |reader: &Reader| captions(reader).pop().expect("a footer");
        assert_eq!(foot(&reader), "A Book \u{b7} Timing your reading\u{2026}");
        // Three pages read at a steady pace, each up for long enough.
        let start = Instant::now();
        let mut now = start;
        reader.shown_at = Some(now);
        for _ in 0..3 {
            let from = reader.page;
            let characters = reader.page_chars[from];
            assert!(reader.forward());
            // Read at 1,200 characters a minute: 50 ms a character.
            now += std::time::Duration::from_millis(u64::from(characters) * 50);
            reader.turned_from(from, now);
        }
        assert_eq!(reader.pace().characters_a_minute(), Some(1_200));
        let left: u32 = reader.page_chars[reader.page..].iter().sum();
        let minutes = left.div_ceil(1_200);
        assert_eq!(
            foot(&reader),
            format!("A Book \u{b7} {} left", time_to_read(minutes))
        );
    }

    #[test]
    fn a_page_flicked_past_or_left_up_for_an_hour_teaches_nothing() {
        let mut pace = Pace::default();
        pace.took(1_500, 500);
        pace.took(1_500, 3_600_000);
        pace.took(20, 10_000);
        assert_eq!(pace, Pace::default());
        for _ in 0..3 {
            pace.took(1_500, 60_000);
        }
        assert_eq!(pace.characters_a_minute(), Some(1_500));
        assert_eq!(Pace::decode(&pace.encode()), pace);
        assert_eq!(time_to_read(0), "Under 1 min");
        assert_eq!(time_to_read(125), "2 h 5 min");
        assert_eq!(time_to_read(60), "1 h");
    }

    #[test]
    fn a_name_too_long_for_the_line_is_cut_short_and_the_count_kept() {
        let narrow = DisplayMetrics {
            width: 420,
            ..panel()
        };
        let reader = Reader::open(chaptered(), kept(), &narrow);
        let title = "A Book Whose Title Runs On Far Past What Any Narrow Panel Could Hold";
        let foot = reader
            .foot_line(title)
            .expect("a narrow page still says where it is");
        let count = format!(" \u{b7} 1 of {}", reader.page_count());
        assert!(foot.ends_with(&count), "{foot}");
        assert!(foot.contains('\u{2026}'), "{foot}");
        assert!(reader.fits_the_foot(&foot));
    }

    #[test]
    fn the_place_stays_under_a_notice_that_was_measured_for_and_gives_way_to_one_that_was_not() {
        let mut reader = Reader::open(chaptered(), kept(), &panel());
        // Turning back from the first page raises a notice the page is
        // measured again for, so the place is still under it.
        reader.act(action::BACK, &panel());
        let screen = reader.screen("A Book");
        assert!(screen
            .nodes
            .iter()
            .any(|node| matches!(node, Node::Banner { .. })));
        assert!(captions(&reader)
            .last()
            .is_some_and(|line| line.starts_with("A Book \u{b7} 1 of ")));

        // A copy that stops short says so on its last page, in room nothing
        // kept for it, and the place is not drawn under that.
        reader.mark_truncated(true);
        while reader.can_go_forward() {
            reader.act(action::FORWARD, &panel());
        }
        let last = reader.screen("A Book");
        assert!(matches!(last.nodes.last(), Some(Node::Banner { .. })));
    }
}
